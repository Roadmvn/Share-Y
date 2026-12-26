//! Only the two chosen combinations are registered with the desktop.
//! All other key input comes from the focused Slint window.

use crate::i18n::{is_french, text};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use slint::platform::Key;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

fn defaults() -> [HotKey; 2] {
    [Code::KeyR, Code::KeyP]
        .map(|code| HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), code))
}

fn allowed(key: HotKey) -> bool {
    key.key == Code::PrintScreen
        || (Code::F1..=Code::F24).contains(&key.key)
        || (key
            .mods
            .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
            && ((Code::KeyA..=Code::KeyZ).contains(&key.key)
                || (Code::Digit0..=Code::Digit9).contains(&key.key)))
}

fn from_slint(
    input: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Result<Option<HotKey>, &'static str> {
    let invalid = text(
        "Use Ctrl, Alt or Super with a letter or digit. F1–F24 and Print Screen also work on their own.",
        "Utilisez Ctrl, Alt ou Super avec une lettre ou un chiffre. F1 à F24 et Impr. écran fonctionnent aussi seuls.",
    );
    let mut chars = input.chars();
    let Some(c) = chars.next() else {
        return Ok(None);
    };
    if chars.next().is_some() {
        return Err(invalid);
    }
    if [
        Key::Control,
        Key::ControlR,
        Key::Alt,
        Key::AltGr,
        Key::Shift,
        Key::ShiftR,
        Key::Meta,
        Key::MetaR,
    ]
    .into_iter()
    .any(|k| char::from(k) == c)
    {
        return Ok(None);
    }

    let mut mods = Modifiers::empty();
    mods.set(Modifiers::CONTROL, ctrl);
    mods.set(Modifiers::ALT, alt);
    mods.set(Modifiers::SHIFT, shift);
    mods.set(Modifiers::META, meta);
    let code = if c.is_ascii_alphanumeric() {
        input.parse::<HotKey>().map_err(|_| invalid)?.key
    } else if c == char::from(Key::SysReq) {
        // Slint maps the native PrintScreen key to SysReq.
        Code::PrintScreen
    } else if (char::from(Key::F1)..=char::from(Key::F24)).contains(&c) {
        let n = c as u32 - char::from(Key::F1) as u32 + 1;
        format!("F{n}").parse().map_err(|_| invalid)?
    } else {
        return Err(invalid);
    };
    let key = HotKey::new(Some(mods), code);
    allowed(key).then_some(Some(key)).ok_or(invalid)
}

fn label(key: HotKey, french: bool) -> String {
    let mut label = String::new();
    for (modifier, name) in [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, if french { "Maj" } else { "Shift" }),
        (Modifiers::META, "Super"),
    ] {
        if key.mods.contains(modifier) {
            label.push_str(name);
            label.push_str(" + ");
        }
    }
    let code = key.key.to_string();
    label.push_str(if key.key == Code::PrintScreen {
        if french {
            "Impr. écran"
        } else {
            "Print Screen"
        }
    } else {
        code.trim_start_matches("Key").trim_start_matches("Digit")
    });
    label
}

fn parse_config(text: &str) -> Option<[HotKey; 2]> {
    let mut lines = text.lines();
    let zone = lines.next()?.strip_prefix("zone=")?.parse().ok()?;
    let screen = lines.next()?.strip_prefix("screen=")?.parse().ok()?;
    (lines.next().is_none() && zone != screen && allowed(zone) && allowed(screen))
        .then_some([zone, screen])
}

fn save(path: &Path, keys: [HotKey; 2]) -> io::Result<()> {
    crate::settings::save(path, &format!("zone={}\nscreen={}", keys[0], keys[1]))
}

trait Registry {
    fn reserve(&mut self, key: HotKey) -> bool;
    fn release(&mut self, key: HotKey);
}

#[cfg(not(target_os = "linux"))]
impl Registry for GlobalHotKeyManager {
    fn reserve(&mut self, key: HotKey) -> bool {
        self.register(key).is_ok()
    }

    fn release(&mut self, key: HotKey) {
        let _ = self.unregister(key);
    }
}

#[cfg(not(target_os = "linux"))]
fn desktop() -> Option<Box<dyn Registry>> {
    Some(Box::new(GlobalHotKeyManager::new().ok()?))
}

// global-hotkey 0.11 buffers X11 UngrabKey until another request. A separate
// connection per shortcut makes dropping a reservation release every grab,
// including CapsLock and NumLock variants, without waiting for another edit.
#[cfg(target_os = "linux")]
struct X11Registry(Vec<(HotKey, GlobalHotKeyManager)>);

#[cfg(target_os = "linux")]
impl Registry for X11Registry {
    fn reserve(&mut self, key: HotKey) -> bool {
        let Ok(manager) = GlobalHotKeyManager::new() else {
            return false;
        };
        if manager.register(key).is_err() {
            return false;
        }
        self.0.push((key, manager));
        true
    }

    fn release(&mut self, key: HotKey) {
        self.0.retain(|(registered, _)| *registered != key);
    }
}

#[cfg(target_os = "linux")]
fn desktop() -> Option<Box<dyn Registry>> {
    use x11rb::connection::RequestConnection;

    // global-hotkey opens X11 asynchronously and can report success on a dead display.
    if crate::linux_capture::is_wayland() {
        return None;
    }
    let (conn, _) = x11rb::connect(None).ok()?;
    conn.extension_information("XKEYBOARD").ok()??;
    Some(Box::new(X11Registry(Vec::new())))
}

// Windows delivers these on the UI thread, X11 on a worker. Release the
// lock before calling back into the application or changing a registration.
#[derive(Default)]
struct Events {
    active: Mutex<[Option<u32>; 2]>,
    callback: OnceLock<Box<dyn Fn(usize) + Send + Sync>>,
}

impl Events {
    fn handle(&self, event: GlobalHotKeyEvent) {
        if event.state != HotKeyState::Pressed {
            return;
        }
        let index = self
            .active
            .lock()
            .unwrap()
            .iter()
            .position(|id| *id == Some(event.id));
        if let (Some(index), Some(callback)) = (index, self.callback.get()) {
            callback(index);
        }
    }
}

pub struct Shortcuts {
    keys: [HotKey; 2],
    path: Option<PathBuf>,
    registry: Option<Box<dyn Registry>>,
    events: Arc<Events>,
    // Keep both versions so switching language never needs to re-register a key.
    notices: [String; 2],
}

impl Shortcuts {
    pub fn new() -> Self {
        let path = crate::settings::path("shortcuts.txt");
        let registry = desktop();
        let events = Arc::new(Events::default());
        if registry.is_some() {
            // The crate chooses its process-wide handler once, on the first
            // event at the latest. Install it before reserving any keys.
            let weak = Arc::downgrade(&events);
            GlobalHotKeyEvent::set_event_handler(Some(move |event| {
                if let Some(events) = weak.upgrade() {
                    events.handle(event);
                }
            }));
        }
        Self::load(path, registry, events)
    }

    fn load(
        path: Option<PathBuf>,
        mut registry: Option<Box<dyn Registry>>,
        events: Arc<Events>,
    ) -> Self {
        let configured = match path.as_deref().map(fs::read_to_string) {
            Some(Ok(text)) => parse_config(&text),
            Some(Err(e)) if e.kind() == io::ErrorKind::NotFound => Some(defaults()),
            _ => None,
        };
        let keys = configured.unwrap_or_else(defaults);

        if let Some(manager) = &mut registry {
            for (i, key) in keys.iter().copied().enumerate() {
                if manager.reserve(key) {
                    events.active.lock().unwrap()[i] = Some(key.id());
                }
            }
        }
        let mut shortcuts = Self {
            keys,
            path,
            registry,
            events,
            notices: Default::default(),
        };
        shortcuts.refresh_notices(configured.is_none());
        shortcuts
    }

    fn refresh_notices(&mut self, invalid_config: bool) {
        let mut english = Vec::new();
        let mut french = Vec::new();
        if invalid_config {
            english.push("Could not read shortcuts. Using defaults.".to_owned());
            french.push("Configuration illisible. Raccourcis par défaut rétablis.".to_owned());
        }
        if self.registry.is_none() {
            english.push("Shortcuts only work in the ShareY window.".to_owned());
            french
                .push("Les raccourcis fonctionnent uniquement dans la fenêtre ShareY.".to_owned());
        } else {
            for (i, key) in self.keys.iter().copied().enumerate() {
                if !self.is_global(i) {
                    english.push(format!("{} only works in ShareY.", label(key, false)));
                    french.push(format!(
                        "{} fonctionne uniquement dans ShareY.",
                        label(key, true)
                    ));
                }
            }
        }
        self.notices = [english.join(" "), french.join(" ")];
    }

    /// Set once on startup. The callback must post UI work to the Slint event loop.
    pub fn listen(&self, callback: impl Fn(usize) + Send + Sync + 'static) {
        let _ = self.events.callback.set(Box::new(callback));
    }

    pub fn notice(&self) -> Option<&str> {
        let [english, french] = &self.notices;
        let message = text(english, french);
        (!message.is_empty()).then_some(message.as_str())
    }

    pub fn label(&self, index: usize) -> String {
        label(self.keys[index], is_french())
    }

    pub fn is_global(&self, index: usize) -> bool {
        self.events.active.lock().unwrap()[index].is_some()
    }

    pub fn local(
        &self,
        text: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> Option<usize> {
        let key = from_slint(text, ctrl, alt, shift, meta).ok()??;
        self.keys
            .iter()
            .position(|k| *k == key)
            .filter(|&i| !self.is_global(i))
    }

    pub fn rebind(
        &mut self,
        index: usize,
        input: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        meta: bool,
    ) -> Result<bool, String> {
        let Some(key) = from_slint(input, ctrl, alt, shift, meta)? else {
            return Ok(false);
        };
        let old = *self
            .keys
            .get(index)
            .ok_or(text("Unknown action.", "Action inconnue."))?;
        let was_global = self.is_global(index);
        if key == old && was_global {
            return Ok(true);
        }
        if self.keys[1 - index] == key {
            return Err(format!(
                "{} {}",
                label(key, is_french()),
                text(
                    "is already assigned to the other capture.",
                    "est déjà attribué à l’autre capture."
                )
            ));
        }
        let path = self.path.as_deref().ok_or(text(
            "Settings folder not found.",
            "Dossier de configuration introuvable.",
        ))?;
        // Keep the old grab until both the OS and the atomic file replacement
        // have succeeded. Only the new grab needs undoing on write failure.
        if let Some(manager) = &mut self.registry
            && !manager.reserve(key)
        {
            return Err(format!(
                "{} {}",
                label(key, is_french()),
                text(
                    "is unavailable. Choose another shortcut.",
                    "est indisponible. Choisissez un autre raccourci."
                )
            ));
        }
        let mut next = self.keys;
        next[index] = key;
        if let Err(e) = save(path, next) {
            if let Some(manager) = &mut self.registry {
                manager.release(key);
            }
            let message = text(
                "Could not save the shortcut.",
                "Impossible d’enregistrer le raccourci.",
            );
            return Err(match e.raw_os_error() {
                Some(code) => format!(
                    "{message} {} {code}.",
                    text("System error", "Erreur système")
                ),
                None => message.to_owned(),
            });
        }
        self.keys = next;
        if let Some(manager) = &mut self.registry {
            self.events.active.lock().unwrap()[index] = Some(key.id());
            if was_global {
                manager.release(old);
            }
        }
        self.refresh_notices(false);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::mpsc};

    // No test opens a desktop connection or reads the user's configuration.
    #[derive(Clone, Default)]
    struct FakeRegistry(Rc<RefCell<HashSet<HotKey>>>);

    impl Registry for FakeRegistry {
        fn reserve(&mut self, key: HotKey) -> bool {
            self.0.borrow_mut().insert(key)
        }

        fn release(&mut self, key: HotKey) {
            assert!(self.0.borrow_mut().remove(&key));
        }
    }

    fn load(path: &Path, registry: Option<&FakeRegistry>) -> Shortcuts {
        Shortcuts::load(
            Some(path.to_owned()),
            registry.map(|r| Box::new(r.clone()) as Box<dyn Registry>),
            Arc::default(),
        )
    }

    fn press(key: Key) -> String {
        char::from(key).to_string()
    }

    #[test]
    fn local_keys_use_exact_modifiers_and_persist_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ShareY/shortcuts.txt");
        let mut keys = load(&path, None);
        assert_eq!(keys.label(0), "Ctrl + Alt + R");
        assert_eq!(keys.label(1), "Ctrl + Alt + P");
        assert_eq!(keys.local("r", true, true, false, false), Some(0));
        assert_eq!(keys.local("P", true, true, true, false), None);
        assert!(!path.exists());

        assert!(keys.rebind(0, "9", false, false, true, true).unwrap());
        let print = press(Key::SysReq);
        assert!(keys.rebind(1, &print, false, false, false, false).unwrap());
        let restored = load(&path, None);
        assert_eq!(label(restored.keys[0], false), "Shift + Super + 9");
        assert_eq!(label(restored.keys[0], true), "Maj + Super + 9");
        assert_eq!(label(restored.keys[1], false), "Print Screen");
        assert_eq!(label(restored.keys[1], true), "Impr. écran");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "zone=shift+meta+Digit9\nscreen=PrintScreen\n"
        );
        assert_eq!(restored.local("9", false, false, true, true), Some(0));
        assert_eq!(restored.local(&print, false, false, false, false), Some(1));
        assert_eq!(restored.local("r", true, true, false, false), None);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn modifier_only_and_invalid_input_do_not_change_the_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shortcuts.txt");
        let mut keys = load(&path, None);
        for key in [Key::Control, Key::ShiftR, Key::AltGr, Key::MetaR] {
            assert!(
                !keys
                    .rebind(0, &press(key), true, false, false, false)
                    .unwrap()
            );
        }
        for text in ["a", "4", " ", "é", "1a", "\u{f71c}"] {
            assert!(keys.rebind(0, text, false, false, false, false).is_err());
        }
        assert!(keys.rebind(0, "Z", false, false, true, false).is_err());
        assert!(keys.rebind(0, "p", true, true, false, false).is_err());
        assert_eq!(keys.keys, defaults());
        assert!(!path.exists());
    }

    #[test]
    fn all_supported_function_keys_work_without_modifiers() {
        let range = char::from(Key::F1)..=char::from(Key::F24);
        for (i, c) in range.enumerate() {
            let key = from_slint(&c.to_string(), false, false, false, false)
                .unwrap()
                .unwrap();
            assert_eq!(label(key, false), format!("F{}", i + 1));
            assert_eq!(label(key, true), format!("F{}", i + 1));
        }
    }

    #[test]
    fn damaged_config_does_not_register_unsafe_or_duplicate_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shortcuts.txt");
        for contents in [
            "zone=P\nscreen=F3",
            "zone=F1\nscreen=F1",
            "zone=F2",
            "zone=Ctrl+Space\nscreen=F3",
            "zone=F25\nscreen=F1",
        ] {
            fs::write(&path, contents).unwrap();
            let registry = FakeRegistry::default();
            let keys = load(&path, Some(&registry));
            assert!(keys.notice().is_some());
            assert_eq!(*registry.0.borrow(), HashSet::from(defaults()));
            assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        }
    }

    #[test]
    fn startup_conflict_is_local_only_for_the_failed_registration_and_can_be_retried() {
        let dir = tempfile::tempdir().unwrap();
        let mut registry = FakeRegistry::default();
        let busy = defaults()[1];
        registry.reserve(busy);
        let mut keys = load(&dir.path().join("shortcuts.txt"), Some(&registry));
        assert!(keys.notice().unwrap().contains(&keys.label(1)));
        assert!(keys.is_global(0));
        assert!(!keys.is_global(1));
        assert_eq!(keys.local("r", true, true, false, false), None);
        assert_eq!(keys.local("p", true, true, false, false), Some(1));
        registry.release(busy);
        assert!(keys.rebind(1, "p", true, true, false, false).unwrap());
        assert!(keys.is_global(1));
        assert!(keys.notice().is_none());
    }

    #[test]
    fn conflict_notices_include_the_localized_shortcut_in_both_languages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shortcuts.txt");
        let busy = HotKey::new(Some(Modifiers::SHIFT), Code::PrintScreen);
        save(&path, [busy, defaults()[1]]).unwrap();
        let mut registry = FakeRegistry::default();
        registry.reserve(busy);
        let keys = load(&path, Some(&registry));
        assert_eq!(
            keys.notices[0],
            "Shift + Print Screen only works in ShareY."
        );
        assert_eq!(
            keys.notices[1],
            "Maj + Impr. écran fonctionne uniquement dans ShareY."
        );
        assert!(!keys.is_global(0));
        assert!(keys.is_global(1));
    }

    #[test]
    fn conflict_and_failed_atomic_replace_keep_existing_grabs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shortcuts.txt");
        let mut registry = FakeRegistry::default();
        let mut keys = load(&path, Some(&registry));
        assert!(keys.notice().is_none());
        let busy = "Ctrl+S".parse().unwrap();
        registry.reserve(busy);
        assert!(keys.rebind(0, "s", true, false, false, false).is_err());
        assert!(!path.exists());
        registry.release(busy);
        // A directory cannot be atomically replaced by a regular file.
        fs::create_dir(&path).unwrap();
        assert!(keys.rebind(0, "s", true, false, false, false).is_err());
        assert_eq!(keys.keys, defaults());
        assert_eq!(*registry.0.borrow(), HashSet::from(defaults()));
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn only_current_global_presses_reach_the_listener() {
        let dir = tempfile::tempdir().unwrap();
        let registry = FakeRegistry::default();
        let mut keys = load(&dir.path().join("shortcuts.txt"), Some(&registry));
        let (tx, rx) = mpsc::channel();
        keys.listen(move |i| tx.send(i).unwrap());
        let old = keys.keys[0];
        assert!(
            keys.rebind(0, &press(Key::F8), false, true, false, false)
                .unwrap()
        );
        assert_eq!(*registry.0.borrow(), HashSet::from(keys.keys));
        let [zone, screen] = keys.keys;
        for (key, state) in [
            (old, HotKeyState::Pressed),
            (zone, HotKeyState::Released),
            (screen, HotKeyState::Pressed),
            (zone, HotKeyState::Pressed),
        ] {
            keys.events.handle(GlobalHotKeyEvent {
                id: key.id(),
                state,
            });
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [1, 0]);
    }
}

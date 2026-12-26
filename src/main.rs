#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod feedback;
mod i18n;
mod instance;
#[cfg(target_os = "linux")]
mod linux_capture;
mod settings;
mod shortcuts;
#[cfg(windows)]
mod windows_capture;

use i18n::text;
#[cfg(target_os = "linux")]
use linux_capture::capture;
use shortcuts::Shortcuts;
use slint::{CloseRequestResponse, ComponentHandle, Timer};
use std::{cell::RefCell, rc::Rc, time::Duration};
#[cfg(windows)]
use windows_capture::capture;

slint::include_modules!();

impl Panel {
    fn reveal(&self) {
        self.window().set_minimized(false);
        let _ = self.show();
    }

    fn message(&self, text: &str, problem: bool) {
        self.set_status(text.into());
        self.set_problem(problem);
    }

    fn update_keys(&self, keys: &Shortcuts) {
        self.set_zone_keys(keys.label(0).into());
        self.set_full_keys(keys.label(1).into());
    }

    fn begin_capture(&self, action: i32) {
        if self.get_busy() {
            return;
        }
        let editing = self.get_editing();
        if editing >= 0 {
            if editing == action {
                self.invoke_edit(-1);
            } else {
                self.message(
                    text(
                        "That shortcut is already used for the other capture.",
                        "Ce raccourci est déjà attribué à l’autre capture.",
                    ),
                    true,
                );
            }
            return;
        }
        self.set_settings_open(false);
        self.set_busy(true);
        self.message("", false);
        #[cfg(windows)]
        feedback::hide();
        let restore = self.window().is_visible();
        let _ = self.hide();
        let ui = self.as_weak();
        // Let the compositor remove the panel and any tray menu before reading pixels.
        Timer::single_shot(
            Duration::from_millis(if restore { 115 } else { 40 }),
            move || {
                let Some(panel) = ui.upgrade() else { return };
                match capture(action == 0) {
                    Ok(true) => {
                        #[cfg(windows)]
                        feedback::show();
                        panel.message(
                            text(
                                "Screenshot copied   ·   Ctrl + V to paste",
                                "Capture copiée   ·   Ctrl + V pour coller",
                            ),
                            false,
                        );
                    }
                    Ok(false) if restore => panel.reveal(),
                    Ok(false) => {}
                    Err(error) => {
                        panel.message(&error, true);
                        panel.reveal();
                    }
                }
                panel.set_busy(false);
            },
        );
    }
}

fn configure_panel(panel: &Panel) -> Result<(), slint::SelectBundledTranslationError> {
    let system_french = i18n::system_is_french();
    let language = Language::load();
    language.activate(system_french)?;
    panel.set_language(language);
    panel.set_system_language(
        if system_french {
            "Français"
        } else {
            "English"
        }
        .into(),
    );
    let keys = Shortcuts::new();
    panel.update_keys(&keys);
    if let Some(warning) = keys.notice() {
        panel.message(warning, true);
    }
    let weak = panel.as_weak();
    keys.listen(move |action| {
        let _ = weak.upgrade_in_event_loop(move |panel| panel.begin_capture(action as i32));
    });
    let keys = Rc::new(RefCell::new(keys));
    let labels = keys.clone();
    let weak = panel.as_weak();
    panel.on_choose_language(move |choice| {
        let Some(panel) = weak.upgrade() else { return };
        let previous = panel.get_language();
        panel.set_language_error("".into());
        if previous == choice {
            return;
        }
        if choice.activate(system_french).is_err() || choice.save().is_err() {
            let _ = previous.activate(system_french);
            panel.set_language_error(
                text(
                    "Could not save the language. Please try again.",
                    "Impossible d’enregistrer la langue. Réessayez.",
                )
                .into(),
            );
            return;
        }
        panel.set_language(choice);
        panel.update_keys(&labels.borrow());
    });
    let notices = keys.clone();
    let weak = panel.as_weak();
    panel.on_edit(move |index| {
        if let Some(panel) = weak.upgrade() {
            panel.set_editing(index);
            panel.set_language_error("".into());
            panel.message("", false);
            if panel.get_settings_open()
                && let Some(warning) = notices.borrow().notice()
            {
                panel.message(warning, true);
            }
        }
    });
    let weak = panel.as_weak();
    panel.on_pressed(move |input, ctrl, alt, shift, meta| {
        let Some(panel) = weak.upgrade() else {
            return false;
        };
        let index = panel.get_editing();
        if index < 0 {
            if let Some(i) = keys.borrow().local(&input, ctrl, alt, shift, meta) {
                panel.begin_capture(i as i32);
                return true;
            }
            return false;
        }
        let mut keys = keys.borrow_mut();
        match keys.rebind(index as usize, &input, ctrl, alt, shift, meta) {
            Ok(true) => {
                panel.update_keys(&keys);
                panel.set_editing(-1);
                let message = if keys.is_global(index as usize) {
                    text("Shortcut saved", "Raccourci enregistré")
                } else {
                    text(
                        "Shortcut saved for the ShareY window",
                        "Raccourci enregistré pour la fenêtre ShareY",
                    )
                };
                panel.message(message, false);
            }
            Ok(false) => {}
            Err(error) => panel.message(&error, true),
        }
        true
    });
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let visible = !std::env::args_os().any(|arg| arg == "--tray");
    let panel = Panel::new()?;
    let weak = panel.as_weak();
    if !instance::start(visible, move || {
        let _ = weak.upgrade_in_event_loop(|panel| panel.reveal());
    })? {
        return Ok(());
    }
    configure_panel(&panel)?;
    panel.on_exit(|| {
        let _ = slint::quit_event_loop();
    });
    let weak = panel.as_weak();
    panel.on_capture(move |action| {
        if let Some(panel) = weak.upgrade() {
            panel.invoke_edit(-1);
            panel.begin_capture(action);
        }
    });
    let weak = panel.as_weak();
    panel.on_dismiss(move || {
        if let Some(panel) = weak.upgrade() {
            panel.invoke_edit(-1);
            panel.set_settings_open(false);
            let _ = panel.hide();
        }
    });
    let weak = panel.as_weak();
    panel.window().on_close_requested(move || {
        if let Some(panel) = weak.upgrade() {
            panel.invoke_edit(-1);
            panel.set_settings_open(false);
        }
        CloseRequestResponse::HideWindow
    });

    let tray = Tray::new()?;
    let weak = panel.as_weak();
    tray.on_open_panel(move || {
        if let Some(panel) = weak.upgrade() {
            panel.reveal();
        }
    });
    let weak = panel.as_weak();
    tray.on_capture(move |action| {
        if let Some(panel) = weak.upgrade() {
            panel.invoke_capture(action);
        }
    });
    tray.on_exit(|| {
        let _ = slint::quit_event_loop();
    });
    tray.show()?;
    if visible {
        panel.show()?;
    }
    slint::run_event_loop_until_quit()?;
    Ok(())
}

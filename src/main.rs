#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod feedback;
mod instance;
#[cfg(target_os = "linux")]
mod linux_capture;
mod shortcuts;
#[cfg(windows)]
mod windows_capture;

#[cfg(target_os = "linux")]
use linux_capture::capture;
use shortcuts::Shortcuts;
use slint::{CloseRequestResponse, ComponentHandle, Timer};
use std::{cell::RefCell, time::Duration};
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
                self.message("Ce raccourci est déjà attribué à l’autre capture.", true);
            }
            return;
        }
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
                        panel.message("Capture copiée   ·   Ctrl + V pour coller", false);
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

fn configure_keys(panel: &Panel) {
    let keys = Shortcuts::new();
    panel.update_keys(&keys);
    if let Some(warning) = keys.notice() {
        panel.message(warning, true);
    }
    let weak = panel.as_weak();
    keys.listen(move |action| {
        let _ = weak.upgrade_in_event_loop(move |panel| panel.begin_capture(action as i32));
    });
    let keys = RefCell::new(keys);
    let weak = panel.as_weak();
    panel.on_edit(move |index| {
        if let Some(panel) = weak.upgrade() {
            panel.set_editing(index);
            panel.message("", false);
        }
    });
    let weak = panel.as_weak();
    panel.on_pressed(move |text, ctrl, alt, shift, meta| {
        let Some(panel) = weak.upgrade() else {
            return false;
        };
        let index = panel.get_editing();
        if index < 0 {
            if let Some(i) = keys.borrow().local(&text, ctrl, alt, shift, meta) {
                panel.begin_capture(i as i32);
                return true;
            }
            return false;
        }
        let mut keys = keys.borrow_mut();
        match keys.rebind(index as usize, &text, ctrl, alt, shift, meta) {
            Ok(true) => {
                panel.update_keys(&keys);
                panel.set_editing(-1);
                let message = if keys.is_global(index as usize) {
                    "Raccourci enregistré"
                } else {
                    "Raccourci enregistré pour la fenêtre ShareY"
                };
                panel.message(message, false);
            }
            Ok(false) => {}
            Err(error) => panel.message(&error, true),
        }
        true
    });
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
    configure_keys(&panel);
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
            let _ = panel.hide();
        }
    });
    let weak = panel.as_weak();
    panel.window().on_close_requested(move || {
        if let Some(panel) = weak.upgrade() {
            panel.invoke_edit(-1);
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

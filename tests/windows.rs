#![cfg(windows)]

use std::{
    env,
    mem::size_of,
    os::windows::io::AsRawHandle,
    process::{Child, Command},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{BITMAP, ClientToScreen, GetObjectW},
        System::{DataExchange::*, Ole::CF_BITMAP, Threading::WaitForInputIdle},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl App {
    fn until(&mut self, step: &str, mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready() {
            if let Some(status) = self.0.try_wait().unwrap() {
                panic!("ShareY exited during {step} ({status})");
            }
            assert!(Instant::now() < deadline, "Timeout during {step}");
            thread::sleep(Duration::from_millis(40));
        }
    }

    fn panel(&mut self, title: PCWSTR) -> HWND {
        let pid = self.0.id();
        let mut handle = null_mut();
        self.until("localized panel title", || unsafe {
            handle = FindWindowW(null(), title);
            let mut owner = 0;
            !handle.is_null()
                && IsWindowVisible(handle) != 0
                && GetWindowThreadProcessId(handle, &mut owner) != 0
                && owner == pid
        });
        handle
    }
}

fn send(events: &[INPUT]) {
    let count = events.len() as u32;
    assert_eq!(
        unsafe { SendInput(count, events.as_ptr(), size_of::<INPUT>() as i32) },
        count
    );
}

fn hotkey(key: VIRTUAL_KEY) -> u32 {
    let previous = unsafe { GetClipboardSequenceNumber() };
    let keys = [VK_CONTROL, VK_MENU, key, key, VK_MENU, VK_CONTROL];
    let events: [INPUT; 6] = std::array::from_fn(|i| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: keys[i],
                dwFlags: if i < 3 { 0 } else { KEYEVENTF_KEYUP },
                ..Default::default()
            },
        },
    });
    send(&events);
    previous
}

// Ask Windows for a pasteable bitmap, independently of the app's DIB encoder.
fn pasted(previous: u32, width: i32, height: i32) -> bool {
    unsafe {
        if GetClipboardSequenceNumber() == previous || OpenClipboard(null_mut()) == 0 {
            return false;
        }
        let mut bitmap = BITMAP::default();
        let image = GetClipboardData(CF_BITMAP.into());
        let size = size_of::<BITMAP>() as i32;
        let ok = !image.is_null()
            && GetObjectW(image, size, (&raw mut bitmap).cast()) == size
            && (bitmap.bmWidth, bitmap.bmHeight) == (width, height)
            && IsClipboardFormatAvailable(RegisterClipboardFormatW(w!(
                "CanUploadToCloudClipboard"
            ))) != 0;
        CloseClipboard();
        ok
    }
}

fn on_disposable_runner() -> bool {
    env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
        && env::var("SHAREY_TEST_CLIPBOARD").as_deref() == Ok("1")
}

fn click_panel(panel: HWND, x: i32, y: i32) {
    // Scale the logical Slint coordinates to this runner's actual display.
    unsafe {
        let mut bounds = RECT::default();
        assert_ne!(GetClientRect(panel, &mut bounds), 0);
        let mut point = POINT {
            x: x * bounds.right / 446,
            y: y * bounds.bottom / 433,
        };
        assert_ne!(ClientToScreen(panel, &mut point), 0);
        assert_eq!(WindowFromPoint(point), panel, "panel is obscured");
        assert_ne!(SetCursorPos(point.x, point.y), 0);
    }
    thread::sleep(Duration::from_millis(60));
    send(
        &[MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP].map(|flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        }),
    );
}

#[test]
#[ignore = "uses real input on a disposable GitHub-hosted Windows VM"]
fn switch_languages_ci() {
    if !on_disposable_runner() {
        return;
    }
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let launch = || {
        let mut app = App(Command::new(env!("CARGO_BIN_EXE_sharey")).spawn().unwrap());
        let panel = app.panel(w!("ShareY"));
        app.until("panel ready", || unsafe {
            let mut rect = RECT::default();
            GetClientRect(panel, &mut rect) != 0 && rect.right >= 300 && rect.bottom >= 300
        });
        thread::sleep(Duration::from_millis(300));
        click_panel(panel, 370, 32);
        app
    };
    // The hosted Windows image uses an English display language.
    let mut app = launch();
    click_panel(app.panel(w!("ShareY — Settings")), 200, 275);
    app.panel(w!("ShareY — Paramètres"));
    drop(app);

    let mut app = launch();
    click_panel(app.panel(w!("ShareY — Paramètres")), 200, 210);
    click_panel(app.panel(w!("ShareY — Settings")), 200, 139);
    click_panel(app.panel(w!("ShareY — Settings")), 220, 382);
    app.panel(w!("ShareY"));
}

#[test]
#[ignore = "uses real input and the clipboard on a disposable GitHub-hosted Windows VM"]
fn hotkey_smoke_ci() {
    if !on_disposable_runner() {
        return;
    }

    let mut app = App(Command::new(env!("CARGO_BIN_EXE_sharey"))
        .arg("--tray")
        .spawn()
        .unwrap());
    let (width, height) = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        assert_eq!(WaitForInputIdle(app.0.as_raw_handle(), 10_000), 0);
        assert_ne!(SetCursorPos(60, 40), 0);
        (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
    };
    // WaitForInputIdle can return when an unrelated worker first goes idle.
    // Wait until the hotkey manager dispatches messages on the app's UI thread.
    let pid = app.0.id();
    app.until("hotkey manager startup", || unsafe {
        let manager = FindWindowW(w!("global_hotkey_app"), null());
        let mut owner = 0;
        !manager.is_null()
            && GetWindowThreadProcessId(manager, &mut owner) != 0
            && owner == pid
            && SendMessageTimeoutW(manager, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 250, null_mut()) != 0
    });
    let previous = hotkey(VK_P);
    app.until("Ctrl + Alt + P", || pasted(previous, width, height));

    let previous = hotkey(VK_R);
    app.until("Ctrl + Alt + R", || unsafe {
        let picker = FindWindowW(w!("ShareY.RegionPicker"), null());
        let mut owner = 0;
        !picker.is_null()
            && GetForegroundWindow() == picker
            && GetWindowThreadProcessId(picker, &mut owner) != 0
            && owner == pid
    });
    // Absolute input uses the range 0..65535. Aim at pixel centers on the
    // primary monitor and submit the whole drag as one uninterrupted sequence.
    let mouse = |dx, dy, dw_flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: dw_flags,
                ..Default::default()
            },
        },
    };
    let position = |x, y| {
        mouse(
            (x * 65536 + 32768) / width,
            (y * 65536 + 32768) / height,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_MOVE_NOCOALESCE,
        )
    };
    send(&[
        position(60, 40),
        mouse(0, 0, MOUSEEVENTF_LEFTDOWN),
        position(160, 99),
        mouse(0, 0, MOUSEEVENTF_LEFTUP),
    ]);
    app.until("region paste", || pasted(previous, 101, 60));
}

//! Reopening the executable should reveal the existing panel, never register
//! a second set of hotkeys. The wake-up message carries no user data.

#[cfg(windows)]
pub fn start(reveal: bool, open: impl Fn() + Send + 'static) -> std::io::Result<bool> {
    use windows_sys::{
        Win32::{
            Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
            System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
        },
        core::w,
    };
    // Local\ scopes the named event to the current Windows session.
    let event = unsafe {
        CreateEventW(
            std::ptr::null(),
            0,
            0,
            w!("Local\\ShareY.Rust.Open.4BA06545"),
        )
    };
    if event.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            if reveal {
                SetEvent(event);
            }
            CloseHandle(event);
        }
        return Ok(false);
    }
    let handle = event as usize;
    std::thread::spawn(move || {
        let event = handle as HANDLE;
        while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
            open();
        }
        unsafe {
            CloseHandle(event);
        }
    });
    Ok(true)
}

#[cfg(target_os = "linux")]
pub fn start(reveal: bool, open: impl Fn() + Send + 'static) -> std::io::Result<bool> {
    use std::{
        env, io,
        os::{
            linux::net::SocketAddrExt,
            unix::net::{SocketAddr, UnixDatagram},
        },
    };
    // Abstract Unix sockets vanish with the process, including after a crash.
    let display = env::var("WAYLAND_DISPLAY")
        .or_else(|_| env::var("DISPLAY"))
        .unwrap_or_default();
    let name = format!(
        "sharey.{}.{}",
        env::var("USER").unwrap_or_default(),
        display
    );
    let addr = SocketAddr::from_abstract_name(name.as_bytes())?;
    match UnixDatagram::bind_addr(&addr) {
        Ok(socket) => {
            std::thread::spawn(move || {
                while socket.recv(&mut [0]).is_ok() {
                    open();
                }
            });
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            if reveal {
                UnixDatagram::unbound()?.send_to_addr(&[1], &addr)?;
            }
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

//! Short-lived, click-through confirmation. No notification or image history.
use crate::i18n::text;
use std::{
    cell::Cell,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

thread_local! {
    static POPUP: Cell<HWND> = const { Cell::new(null_mut()) };
}

pub fn hide() {
    let hwnd = POPUP.replace(null_mut());
    if !hwnd.is_null() {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}

pub fn show() {
    hide();
    unsafe {
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor) == 0 {
            return;
        }
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let (mut dpi, mut vertical) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) < 0 {
            dpi = 96;
        }
        let scale = |px| px * dpi as i32 / 96;
        let (width, height) = (scale(252), scale(46));
        let work = info.rcWork;
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(null()),
            lpfnWndProc: Some(popup_proc),
            lpszClassName: w!("ShareY.CopyFeedback"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return;
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class.lpszClassName,
            text(w!("Screenshot copied"), w!("Capture copiée")),
            WS_POPUP,
            work.left + (work.right - work.left - width) / 2,
            work.bottom - height - scale(28),
            width,
            height,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        POPUP.set(hwnd);
        // Suppress the closing animation so a fast second capture cannot include it.
        let disabled = 1i32;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&raw const disabled).cast(),
            size_of::<i32>() as u32,
        );
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, scale(28), scale(28));
        if !region.is_null() && SetWindowRgn(hwnd, region, 0) == 0 {
            DeleteObject(region); // Windows takes ownership only on success.
        }
        if SetLayeredWindowAttributes(hwnd, 0, 248, LWA_ALPHA) == 0
            || SetTimer(hwnd, 1, 1200, None) == 0
        {
            hide();
            return;
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, key: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
            WM_TIMER | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                DestroyWindow(hwnd);
                0
            }
            WM_NCDESTROY => {
                if POPUP.get() == hwnd {
                    POPUP.set(null_mut());
                }
                DefWindowProcW(hwnd, msg, key, data)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let mut rect = RECT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                GetClientRect(hwnd, &mut rect);
                SetDCBrushColor(dc, 0x391e13);
                FillRect(dc, &rect, GetStockObject(DC_BRUSH));
                let font = CreateFontW(
                    -15 * GetDpiForWindow(hwnd) as i32 / 96,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.into(),
                    OUT_DEFAULT_PRECIS.into(),
                    CLIP_DEFAULT_PRECIS.into(),
                    CLEARTYPE_QUALITY.into(),
                    DEFAULT_PITCH.into(),
                    w!("Segoe UI"),
                );
                let previous = SelectObject(dc, font);
                SetTextColor(dc, 0xffffff);
                SetBkMode(dc, TRANSPARENT as i32);
                DrawTextW(
                    dc,
                    text(
                        w!("Screenshot copied   ·   Ctrl + V"),
                        w!("Capture copiée   ·   Ctrl + V"),
                    ),
                    -1,
                    &mut rect,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                SelectObject(dc, previous);
                DeleteObject(font);
                EndPaint(hwnd, &ps);
                0
            }
            _ => DefWindowProcW(hwnd, msg, key, data),
        }
    }
}

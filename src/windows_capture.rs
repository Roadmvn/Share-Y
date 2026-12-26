//! The calling UI thread is per-monitor DPI aware. The frozen bitmap, the
//! overlay's client area and the crop all use the same physical coordinates.
use crate::i18n::text;
use std::{
    mem::{forget, size_of},
    ptr::{copy_nonoverlapping, null, null_mut},
    thread,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmSetWindowAttribute},
            Gdi::*,
        },
        System::{DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Ole::CF_DIB},
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

fn capture_error() -> String {
    text(
        "Couldn't capture the screen. Try again.",
        "Capture impossible. Réessayez.",
    )
    .into()
}

fn pick_error() -> String {
    text(
        "Couldn't start area selection.",
        "Impossible d’afficher la sélection.",
    )
    .into()
}

fn copy_error() -> String {
    text(
        "Couldn't copy the screenshot. Try again.",
        "Copie impossible. Réessayez.",
    )
    .into()
}

pub fn capture(region: bool) -> Result<bool, String> {
    let mut pointer = POINT::default();
    if unsafe { GetCursorPos(&mut pointer) } == 0 {
        return Err(capture_error());
    }
    let bounds = if region {
        unsafe {
            Area {
                x: GetSystemMetrics(SM_XVIRTUALSCREEN),
                y: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    } else {
        monitor(pointer)?.0
    };
    let frozen = Surface::capture(bounds)?;
    // Even an immediate, full-screen copy needs a non-null clipboard owner.
    let owner = Window::new(bounds)?;
    let crop = if region {
        let mut picker = Picker::new(&frozen, bounds, pointer)?;
        let Some(area) = picker.select(owner.0)? else {
            return Ok(false);
        };
        area
    } else {
        frozen.area
    };
    copy_to_clipboard(owner.0, &frozen, crop)?;
    Ok(true)
}

type Point = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Area {
    fn from_rect(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        }
    }

    fn rect(self, pad: i32) -> RECT {
        RECT {
            left: self.x - pad,
            top: self.y - pad,
            right: self.x + self.width + pad,
            bottom: self.y + self.height + pad,
        }
    }

    fn contains(self, (x, y): Point) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    fn local(self, p: POINT) -> Point {
        (p.x - self.x, p.y - self.y)
    }

    fn selection(self, a: Point, b: Point) -> Option<Self> {
        let clamp = |(x, y): Point| (x.clamp(0, self.width - 1), y.clamp(0, self.height - 1));
        let (x, y) = clamp(a);
        let (u, v) = clamp(b);
        // A click allows another attempt. A drag includes both endpoint pixels.
        ((x, y) != (u, v)).then_some(Self {
            x: x.min(u),
            y: y.min(v),
            width: (u - x).abs() + 1,
            height: (v - y).abs() + 1,
        })
    }
}

fn monitor(point: POINT) -> Result<(Area, u32), String> {
    unsafe {
        let handle = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(handle, &mut info) == 0 {
            return Err(capture_error());
        }
        let (mut dpi, mut vertical) = (96, 96);
        if GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut vertical) < 0 {
            dpi = 96;
        }
        Ok((Area::from_rect(info.rcMonitor), dpi))
    }
}

// A positive-height, 24-bit DIB stores bottom-up BGR rows aligned to DWORDs.
// Use that layout in both GDI and CF_DIB so a crop needs only one copy per row.
const HEADER: usize = size_of::<BITMAPINFOHEADER>();

fn stride(width: i32) -> usize {
    (width as usize * 3 + 3) & !3
}

fn header(area: Area) -> Result<BITMAPINFOHEADER, String> {
    if area.width <= 0 || area.height <= 0 {
        return Err(capture_error());
    }
    let bytes = u32::try_from(stride(area.width) * area.height as usize)
        .map_err(|_| text("The image is too large.", "L’image est trop grande."))?;
    Ok(BITMAPINFOHEADER {
        biSize: HEADER as u32,
        biWidth: area.width,
        biHeight: area.height,
        biPlanes: 1,
        biBitCount: 24,
        biCompression: BI_RGB,
        biSizeImage: bytes,
        ..Default::default()
    })
}

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u8,
    area: Area,
}

impl Surface {
    fn new(bounds: Area) -> Result<Self, String> {
        let info = BITMAPINFO {
            bmiHeader: header(bounds)?,
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(capture_error());
            }
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            let surface = Self {
                dc,
                bitmap,
                bits: bits.cast(),
                area: Area {
                    x: 0,
                    y: 0,
                    ..bounds
                },
            };
            if bitmap.is_null() || bits.is_null() || SelectObject(dc, bitmap).is_null() {
                return Err(capture_error());
            }
            Ok(surface)
        }
    }

    fn capture(bounds: Area) -> Result<Self, String> {
        let image = Self::new(bounds)?;
        unsafe {
            // Let the compositor remove the launcher before the only screen read.
            DwmFlush();
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return Err(capture_error());
            }
            let ok = BitBlt(
                image.dc,
                0,
                0,
                bounds.width,
                bounds.height,
                screen,
                bounds.x,
                bounds.y,
                SRCCOPY | CAPTUREBLT,
            );
            ReleaseDC(null_mut(), screen);
            if ok == 0 {
                return Err(capture_error());
            }
        }
        Ok(image)
    }

    fn shaded(&self) -> Result<Self, String> {
        let shade = Self::new(self.area)?;
        let (w, h) = (self.area.width, self.area.height);
        let blend = BLENDFUNCTION {
            SourceConstantAlpha: 147,
            ..Default::default()
        };
        unsafe {
            SetDCBrushColor(shade.dc, 0x28130c);
            if FillRect(shade.dc, &self.area.rect(0), GetStockObject(DC_BRUSH)) == 0
                || GdiAlphaBlend(shade.dc, 0, 0, w, h, self.dc, 0, 0, w, h, blend) == 0
            {
                return Err(pick_error());
            }
        }
        Ok(shade)
    }

    fn dib(&self, crop: Area) -> Result<Block, String> {
        let info = header(crop)?;
        if crop.x < 0
            || crop.y < 0
            || crop.x > self.area.width - crop.width
            || crop.y > self.area.height - crop.height
        {
            return Err(copy_error());
        }
        let block = Block::new(CF_DIB.into(), HEADER + info.biSizeImage as usize)?;
        let first = (self.area.height - crop.y - crop.height) as usize;
        let pitch = stride(self.area.width);
        unsafe {
            // Synchronize GDI's batched writes before accessing the DIB section.
            if GdiFlush() == 0 {
                return Err(capture_error());
            }
            let locked = Locked::new(block.data)?;
            locked.0.cast::<BITMAPINFOHEADER>().write(info);
            for row in 0..crop.height as usize {
                let src = self.bits.add((first + row) * pitch + crop.x as usize * 3);
                let dest = locked.0.add(HEADER + row * stride(crop.width));
                // Never copy padding or adjacent pixels outside the selection.
                copy_nonoverlapping(src, dest, crop.width as usize * 3);
            }
        }
        Ok(block)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            // Destroying the memory DC deselects its bitmap.
            DeleteDC(self.dc);
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

const MARKERS: [*const u16; 3] = [
    w!("ExcludeClipboardContentFromMonitorProcessing"),
    w!("CanIncludeInClipboardHistory"),
    w!("CanUploadToCloudClipboard"),
];

struct Locked(*mut u8, HGLOBAL);

impl Locked {
    fn new(data: HGLOBAL) -> Result<Self, String> {
        let ptr = unsafe { GlobalLock(data) };
        if ptr.is_null() {
            return Err(copy_error());
        }
        Ok(Self(ptr.cast(), data))
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        unsafe {
            GlobalUnlock(self.1);
        }
    }
}

struct Block {
    format: u32,
    data: HGLOBAL,
}

impl Block {
    fn new(format: u32, size: usize) -> Result<Self, String> {
        if format == 0 {
            return Err(copy_error());
        }
        let data = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size) };
        if data.is_null() {
            return Err(copy_error());
        }
        Ok(Self { format, data })
    }

    fn marker(name: *const u16) -> Result<Self, String> {
        Self::new(unsafe { RegisterClipboardFormatW(name) }, size_of::<u32>())
    }

    fn publish(self) -> Result<(), String> {
        if unsafe { SetClipboardData(self.format, self.data) }.is_null() {
            return Err(copy_error());
        }
        forget(self); // The clipboard now owns this allocation.
        Ok(())
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.data);
        }
    }
}

struct Clipboard;

impl Clipboard {
    fn open(owner: HWND) -> Result<Self, String> {
        for attempt in 0..=10 {
            if unsafe { OpenClipboard(owner) } != 0 {
                return Ok(Self);
            }
            if attempt < 10 {
                thread::sleep(Duration::from_millis(20));
            }
        }
        Err(text(
            "The clipboard is busy. Try again.",
            "Le presse-papiers est occupé. Réessayez.",
        )
        .into())
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

fn copy_to_clipboard(owner: HWND, image: &Surface, crop: Area) -> Result<(), String> {
    // Finish allocation before replacing anything. Publish pixels only once
    // Windows has accepted all three privacy markers.
    let payload = [
        Block::marker(MARKERS[0])?,
        Block::marker(MARKERS[1])?,
        Block::marker(MARKERS[2])?,
        image.dib(crop)?,
    ];
    let _clipboard = Clipboard::open(owner)?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err(copy_error());
    }
    for block in payload {
        block.publish()?;
    }
    Ok(())
}

const CANCEL: u32 = WM_APP + 1;
const CAPTURE_LOST: u32 = WM_APP + 2;

// Synchronous notifications can arrive during another Win32 call. Queue them
// for the modal loop instead of lending a pointer to Rust state to Windows.
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, key: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => return 1,
            WM_CLOSE | WM_CANCELMODE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_RBUTTONDOWN => {
                PostMessageW(hwnd, CANCEL, 0, 0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if key == VK_ESCAPE as usize => {
                PostMessageW(hwnd, CANCEL, 0, 0);
            }
            WM_ACTIVATE if key as u16 == WA_INACTIVE as u16 => {
                PostMessageW(hwnd, CANCEL, 0, 0);
            }
            WM_CAPTURECHANGED => {
                PostMessageW(hwnd, CAPTURE_LOST, 0, 0);
            }
            _ => return DefWindowProcW(hwnd, msg, key, data),
        }
        0
    }
}

struct Window(HWND);

impl Window {
    fn new(bounds: Area) -> Result<Self, String> {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(null()),
                hCursor: LoadCursorW(null_mut(), IDC_CROSS),
                lpszClassName: w!("ShareY.RegionPicker"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(pick_error());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.lpszClassName,
                text(
                    w!("ShareY — Select an area"),
                    w!("ShareY — Sélectionner une zone"),
                ),
                WS_POPUP,
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            );
            if hwnd.is_null() {
                return Err(pick_error());
            }
            // Avoid a transition that would briefly expose or retain the overlay.
            let disabled = 1i32;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&raw const disabled).cast(),
                size_of::<i32>() as u32,
            );
            Ok(Self(hwnd))
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if GetCapture() == self.0 {
                ReleaseCapture();
            }
            DestroyWindow(self.0);
        }
    }
}

fn place_badge(screen: Area, size: Point, pointer: Point, drag: bool, gap: i32) -> Area {
    let width = size.0.min(screen.width);
    let height = size.1.min(screen.height);
    let right = screen.x + screen.width - width;
    let bottom = screen.y + screen.height - height;
    let (x, y) = if drag {
        let position = |p: i32, end, length| {
            if p + gap <= end {
                p + gap
            } else {
                p - gap - length
            }
        };
        (
            position(pointer.0, right, width),
            position(pointer.1, bottom, height),
        )
    } else {
        (screen.x + (screen.width - width) / 2, screen.y + gap * 2)
    };
    Area {
        x: x.clamp(screen.x, right),
        y: y.clamp(screen.y, bottom),
        width,
        height,
    }
}

struct Badge {
    screen: Area,
    dpi: i32,
    font: HFONT,
    area: Area,
    text: Vec<u16>,
}

impl Badge {
    fn new(desktop: Area, pointer: POINT) -> Result<Self, String> {
        let (mut screen, dpi) = monitor(pointer)?;
        screen.x -= desktop.x;
        screen.y -= desktop.y;
        Self::for_screen(screen, dpi as i32)
    }

    fn for_screen(screen: Area, dpi: i32) -> Result<Self, String> {
        let font = unsafe {
            CreateFontW(
                -14 * dpi / 96,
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
            )
        };
        if font.is_null() {
            return Err(pick_error());
        }
        Ok(Self {
            screen,
            dpi,
            font,
            area: screen,
            text: Vec::new(),
        })
    }

    fn layout(&mut self, dc: HDC, p: Point, drag: bool, selection: Option<Area>) {
        let caption = match selection {
            Some(s) => format!("{} × {} px", s.width, s.height),
            None if drag => "0 × 0 px".into(),
            None => text(
                "Drag to select   ·   Esc to cancel",
                "Glissez pour sélectionner   ·   Échap pour annuler",
            )
            .into(),
        };
        self.text.clear();
        self.text.extend(caption.encode_utf16());
        let mut size = SIZE::default();
        unsafe {
            let previous = SelectObject(dc, self.font);
            GetTextExtentPoint32W(dc, self.text.as_ptr(), self.text.len() as i32, &mut size);
            SelectObject(dc, previous);
        }
        let padded = (size.cx + 24 * self.dpi / 96, size.cy + 14 * self.dpi / 96);
        self.area = place_badge(self.screen, padded, p, drag, 18 * self.dpi / 96);
    }

    fn draw(&self, dc: HDC) {
        let mut r = self.area.rect(0);
        let arc = 16 * self.dpi / 96;
        unsafe {
            let saved = SaveDC(dc);
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(dc, 0x2d1a13);
            RoundRect(dc, r.left, r.top, r.right, r.bottom, arc, arc);
            SelectObject(dc, self.font);
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as i32);
            DrawTextW(
                dc,
                self.text.as_ptr(),
                self.text.len() as i32,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            RestoreDC(dc, saved);
        }
    }
}

impl Drop for Badge {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
        }
    }
}

// Only the strips swept by the three-pixel border can change. Leave the common
// interior alone, even when the selection spans several 4K displays.
fn changed_strips(previous: Area, next: Area) -> [RECT; 4] {
    let a = previous.rect(2);
    let b = next.rect(2);
    let bounds = RECT {
        left: a.left.min(b.left),
        right: a.right.max(b.right),
        top: a.top.min(b.top),
        bottom: a.bottom.max(b.bottom),
    };
    [
        RECT {
            right: a.left.max(b.left) + 3,
            ..bounds
        },
        RECT {
            left: a.right.min(b.right) - 3,
            ..bounds
        },
        RECT {
            bottom: a.top.max(b.top) + 3,
            ..bounds
        },
        RECT {
            top: a.bottom.min(b.bottom) - 3,
            ..bounds
        },
    ]
}

struct Picker<'a> {
    frozen: &'a Surface,
    shade: Surface,
    desktop: Area,
    badge: Badge,
    selection: Option<Area>,
}

impl<'a> Picker<'a> {
    fn new(frozen: &'a Surface, desktop: Area, pointer: POINT) -> Result<Self, String> {
        let shade = frozen.shaded()?;
        let mut badge = Badge::new(desktop, pointer)?;
        badge.layout(shade.dc, desktop.local(pointer), false, None);
        Ok(Self {
            frozen,
            shade,
            desktop,
            badge,
            selection: None,
        })
    }

    fn select(&mut self, hwnd: HWND) -> Result<Option<Area>, String> {
        let b = self.desktop;
        unsafe {
            // The first ShowWindow can inherit SW_HIDE from the launcher.
            // SetWindowPos then explicitly shows the picker at its physical bounds.
            ShowWindow(hwnd, SW_SHOW);
            if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
            }
            if SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                b.x,
                b.y,
                b.width,
                b.height,
                SWP_SHOWWINDOW,
            ) == 0
            {
                return Err(pick_error());
            }
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            if IsWindowVisible(hwnd) == 0 || GetForegroundWindow() != hwnd {
                return Err(pick_error());
            }
            if InvalidateRect(hwnd, null(), 0) == 0 {
                return Err(pick_error());
            }
        }
        let result = self.run(hwnd);
        unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            ShowWindow(hwnd, SW_HIDE);
        }
        result
    }

    fn run(&mut self, hwnd: HWND) -> Result<Option<Area>, String> {
        let mut anchor = None;
        let mut msg = MSG::default();
        loop {
            match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
                -1 => return Err(pick_error()),
                0 => {
                    unsafe {
                        PostQuitMessage(msg.wParam as i32);
                    }
                    return Ok(None);
                }
                _ => {}
            }
            if msg.hwnd != hwnd {
                unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                continue;
            }
            // MSG.pt is in screen pixels, including negative monitor origins.
            let p = self.desktop.local(msg.pt);
            match msg.message {
                CANCEL | WM_RBUTTONDOWN | WM_CLOSE => return Ok(None),
                WM_KEYDOWN | WM_SYSKEYDOWN if msg.wParam == VK_ESCAPE as usize => return Ok(None),
                CAPTURE_LOST if anchor.is_some() && unsafe { GetCapture() } != hwnd => {
                    return Ok(None);
                }
                WM_LBUTTONDOWN => {
                    unsafe {
                        SetCapture(hwnd);
                    }
                    if unsafe { GetCapture() } != hwnd {
                        return Err(pick_error());
                    }
                    anchor = Some(p);
                    self.update(hwnd, msg.pt, anchor)?;
                }
                WM_MOUSEMOVE if anchor.is_some() || !self.badge.screen.contains(p) => {
                    self.update(hwnd, msg.pt, anchor)?;
                }
                WM_LBUTTONUP if anchor.is_some() => {
                    let selected = anchor.take().and_then(|a| self.desktop.selection(a, p));
                    unsafe {
                        ReleaseCapture();
                    }
                    if selected.is_some() {
                        return Ok(selected);
                    }
                    self.update(hwnd, msg.pt, None)?;
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = unsafe { BeginPaint(hwnd, &mut ps) };
                    if dc.is_null() {
                        return Err(pick_error());
                    }
                    let result = self.paint(dc, Area::from_rect(ps.rcPaint));
                    unsafe {
                        EndPaint(hwnd, &ps);
                    }
                    result?;
                }
                _ => unsafe {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                },
            }
        }
    }

    fn update(&mut self, hwnd: HWND, world: POINT, anchor: Option<Point>) -> Result<(), String> {
        let point = self.desktop.local(world);
        let previous = self.selection;
        self.selection = anchor.and_then(|a| self.desktop.selection(a, point));
        let old_badge = self.badge.area;
        if !self.badge.screen.contains(point) {
            self.badge = Badge::new(self.desktop, world)?;
        }
        self.badge
            .layout(self.shade.dc, point, anchor.is_some(), self.selection);
        unsafe {
            InvalidateRect(hwnd, &old_badge.rect(0), 0);
            InvalidateRect(hwnd, &self.badge.area.rect(0), 0);
            if let (Some(old), Some(new)) = (previous, self.selection) {
                for strip in changed_strips(old, new) {
                    InvalidateRect(hwnd, &strip, 0);
                }
            } else if let Some(area) = previous.or(self.selection) {
                InvalidateRect(hwnd, &area.rect(2), 0);
            }
        }
        Ok(())
    }

    fn paint(&self, dc: HDC, clip: Area) -> Result<(), String> {
        if clip.width == 0 || clip.height == 0 {
            return Ok(());
        }
        // Both layers were built once. Repaints never sample the live screen.
        let blit = |source, area: Area| unsafe {
            BitBlt(
                dc,
                area.x,
                area.y,
                area.width,
                area.height,
                source,
                area.x,
                area.y,
                SRCCOPY,
            )
        };
        if blit(self.shade.dc, clip) == 0 {
            return Err(pick_error());
        }
        if let Some(area) = self.selection {
            if blit(self.frozen.dc, area) == 0 {
                return Err(pick_error());
            }
            unsafe {
                SetDCBrushColor(dc, 0xf26124);
                FrameRect(dc, &area.rect(2), GetStockObject(DC_BRUSH));
                FrameRect(dc, &area.rect(1), GetStockObject(WHITE_BRUSH));
                FrameRect(dc, &area.rect(0), GetStockObject(DC_BRUSH));
            }
        }
        self.badge.draw(dc);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn drag_in_both_directions_across_the_monitor_seam() {
        let desktop = area(-2560, -160, 5120, 1600);
        for x in [100, 2600] {
            for y in [50, 700] {
                let start = desktop.local(POINT {
                    x: x - 2560,
                    y: y - 160,
                });
                let end = (2700 - x, 750 - y);
                assert_eq!(
                    desktop.selection(start, end),
                    Some(area(100, 50, 2501, 651))
                );
            }
        }
        assert_eq!(
            desktop.selection((5119, 1599), (-10, -20)),
            Some(area(0, 0, 5120, 1600))
        );
        assert_eq!(
            desktop.selection((5118, 1599), (6000, 1800)),
            Some(area(5118, 1599, 2, 1))
        );
        assert_eq!(desktop.selection((4, 2), (4, 2)), None);
    }

    #[test]
    fn moving_an_edge_only_refreshes_changed_strips() {
        let old = area(100, 20, 3800, 2100);
        let next = area(100, 20, 3801, 2090);
        let strips = changed_strips(old, next).map(Area::from_rect);
        let dirty = |point| strips.iter().any(|strip| strip.contains(point));
        assert!(dirty((98, 20)));
        assert!(dirty((3902, 100)));
        assert!(dirty((600, 2109)));
        assert!(dirty((600, 2121)));
        assert!(!dirty((600, 600)));
        assert!(!dirty((3903, 100)));
    }

    #[test]
    fn badge_stays_on_the_active_monitor_at_each_scale() {
        for dpi in [96, 120, 144, 192] {
            for screen in [area(0, 160, 2560, 1440), area(2560, 0, 2560, 1600)] {
                let size = (125 * dpi / 96, 34 * dpi / 96);
                let gap = 18 * dpi / 96;
                for x in [screen.x, screen.x + screen.width - 1] {
                    for y in [screen.y, screen.y + screen.height - 1] {
                        let b = place_badge(screen, size, (x, y), true, gap);
                        assert!(!b.contains((x, y)));
                        assert!(screen.contains((b.x, b.y)));
                        assert!(screen.contains((b.x + b.width - 1, b.y + b.height - 1)));
                    }
                }
                let hint = place_badge(screen, size, (0, 0), false, gap);
                assert!((hint.x * 2 + hint.width - screen.x * 2 - screen.width).abs() <= 1);
            }
        }
    }

    fn read_block(data: HGLOBAL, size: usize) -> Vec<u8> {
        assert!(!data.is_null());
        assert!(unsafe { GlobalSize(data) } >= size);
        let locked = Locked::new(data).unwrap();
        unsafe { std::slice::from_raw_parts(locked.0, size).to_vec() }
    }

    #[test]
    fn cropped_dib_is_bottom_up_with_zeroed_padding() {
        assert_eq!(HEADER, 40);
        assert!(header(area(0, 0, 0, 1)).is_err());
        assert!(header(area(0, 0, i32::MAX, i32::MAX)).is_err());
        let source = Surface::new(area(0, 0, 8, 5)).unwrap();
        for y in 0..5 {
            for x in 0..8 {
                let color = ((200 - x - y) << 16) | ((20 + x) << 8) | (10 + y);
                assert_ne!(unsafe { SetPixelV(source.dc, x, y, color as u32) }, 0);
            }
        }
        for width in 1..=4 {
            let block = source.dib(area(2, 1, width, 3)).unwrap();
            let pitch = stride(width);
            let bytes = read_block(block.data, HEADER + pitch * 3);
            assert_eq!(block.format, 8);
            assert_eq!(&bytes[..4], &40u32.to_le_bytes());
            assert_eq!(&bytes[4..8], &width.to_le_bytes());
            assert_eq!(&bytes[8..12], &3i32.to_le_bytes());
            assert_eq!(&bytes[12..16], &[1, 0, 24, 0]);
            assert_eq!(&bytes[20..24], &((pitch * 3) as u32).to_le_bytes());
            for (row, data) in bytes[HEADER..].chunks_exact(pitch).enumerate() {
                let y = 3 - row as u8;
                let mut expected = Vec::new();
                for x in 2..2 + width as u8 {
                    expected.extend([200 - x - y, 20 + x, 10 + y]);
                }
                expected.resize(pitch, 0);
                assert_eq!(data, expected);
            }
        }
        assert!(source.dib(area(-1, 0, 1, 1)).is_err());
        assert!(source.dib(area(0, 4, 1, 2)).is_err());
        assert!(source.dib(area(7, 0, 2, 1)).is_err());
    }

    #[test]
    fn shading_keeps_the_original_pixels_intact() {
        let image = Surface::new(area(0, 0, 580, 240)).unwrap();
        let target = Surface::new(image.area).unwrap();
        unsafe {
            FillRect(image.dc, &image.area.rect(0), GetStockObject(WHITE_BRUSH));
            SetPixelV(image.dc, 50, 40, 0x7280fa);
            let mut picker = Picker {
                frozen: &image,
                shade: image.shaded().unwrap(),
                desktop: area(-200, -80, 580, 240),
                badge: Badge::for_screen(image.area, 144).unwrap(),
                selection: Some(area(30, 20, 70, 30)),
            };
            picker
                .badge
                .layout(picker.shade.dc, (99, 49), true, picker.selection);
            picker.paint(target.dc, image.area).unwrap();
            assert_eq!(GetPixel(image.dc, 50, 40), 0x7280fa);
            assert_eq!(GetPixel(image.dc, 10, 10), 0xffffff);
            assert_eq!(GetPixel(target.dc, 50, 40), 0x7280fa);
            assert_eq!(GetPixel(target.dc, 51, 40), 0xffffff);
            assert_eq!(GetPixel(target.dc, 30, 40), 0xf26124);
            assert!(GetPixel(target.dc, 10, 10) & 255 < 200);
            picker.selection = None;
            picker.paint(target.dc, area(40, 35, 20, 10)).unwrap();
            assert!(GetPixel(target.dc, 51, 40) & 255 < 200);
            assert_eq!(GetPixel(target.dc, 65, 40), 0xffffff);
        }
    }

    #[test]
    fn privacy_blocks_contain_a_zero_dword() {
        for name in MARKERS {
            let block = Block::marker(name).unwrap();
            assert_eq!(read_block(block.data, 4), [0; 4]);
        }
    }

    // An independent, ordinary popup supplies the test pixels. Paint on every
    // WM_PAINT so neither an exposure nor a synchronous repaint can erase them.
    unsafe extern "system" fn pattern_proc(
        hwnd: HWND,
        msg: u32,
        key: WPARAM,
        data: LPARAM,
    ) -> LRESULT {
        unsafe {
            if msg != WM_PAINT {
                return DefWindowProcW(hwnd, msg, key, data);
            }
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let brush = GetStockObject(DC_BRUSH);
            let painted = !dc.is_null()
                && !brush.is_null()
                && SetDCBrushColor(dc, 0x507fff) != CLR_INVALID
                && FillRect(dc, &area(0, 0, 160, 50).rect(0), brush) != 0
                && SetDCBrushColor(dc, 0x808000) != CLR_INVALID
                && FillRect(dc, &area(0, 50, 160, 70).rect(0), brush) != 0;
            let finished = !dc.is_null() && EndPaint(hwnd, &ps) != 0;
            // Never panic through a native callback. Check the status in the test.
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                if painted && finished { 1 } else { -1 },
            );
            0
        }
    }

    fn pattern_window() -> Window {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(pattern_proc),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: w!("ShareY.TestPattern"),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&class), 0);
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST,
                class.lpszClassName,
                w!("ShareY test pattern"),
                WS_POPUP,
                30,
                30,
                160,
                120,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            );
            assert!(!hwnd.is_null(), "{}", std::io::Error::last_os_error());
            let window = Window(hwnd);
            ShowWindow(hwnd, SW_SHOW);
            if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
            }
            assert_ne!(
                SetWindowPos(hwnd, HWND_TOPMOST, 30, 30, 160, 120, SWP_SHOWWINDOW),
                0
            );
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert_ne!(InvalidateRect(hwnd, null(), 0), 0);
            assert_ne!(UpdateWindow(hwnd), 0);
            assert_eq!(GetWindowLongPtrW(hwnd, GWLP_USERDATA), 1, "WM_PAINT failed");
            window
        }
    }

    // The clipboard belongs to the entire window station, even on a private
    // desktop. No non-ignored test opens it or reads any screen pixels.
    #[test]
    #[ignore = "réservé à une machine virtuelle GitHub Actions jetable"]
    fn clipboard_round_trip_ci() {
        use std::{env, process::Command, time::Instant};
        if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
            || env::var("SHAREY_TEST_CLIPBOARD").as_deref() != Ok("1")
        {
            return;
        }
        if env::var("SHAREY_READ_BACK").as_deref() == Ok("1") {
            let _open = Clipboard::open(null_mut()).unwrap();
            for name in MARKERS {
                let marker = unsafe { GetClipboardData(RegisterClipboardFormatW(name)) };
                assert_eq!(read_block(marker, 4), [0; 4]);
            }
            let data = unsafe { GetClipboardData(CF_DIB.into()) };
            let bytes = read_block(data, HEADER + 304 * 60);
            assert_eq!(&bytes[4..8], &101i32.to_le_bytes());
            assert_eq!(&bytes[8..12], &60i32.to_le_bytes());
            assert_eq!(&bytes[12..16], &[1, 0, 24, 0]);
            for (row, data) in bytes[HEADER..].as_chunks::<304>().0.iter().enumerate() {
                let bgr = if row < 20 {
                    [128, 128, 0]
                } else {
                    [80, 127, 255]
                };
                assert!(
                    data[..303]
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .all(|pixel| *pixel == bgr)
                );
                assert_eq!(data[303], 0);
            }
            println!("ShareY clipboard verified");
            return;
        }

        let owner = pattern_window();
        let deadline = Instant::now() + Duration::from_secs(5);
        // A hosted VM may still show the old desktop after the first DwmFlush.
        // Pump pending paints and use only a frame containing both exact colors.
        let image = loop {
            let mut origin = POINT::default();
            unsafe {
                let mut msg = MSG::default();
                for _ in 0..32 {
                    if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                assert_eq!(
                    GetWindowLongPtrW(owner.0, GWLP_USERDATA),
                    1,
                    "WM_PAINT failed"
                );
                assert_ne!(ClientToScreen(owner.0, &mut origin), 0);
                assert_ne!(GdiFlush(), 0);
            }
            let image = Surface::capture(area(origin.x, origin.y, 160, 120)).unwrap();
            let colors = unsafe { (GetPixel(image.dc, 15, 12), GetPixel(image.dc, 109, 68)) };
            if colors == (0x507fff, 0x808000) {
                break image;
            }
            if Instant::now() >= deadline {
                unsafe {
                    let dc = GetDC(owner.0);
                    let client = if dc.is_null() {
                        None
                    } else {
                        let samples = (GetPixel(dc, 15, 12), GetPixel(dc, 109, 68));
                        ReleaseDC(owner.0, dc);
                        Some(samples)
                    };
                    let point = POINT {
                        x: origin.x + 15,
                        y: origin.y + 12,
                    };
                    panic!(
                        "Test pattern missing after 5 s at ({}, {}), screen={colors:#x?}, client={client:#x?}, IsWindowVisible={}, GetForegroundWindow==owner {}, WindowFromPoint==owner {}",
                        origin.x,
                        origin.y,
                        IsWindowVisible(owner.0),
                        GetForegroundWindow() == owner.0,
                        WindowFromPoint(point) == owner.0
                    );
                }
            }
            thread::sleep(Duration::from_millis(40));
        };
        copy_to_clipboard(owner.0, &image, area(10, 10, 101, 60)).unwrap();
        drop(owner);
        // Prove that a separate process can paste after the owner disappears.
        let result = Command::new(env::current_exe().unwrap())
            .args(["--ignored", "clipboard_round_trip_ci", "--nocapture"])
            .env("SHAREY_READ_BACK", "1")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("ShareY clipboard verified"));
    }
}

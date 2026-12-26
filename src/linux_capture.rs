//! Linux capture uses a private X connection or Wayland pipes. No image paths.

use crate::i18n::text;
use std::env;

type CaptureResult<T> = Result<T, Box<dyn std::error::Error>>;

pub fn is_wayland() -> bool {
    match env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => true,
        Ok("x11") => false,
        _ => {
            env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
                || env::var_os("WAYLAND_SOCKET").is_some()
        }
    }
}

pub fn capture(region: bool) -> Result<bool, String> {
    let (title, result) = if is_wayland() {
        (
            text("Wayland capture failed.", "Capture Wayland impossible."),
            wayland::capture(region),
        )
    } else {
        (
            text("X11 capture failed.", "Capture X11 impossible."),
            x11::capture(region),
        )
    };
    result.map_err(|error| format!("{title} {}", error_message(error.as_ref())))
}

fn clipboard_unavailable() -> &'static str {
    text(
        "The clipboard is unavailable.",
        "Presse-papiers indisponible.",
    )
}

// Library diagnostics are in English even when the user selects French.
// ShareY's own errors already contain a localized message.
fn error_message(error: &(dyn std::error::Error + 'static)) -> String {
    use x11rb::errors::{ConnectError, ConnectionError, ParseError, ReplyError, ReplyOrIdError};

    let message = if error.is::<ConnectError>() || error.is::<ConnectionError>() {
        text(
            "Cannot connect to the X server.",
            "Connexion au serveur X impossible.",
        )
    } else if error.is::<ReplyError>() || error.is::<ReplyOrIdError>() {
        text(
            "The X server could not complete the request.",
            "Le serveur X n’a pas pu traiter la demande.",
        )
    } else if error.is::<ParseError>() {
        text(
            "Unsupported screen format.",
            "Format d’écran non pris en charge.",
        )
    } else if error.is::<arboard::Error>() {
        text(
            "Could not copy the image to the clipboard.",
            "Impossible de copier l’image dans le presse-papiers.",
        )
    } else if error.is::<png::DecodingError>() {
        text(
            "The PNG image is invalid or incomplete.",
            "L’image PNG est invalide ou incomplète.",
        )
    } else if error.is::<std::str::Utf8Error>() {
        text(
            "slurp returned an invalid selection.",
            "La zone renvoyée par slurp est invalide.",
        )
    } else if error.is::<wayland_client::ConnectError>()
        || error.is::<wayland_client::globals::GlobalError>()
    {
        text(
            "Cannot connect to the Wayland compositor.",
            "Connexion au compositeur Wayland impossible.",
        )
    } else if error.is::<wayland_client::globals::BindError>()
        || error.is::<wayland_client::DispatchError>()
        || error.is::<std::io::Error>()
    {
        clipboard_unavailable()
    } else {
        return error.to_string();
    };
    message.to_owned()
}

mod x11 {
    use super::{CaptureResult, text};
    use arboard::{Clipboard, ImageData, SetExtLinux};
    use std::{borrow::Cow, sync::Mutex, thread, time::Duration};
    use x11rb::{
        CURRENT_TIME, NONE,
        connection::Connection,
        image::{BitsPerPixel, Image, ImageOrder, PixelLayout},
        protocol::{
            Event,
            randr::ConnectionExt as _,
            render::{self, ConnectionExt as _},
            xproto::*,
        },
        rust_connection::RustConnection,
    };

    // X11 selection data is served on demand. Keep its owner alive across captures.
    static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

    pub(super) fn capture(region: bool) -> CaptureResult<bool> {
        let (conn, index) = x11rb::connect(None)?;
        let screens = &conn.setup().roots;
        let pointer = conn.query_pointer(screens[index].root)?.reply()?;
        let screen = screens.iter().find(|s| s.root == pointer.root).ok_or(text(
            "Cannot find the screen under the pointer.",
            "Écran du pointeur introuvable.",
        ))?;
        let desktop = Rectangle {
            x: 0,
            y: 0,
            width: screen.width_in_pixels,
            height: screen.height_in_pixels,
        };
        let visual = screen
            .allowed_depths
            .iter()
            .flat_map(|d| &d.visuals)
            .find(|v| v.visual_id == screen.root_visual)
            .copied()
            .ok_or(text("Unknown color format.", "Format de couleurs inconnu."))?;
        let monitor = current_monitor(&conn, &pointer).unwrap_or(desktop);
        let (drawable, area) = if region {
            let layout = PixelLayout::from_visual_type(visual)?;
            let accent = layout.encode((0x2424, 0x5757, 0xe6e6));
            let Some(selection) = pick(&conn, screen, desktop, monitor, accent)? else {
                return Ok(false);
            };
            selection
        } else {
            (screen.root, monitor)
        };
        let (mut image, _) = Image::get(&conn, drawable, area.x, area.y, area.width, area.height)?;
        // Closing this dedicated connection releases both grabs and the overlay,
        // including on cancellation or errors, before the PNG is encoded.
        drop(conn);
        let data = rgba(&mut image, visual)?;
        let mut owner = CLIPBOARD
            .lock()
            .map_err(|_| super::clipboard_unavailable())?;
        let clipboard = match *owner {
            Some(ref mut clipboard) => clipboard,
            None => owner.insert(Clipboard::new()?),
        };
        clipboard.set().exclude_from_history().image(data)?;
        Ok(true)
    }

    fn rgba<'a>(image: &'a mut Image<'_>, visual: Visualtype) -> CaptureResult<ImageData<'a>> {
        let width = usize::from(image.width());
        let height = usize::from(image.height());
        // The common BGRX layout can be converted in place, without allocating
        // a second full-screen buffer. Other visuals can have padded rows.
        if image.bits_per_pixel() == BitsPerPixel::B32
            && image.byte_order() == ImageOrder::LsbFirst
            && (visual.red_mask, visual.green_mask, visual.blue_mask) == (0xff0000, 0xff00, 0xff)
        {
            let bytes = image.data_mut();
            for pixel in bytes.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            return Ok(ImageData {
                width,
                height,
                bytes: Cow::Borrowed(bytes),
            });
        }
        let layout = PixelLayout::from_visual_type(visual)?;
        let mut bytes = Vec::with_capacity(width * height * 4);
        for y in 0..image.height() {
            for x in 0..image.width() {
                let (r, g, b) = layout.decode(image.get_pixel(x, y));
                bytes.extend_from_slice(&[(r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8, 255]);
            }
        }
        Ok(ImageData {
            width,
            height,
            bytes: bytes.into(),
        })
    }

    fn current_monitor(conn: &RustConnection, pointer: &QueryPointerReply) -> Option<Rectangle> {
        let reply = conn
            .randr_get_monitors(pointer.root, true)
            .ok()?
            .reply()
            .ok()?;
        let mut fallback = None;
        for m in reply.monitors {
            let area = Rectangle {
                x: m.x,
                y: m.y,
                width: m.width,
                height: m.height,
            };
            if contains(area, pointer.root_x, pointer.root_y) {
                return Some(area);
            }
            if m.primary || fallback.is_none() {
                fallback = Some(area);
            }
        }
        fallback
    }

    fn contains(area: Rectangle, x: i16, y: i16) -> bool {
        x >= area.x
            && x.abs_diff(area.x) < area.width
            && y >= area.y
            && y.abs_diff(area.y) < area.height
    }

    // Both endpoints are selected pixels, even when dragging up or left.
    fn bounds(a: (i16, i16), b: (i16, i16)) -> Rectangle {
        Rectangle {
            x: a.0.min(b.0),
            y: a.1.min(b.1),
            width: a.0.abs_diff(b.0).saturating_add(1),
            height: a.1.abs_diff(b.1).saturating_add(1),
        }
    }

    fn pick(
        conn: &RustConnection,
        screen: &Screen,
        desktop: Rectangle,
        monitor: Rectangle,
        accent: u32,
    ) -> CaptureResult<Option<(Pixmap, Rectangle)>> {
        let root = screen.root;
        let (w, h) = (desktop.width, desktop.height);
        let frame = conn.generate_id()?;
        let dim = conn.generate_id()?;
        let gc = conn.generate_id()?;
        let border = conn.generate_id()?;
        let window = conn.generate_id()?;
        let cursor = conn.generate_id()?;
        let font = conn.generate_id()?;
        let events =
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON1_MOTION;
        conn.create_gc(
            gc,
            root,
            &CreateGCAux::new()
                .graphics_exposures(0)
                .subwindow_mode(SubwindowMode::INCLUDE_INFERIORS)
                .foreground(screen.white_pixel)
                .background(screen.black_pixel),
        )?;
        conn.create_gc(border, root, &CreateGCAux::new().foreground(accent))?;
        // Freeze all outputs before mapping the overlay. Read back only the
        // selected rectangle from the untouched pixmap when the drag ends.
        conn.create_pixmap(screen.root_depth, frame, root, w, h)?
            .check()?;
        conn.copy_area(root, frame, gc, 0, 0, 0, 0, w, h)?.check()?;
        conn.create_pixmap(screen.root_depth, dim, root, w, h)?
            .check()?;
        conn.copy_area(frame, dim, gc, 0, 0, 0, 0, w, h)?;
        shade(conn, screen, dim, desktop)?;
        conn.open_font(font, b"cursor")?.check()?;
        // XC_crosshair and its mask in the standard X cursor font.
        conn.create_glyph_cursor(cursor, font, font, 34, 35, 0, 0, 0, 65535, 65535, 65535)?;
        let attrs = CreateWindowAux::new()
            .override_redirect(1)
            .cursor(cursor)
            .background_pixmap(dim)
            .event_mask(events | EventMask::KEY_PRESS);
        conn.create_window(
            screen.root_depth,
            window,
            root,
            0,
            0,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            screen.root_visual,
            &attrs,
        )?
        .check()?;
        let setup = conn.setup();
        let keys = conn
            .get_keyboard_mapping(setup.min_keycode, setup.max_keycode - setup.min_keycode + 1)?
            .reply()?;
        let escape = keys
            .keysyms
            .chunks(usize::from(keys.keysyms_per_keycode))
            .position(|row| row.contains(&0xff1b))
            .ok_or(text(
                "The Esc key is unavailable.",
                "Touche Échap indisponible.",
            ))? as u8
            + setup.min_keycode;
        conn.map_window(window)?.check()?;
        let grab = conn
            .grab_pointer(
                false,
                window,
                events,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                window,
                NONE,
                CURRENT_TIME,
            )?
            .reply()?;
        if grab.status != GrabStatus::SUCCESS {
            return Err(text(
                "Another app is using the mouse.",
                "Une autre application utilise la souris.",
            )
            .into());
        }
        // The key that triggered a global shortcut may still be held down.
        for attempt in 0..=20 {
            let grab = conn
                .grab_keyboard(
                    false,
                    window,
                    CURRENT_TIME,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .reply()?;
            if grab.status == GrabStatus::SUCCESS {
                break;
            }
            if grab.status != GrabStatus::ALREADY_GRABBED || attempt == 20 {
                return Err(text(
                    "Another app is using the keyboard.",
                    "Une autre application utilise le clavier.",
                )
                .into());
            }
            thread::sleep(Duration::from_millis(25));
        }
        let hint = text(HINT_EN, HINT_FR);
        let glyphs: Vec<_> = hint
            .iter()
            .map(|&byte2| Char2b { byte1: 0, byte2 })
            .collect();
        let width = conn
            .query_text_extents(gc, &glyphs)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map_or(hint.len() as i32 * 6, |metrics| metrics.overall_width);
        conn.image_text8(
            window,
            gc,
            hint_x(monitor, width),
            monitor.y + (monitor.height / 2) as i16,
            hint,
        )?;
        conn.flush()?;
        let area = drag(conn, window, frame, gc, border, escape)?;
        Ok(area.map(|rect| (frame, rect)))
    }

    // Core X11 ImageText8 expects Latin-1, with a single byte for É.
    const HINT_EN: &[u8] = b"  Drag to select an area  |  Press Esc to cancel  ";
    const HINT_FR: &[u8] = b"  Faites glisser pour choisir une zone  |  \xc9chap pour annuler  ";

    fn hint_x(monitor: Rectangle, width: i32) -> i16 {
        let offset = ((i32::from(monitor.width) - width) / 2).max(0);
        monitor.x.saturating_add(offset as i16)
    }

    fn drag(
        conn: &RustConnection,
        window: Window,
        frame: Pixmap,
        gc: Gcontext,
        border: Gcontext,
        escape: Keycode,
    ) -> CaptureResult<Option<Rectangle>> {
        let mut origin = None;
        let mut previous: Option<Rectangle> = None;
        loop {
            match conn.wait_for_event()? {
                Event::KeyPress(e) if e.detail == escape => return Ok(None),
                Event::ButtonPress(e) if e.detail == 3 => return Ok(None),
                Event::ButtonPress(e) if e.detail == 1 => {
                    origin = Some((e.event_x, e.event_y));
                    conn.clear_area(false, window, 0, 0, 0, 0)?;
                }
                Event::MotionNotify(e) => {
                    let Some(start) = origin else { continue };
                    let rect = bounds(start, (e.event_x, e.event_y));
                    if let Some(old) = previous.replace(rect) {
                        conn.clear_area(false, window, old.x, old.y, old.width, old.height)?;
                    }
                    let Rectangle {
                        x,
                        y,
                        width,
                        height,
                    } = rect;
                    conn.copy_area(frame, window, gc, x, y, x, y, width, height)?;
                    conn.poly_rectangle(
                        window,
                        border,
                        &[Rectangle {
                            width: width - 1,
                            height: height - 1,
                            ..rect
                        }],
                    )?;
                    if width > 3 && height > 3 {
                        let inner = Rectangle {
                            x: x + 1,
                            y: y + 1,
                            width: width - 3,
                            height: height - 3,
                        };
                        conn.poly_rectangle(window, gc, &[inner])?;
                    }
                }
                Event::ButtonRelease(e) if e.detail == 1 => {
                    let Some(start) = origin.take() else { continue };
                    let rect = bounds(start, (e.event_x, e.event_y));
                    if rect.width > 1 && rect.height > 1 {
                        return Ok(Some(rect));
                    }
                    previous = None;
                    conn.clear_area(false, window, 0, 0, 0, 0)?;
                }
                Event::Error(error) => {
                    let label = text("X11 error", "Erreur X11");
                    return Err(format!("{label} ({:?}).", error.error_kind).into());
                }
                _ => continue,
            }
            conn.flush()?;
        }
    }

    fn shade(
        conn: &RustConnection,
        screen: &Screen,
        dim: Pixmap,
        area: Rectangle,
    ) -> CaptureResult<()> {
        let Ok(query) = conn.render_query_pict_formats() else {
            // The crosshair and border still work on servers without XRender.
            return Ok(());
        };
        let formats = query.reply()?;
        let visual = formats
            .screens
            .iter()
            .flat_map(|s| &s.depths)
            .flat_map(|d| &d.visuals)
            .find(|v| v.visual == screen.root_visual)
            .ok_or(text(
                "This screen does not support XRender.",
                "Cet écran ne prend pas en charge XRender.",
            ))?;
        let picture = conn.generate_id()?;
        conn.render_create_picture(
            picture,
            dim,
            visual.format,
            &render::CreatePictureAux::new(),
        )?;
        let tint = render::Color {
            red: 820,
            green: 1640,
            blue: 3900,
            alpha: 26728,
        };
        conn.render_fill_rectangles(render::PictOp::OVER, picture, tint, &[area])?;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use x11rb::image::ScanlinePad;

        #[test]
        fn both_hints_are_centered_on_the_active_monitor() {
            let monitor = Rectangle {
                x: 1280,
                y: 0,
                width: 801,
                height: 600,
            };
            for hint in [HINT_EN, HINT_FR] {
                let width = hint.len() as i32 * 6;
                let left = i32::from(hint_x(monitor, width) - monitor.x);
                let right = i32::from(monitor.width) - left - width;
                assert!(left > 0 && left.abs_diff(right) <= 1);
            }
            assert_eq!(hint_x(monitor, 900), monitor.x);
            assert!(HINT_FR.windows(5).any(|s| s == b"\xc9chap"));
        }

        #[test]
        fn selection_includes_edges_in_every_direction() {
            for (x, y) in [(0, 1), (119, 79), (119, 1), (0, 79)] {
                let r = bounds((x, y), (119 - x, 80 - y));
                assert_eq!((r.x, r.y, r.width, r.height), (0, 1, 120, 79));
            }
            assert_eq!(bounds((12, 5), (12, 8)).width, 1);
        }

        #[test]
        fn monitors_do_not_share_the_boundary_pixel() {
            let left = Rectangle {
                x: -800,
                y: 50,
                width: 800,
                height: 600,
            };
            let right = Rectangle { x: 0, ..left };
            assert!(contains(left, -800, 50));
            assert!(contains(left, -1, 649));
            assert!(!contains(left, 0, 100));
            assert!(contains(right, 0, 100));
            assert!(!contains(right, -1, 49));
            assert!(!contains(right, 0, 650));
        }

        #[test]
        fn converts_bgrx_to_rgba_in_place() {
            let mut image = Image::new(
                2,
                1,
                ScanlinePad::Pad32,
                24,
                BitsPerPixel::B32,
                ImageOrder::LsbFirst,
                vec![0x00, 0x58, 0xca, 0, 0xe6, 0x57, 0x24, 42].into(),
            )
            .unwrap();
            let visual = Visualtype {
                class: VisualClass::TRUE_COLOR,
                red_mask: 0xff0000,
                green_mask: 0xff00,
                blue_mask: 0xff,
                ..Default::default()
            };
            let data = rgba(&mut image, visual).unwrap();
            assert!(matches!(data.bytes, Cow::Borrowed(_)));
            assert_eq!(
                &*data.bytes,
                &[0xca, 0x58, 0x00, 255, 0x24, 0x57, 0xe6, 255]
            );
        }

        #[test]
        fn converts_rgb565_with_row_padding_and_opaque_alpha() {
            let mut image = Image::new(
                1,
                2,
                ScanlinePad::Pad32,
                16,
                BitsPerPixel::B16,
                ImageOrder::MsbFirst,
                vec![0xf8, 0, 0, 0, 0x07, 0xe0, 0, 0].into(),
            )
            .unwrap();
            let visual = Visualtype {
                class: VisualClass::TRUE_COLOR,
                red_mask: 0xf800,
                green_mask: 0x07e0,
                blue_mask: 0x001f,
                ..Default::default()
            };
            let data = rgba(&mut image, visual).unwrap();
            assert_eq!((data.width, data.height), (1, 2));
            assert_eq!(&*data.bytes, &[255, 0, 0, 255, 0, 255, 0, 255]);
        }
    }
}

mod wayland {
    use super::{CaptureResult, text};
    use rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        fs::{OFlags, fcntl_getfl, fcntl_setfl},
        io::{Errno, write},
    };
    use std::{
        io::Cursor,
        os::fd::OwnedFd,
        process::{Command, Stdio},
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };
    use wayland_client::{
        Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry, wl_seat::WlSeat},
    };
    use wayland_protocols_wlr::data_control::v1::client::{
        zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
        zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
        zwlr_data_control_offer_v1::ZwlrDataControlOfferV1 as Offer,
        zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
    };

    const PNG: &str = "image/png";
    const PRIVATE: &str = "x-kde-passwordManagerHint";

    pub(super) fn capture(region: bool) -> CaptureResult<bool> {
        let Some(png) = screenshot(region, run)? else {
            return Ok(false);
        };
        offer(Connection::connect_to_env()?, png)?;
        Ok(true)
    }

    fn screenshot(
        region: bool,
        mut read: impl FnMut(&str, &[&str]) -> CaptureResult<Option<Vec<u8>>>,
    ) -> CaptureResult<Option<Vec<u8>>> {
        // The final "-" forces stdout. Omitting it makes grim save to disk.
        let bytes = if region {
            let Some(selection) = read("slurp", &["-d"])? else {
                return Ok(None);
            };
            let geometry = std::str::from_utf8(&selection)?.trim();
            if geometry.is_empty() {
                return Ok(None);
            }
            read("grim", &["-g", geometry, "-"])?
        } else {
            read("grim", &["-"])?
        }
        .ok_or(text("No image was received.", "Aucune image reçue."))?;
        // Reject broken or truncated data before changing clipboard ownership.
        let mut reader = png::Decoder::new(Cursor::new(&bytes)).read_info()?;
        while reader.next_row()?.is_some() {}
        reader.finish()?;
        Ok(Some(bytes))
    }

    fn run(program: &str, args: &[&str]) -> CaptureResult<Option<Vec<u8>>> {
        let timeout = if program == "slurp" { "120s" } else { "15s" };
        let output = Command::new("timeout")
            .args(["-k", "1s", timeout, program])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|_| {
                text(
                    "The timeout command from coreutils is required.",
                    "La commande timeout de coreutils est requise.",
                )
            })?;
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        // Some compositors cause slurp to print a geometry warning first.
        let last_line = diagnostic.trim().lines().next_back();
        match output.status.code() {
            Some(0) => Ok(Some(output.stdout)),
            Some(1)
                if program == "slurp"
                    && matches!(last_line, None | Some("selection cancelled")) =>
            {
                Ok(None)
            }
            Some(124 | 137) => {
                Err(text("The capture timed out.", "Délai de capture dépassé.").into())
            }
            Some(127) => Err(format!("{} {program}.", text("Install", "Installez")).into()),
            _ => {
                let reason = text(
                    "cannot capture this desktop.",
                    "ne peut pas capturer ce bureau.",
                );
                Err(format!("{program} {reason}").into())
            }
        }
    }

    // Each offer owns a separate connection. The compositor cancels it on
    // replacement, ending the event loop and releasing the previous image.
    struct Owner {
        png: Arc<Vec<u8>>,
        active: bool,
    }

    impl Owner {
        fn transfer(&self, mime: &str, fd: OwnedFd) {
            if !self.active {
                return;
            }
            match mime {
                PNG => {
                    // A slow paste must not block cancellation or other clients.
                    let image = Arc::clone(&self.png);
                    let _ = thread::Builder::new().spawn(move || send(fd, &image));
                }
                PRIVATE => send(fd, b"secret"),
                _ => {}
            }
        }
    }

    fn offer(conn: Connection, png: Vec<u8>) -> CaptureResult<()> {
        let (globals, mut queue) = registry_queue_init::<Owner>(&conn)?;
        let qh = queue.handle();
        let manager: Manager = globals.bind(&qh, 1..=1, ()).map_err(|_| {
            text(
                "This desktop does not support the wlr-data-control clipboard protocol.",
                "Ce bureau ne prend pas en charge le protocole de presse-papiers wlr-data-control.",
            )
        })?;
        let seat: WlSeat = globals.bind(&qh, 1..=1, ())?;
        let device = manager.get_data_device(&seat, &qh, ());
        let source = manager.create_data_source(&qh, ());
        source.offer(PNG.into());
        source.offer(PRIVATE.into());
        device.set_selection(Some(&source));
        let mut owner = Owner {
            png: Arc::new(png),
            active: true,
        };
        queue.roundtrip(&mut owner)?;
        if !owner.active {
            return Err(text(
                "Clipboard access was denied.",
                "Accès au presse-papiers refusé.",
            )
            .into());
        }
        thread::Builder::new()
            .name("sharey-wayland".into())
            .spawn(
                move || {
                    while owner.active && queue.blocking_dispatch(&mut owner).is_ok() {}
                },
            )?;
        Ok(())
    }

    delegate_noop!(Owner: Manager);
    delegate_noop!(Owner: ignore WlSeat);
    delegate_noop!(Owner: ignore Offer);

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Owner {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<Device, ()> for Owner {
        fn event(
            state: &mut Self,
            _: &Device,
            event: device::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                // We only publish to the clipboard. Never read other offers.
                device::Event::DataOffer { id } => id.destroy(),
                device::Event::Finished => state.active = false,
                _ => {}
            }
        }
        event_created_child!(Owner, Device, [device::EVT_DATA_OFFER_OPCODE => (Offer, ())]);
    }

    impl Dispatch<Source, ()> for Owner {
        fn event(
            state: &mut Self,
            _: &Source,
            event: source::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                source::Event::Cancelled => state.active = false,
                source::Event::Send { mime_type, fd } => state.transfer(&mime_type, fd),
                _ => {}
            }
        }
    }

    fn send(fd: OwnedFd, mut bytes: &[u8]) {
        let Ok(flags) = fcntl_getfl(&fd) else { return };
        if fcntl_setfl(&fd, flags | OFlags::NONBLOCK).is_err() {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut wait = [PollFd::new(&fd, PollFlags::OUT)];
        while !bytes.is_empty() && Instant::now() < deadline {
            match write(&fd, bytes) {
                Ok(0) => break,
                Ok(n) => bytes = &bytes[n..],
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => {
                    let Ok(timeout) =
                        Timespec::try_from(deadline.saturating_duration_since(Instant::now()))
                    else {
                        break;
                    };
                    if !matches!(poll(&mut wait, Some(&timeout)), Ok(1) | Err(Errno::INTR)) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::{Read, pipe};

        fn tiny_png() -> Vec<u8> {
            let mut bytes = Vec::new();
            let mut writer = png::Encoder::new(&mut bytes, 1, 1).write_header().unwrap();
            writer.write_image_data(&[127]).unwrap();
            writer.finish().unwrap();
            bytes
        }

        #[test]
        fn grim_always_receives_stdout_as_its_only_destination() {
            let png = tiny_png();
            let mut commands = Vec::new();
            let mut read = |program: &str, args: &[&str]| {
                commands.push((program.to_owned(), args.join("|")));
                Ok(Some(if program == "slurp" {
                    b"-300,14 120x80\n".to_vec()
                } else {
                    png.clone()
                }))
            };
            assert_eq!(screenshot(true, &mut read).unwrap().unwrap(), png);
            assert_eq!(screenshot(false, &mut read).unwrap().unwrap(), png);
            assert_eq!(
                commands,
                [
                    ("slurp".into(), "-d".into()),
                    ("grim".into(), "-g|-300,14 120x80|-".into()),
                    ("grim".into(), "-".into()),
                ]
            );
        }

        #[test]
        fn cancellation_stops_before_grim_and_clipboard_access() {
            let result = screenshot(true, |program, _| {
                assert_eq!(program, "slurp");
                Ok(None)
            })
            .unwrap();
            assert!(result.is_none());
        }

        #[test]
        fn invalid_or_truncated_png_is_rejected() {
            let mut truncated = tiny_png();
            truncated.truncate(truncated.len() - 16);
            for data in [vec![], vec![0; 128], truncated] {
                assert!(screenshot(false, |_, _| Ok(Some(data.clone()))).is_err());
            }
        }

        #[test]
        fn clipboard_offers_only_png_and_the_privacy_hint_until_replaced() {
            let png = tiny_png();
            let mut owner = Owner {
                png: Arc::new(png.clone()),
                active: true,
            };
            let paste = |owner: &Owner, mime: &str| {
                let (mut reader, writer) = pipe().unwrap();
                owner.transfer(mime, writer.into());
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).unwrap();
                bytes
            };
            assert_eq!(paste(&owner, "image/png"), png);
            assert_eq!(paste(&owner, "x-kde-passwordManagerHint"), b"secret");
            assert!(paste(&owner, "text/plain").is_empty());
            assert_eq!(paste(&owner, "image/png"), png);
            owner.active = false;
            assert!(paste(&owner, "image/png").is_empty());
        }

        #[test]
        fn clipboard_transfer_handles_an_image_larger_than_the_pipe() {
            let (mut reader, writer) = pipe().unwrap();
            let expected = vec![0x6a; 1024 * 1024];
            thread::scope(|scope| {
                scope.spawn(|| send(writer.into(), &expected));
                let mut received = Vec::new();
                reader.read_to_end(&mut received).unwrap();
                assert_eq!(received, expected);
            });
        }
    }
}

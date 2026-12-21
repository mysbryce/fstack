//! The unseen count on the app's taskbar button.
//!
//! An overlay icon (`ITaskbarList3::SetOverlayIcon`), not a flash: the icon carries the number, and Windows keeps it on the
//! button until it is cleared, which is "counted until seen". A flash carries no number, and GPUI's own `request_attention`
//! flashes only once. The window title carries the exact count; the icon shows up to 9, then "9+".
//!
//! shortcut: Windows only, as the app is; macOS has `NSDockTile` badges and Linux none that every desktop shows.

use gpui_kit::Window;

/// The icon is 32 by 32; the taskbar scales it to the size of its own.
const SIZE: usize = 32;
const RED: [u8; 3] = [0xe5, 0x48, 0x4d];

/// 5 by 7 pixels for each of `0`..`9` and `+`, one row a byte, the leftmost pixel in bit 4.
const GLYPHS: [[u8; 7]; 11] = [
    [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
    [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
    [0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111],
    [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
    [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
    [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
    [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
    [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
    [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
    [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
    [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
];

/// The badge for `count`: a red disc with the number in white, as BGRA pixels (what `CreateIconIndirect` takes).
fn badge(count: usize) -> Vec<u8> {
    let text: Vec<usize> = if count > 9 { vec![9, 10] } else { vec![count] };
    // One digit is drawn at 3 times its size, two at twice.
    let scale = if text.len() == 1 { 3 } else { 2 };
    let width = text.len() * 5 * scale + (text.len() - 1) * scale;
    let (left, top) = ((SIZE - width) / 2, (SIZE - 7 * scale) / 2);
    let lit = |x: usize, y: usize| {
        let (x, y) = (x.wrapping_sub(left), y.wrapping_sub(top));
        let (glyph, col) = (x / (6 * scale), x % (6 * scale) / scale);
        glyph < text.len() && col < 5 && y < 7 * scale && GLYPHS[text[glyph]][y / scale] >> (4 - col) & 1 == 1
    };
    let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            // The disc's edge is one pixel of coverage, so it does not step.
            let (dx, dy) = (x as f32 + 0.5 - SIZE as f32 / 2., y as f32 + 0.5 - SIZE as f32 / 2.);
            let alpha = ((SIZE as f32 / 2. + 0.5 - dx.hypot(dy)).clamp(0., 1.) * 255.) as u8;
            let [r, g, b] = if lit(x, y) { [255; 3] } else { RED };
            pixels.extend([b, g, r, alpha]);
        }
    }
    pixels
}

/// Shows `count` on the window's taskbar button, or clears it when `count` is 0. Does nothing where there is no such
/// button: a window that has no handle (a test's) or a desktop without a taskbar.
pub fn set_unseen(window: &Window, count: usize) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        // The window's own `window_handle` is GPUI's; this is the raw-window-handle one.
        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
            && let Err(err) = win::set_overlay(win32.hwnd.get() as *mut _, count)
        {
            eprintln!("fstack: could not show the count on the taskbar: {err}");
        }
    }
    #[cfg(not(windows))]
    let _ = (window, count);
}

#[cfg(windows)]
mod win {
    use super::{SIZE, badge};
    use std::cell::{Cell, RefCell};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};
    use windows::core::{HSTRING, Result};

    thread_local! {
        // COM objects of the UI thread's apartment stay on it.
        static LIST: RefCell<Option<ITaskbarList3>> = const { RefCell::new(None) };
        /// The icon the taskbar was last given, kept until the next one replaces it.
        static SHOWN: Cell<HICON> = const { Cell::new(HICON(std::ptr::null_mut())) };
    }

    fn list() -> Result<ITaskbarList3> {
        LIST.with_borrow_mut(|slot| match slot {
            Some(list) => Ok(list.clone()),
            None => {
                let list: ITaskbarList3 = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)? };
                unsafe { list.HrInit()? };
                Ok(slot.insert(list).clone())
            }
        })
    }

    fn icon(count: usize) -> Result<HICON> {
        let pixels = badge(count);
        // Its AND mask is all zeros: every pixel shows, and the color bitmap's alpha does the cutting.
        let mask = [0u8; SIZE / 8 * SIZE];
        unsafe {
            let color = CreateBitmap(SIZE as i32, SIZE as i32, 1, 32, Some(pixels.as_ptr().cast()));
            let hole = CreateBitmap(SIZE as i32, SIZE as i32, 1, 1, Some(mask.as_ptr().cast()));
            let info = ICONINFO {
                fIcon: true.into(),
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: hole,
                hbmColor: color,
            };
            let made = CreateIconIndirect(&info);
            // The icon holds its own copy.
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(hole.into());
            made
        }
    }

    pub fn set_overlay(hwnd: *mut std::ffi::c_void, count: usize) -> Result<()> {
        let list = list()?;
        let next = if count == 0 { HICON::default() } else { icon(count)? };
        let said = if count == 0 {
            HSTRING::new()
        } else {
            HSTRING::from(count.to_string())
        };
        let done = unsafe { list.SetOverlayIcon(HWND(hwnd), next, &said) };
        let old = SHOWN.replace(next);
        if !old.is_invalid() {
            let _ = unsafe { DestroyIcon(old) };
        }
        done
    }

    #[cfg(test)]
    pub fn hidden_window() -> HWND {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_POPUP};
        use windows::core::w;
        unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("fstack-taskbar-test"),
                WS_POPUP,
                0,
                0,
                16,
                16,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a window that is never shown")
    }
}

#[cfg(test)]
mod tests {
    use super::{SIZE, badge};

    /// The badge as text: `#` for white, `o` for red, `.` for outside the disc.
    fn art(count: usize) -> String {
        badge(count)
            .chunks(SIZE * 4)
            .map(|row| {
                row.chunks(4)
                    .map(|p| match (p[3], p[0]) {
                        (a, _) if a < 128 => '.',
                        (_, 255) => '#',
                        _ => 'o',
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_badge_is_a_disc_with_the_number_in_it() {
        let one = art(1);
        // The corners are outside the disc, the middle of it is red or the digit's white.
        let rows: Vec<&str> = one.lines().collect();
        assert!(rows[0].starts_with('.') && rows[0].ends_with('.'));
        assert_eq!(rows[16].chars().nth(1), Some('o'));
        assert!(one.contains('#'), "{one}");
        // Different counts draw differently, and past 9 it reads "9+".
        assert_ne!(art(1), art(2));
        assert_eq!(art(10), art(99));
        assert_ne!(art(9), art(10));
        // Never a white pixel outside the disc.
        assert!(badge(7).chunks(4).all(|p| p[3] > 0 || p[0] != 255));
    }

    /// The digit `4` at count 4, so a glyph shown mirrored or shifted shows here.
    #[test]
    fn a_digit_is_drawn_upright_and_centered() {
        let rows: Vec<String> = art(4).lines().map(str::to_owned).collect();
        let white: Vec<(usize, usize)> = rows
            .iter()
            .enumerate()
            .flat_map(|(y, r)| r.char_indices().filter(|(_, c)| *c == '#').map(move |(x, _)| (x, y)))
            .collect();
        let (x0, x1) = (
            white.iter().map(|p| p.0).min().unwrap(),
            white.iter().map(|p| p.0).max().unwrap(),
        );
        let (y0, y1) = (
            white.iter().map(|p| p.1).min().unwrap(),
            white.iter().map(|p| p.1).max().unwrap(),
        );
        // 5 by 7 at 3 times, in the middle of 32.
        assert_eq!((x1 - x0 + 1, y1 - y0 + 1), (15, 21));
        assert_eq!((x0, y0), (8, 5));
        // The bar of a 4 is its fifth row, and spans the glyph.
        assert_eq!(rows[y0 + 4 * 3].chars().filter(|c| *c == '#').count(), 15);
    }

    /// The real call, on a window that is never shown: it has no taskbar button, so nothing appears anywhere. The icon is
    /// made with GDI and handed to the shell, then taken away again.
    #[cfg(windows)]
    #[test]
    fn the_overlay_is_set_and_cleared_on_a_window_that_is_never_shown() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().expect("COM") };
        let hwnd = super::win::hidden_window();
        for count in [3, 12, 0] {
            super::win::set_overlay(hwnd.0, count).unwrap_or_else(|e| panic!("count {count}: {e}"));
        }
        unsafe { DestroyWindow(hwnd).expect("the window goes") };
    }
}

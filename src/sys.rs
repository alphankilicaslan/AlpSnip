//! Pencere / monitör yardımcıları ve tam ekran oyun algılama.
use crate::capture::{Mon, monitors};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::{QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

pub fn class_name(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n.min(128)])
}

pub fn frame_rect(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_ok() && r.right > r.left {
            return Some(r);
        }
        if GetWindowRect(h, &mut r).is_ok() && r.right > r.left {
            return Some(r);
        }
    }
    None
}

pub fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    p
}

pub fn monitor_of_window(h: HWND) -> Option<Mon> {
    let hm = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    monitors().into_iter().find(|m| m.hmon == hm)
}

pub fn monitor_under_cursor() -> Option<Mon> {
    let p = cursor_pos();
    crate::capture::monitor_from_point(p.x, p.y)
}

/// Ön plandaki pencere tam ekran bir oyun/uygulama ise ekranı döndürür.
pub fn fullscreen_target() -> Option<Mon> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return None;
        }
        let cls = class_name(fg);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "AlpSnipOverlay") {
            return None;
        }
        let mon = monitor_of_window(fg)?;
        let mut r = RECT::default();
        let covers = GetWindowRect(fg, &mut r).is_ok()
            && r.left <= mon.rect.left
            && r.top <= mon.rect.top
            && r.right >= mon.rect.right
            && r.bottom >= mon.rect.bottom;
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        let has_caption = style & WS_CAPTION.0 == WS_CAPTION.0;
        // Görev çubuğu otomatik gizliyken ekranı kaplayan normal (başlık çubuklu) pencereler oyun sayılmaz.
        if covers && !(has_caption && IsZoomed(fg).as_bool()) {
            return Some(mon);
        }
        // Çerçevesiz tam ekran (görev çubuğu üstte kalsa bile) oyunlar
        if !has_caption {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(mon.hmon, &mut mi).as_bool() {
                let w = mi.rcWork;
                if r.left <= w.left && r.top <= w.top && r.right >= w.right && r.bottom >= w.bottom && (r.right - r.left) >= (mon.rect.right - mon.rect.left) {
                    return Some(mon);
                }
            }
        }
        if let Ok(st) = SHQueryUserNotificationState() {
            // BUSY genel bir durumdur; yalnızca başlık çubuğu olmayan ön plan penceresinde güvenilir.
            if st == QUNS_RUNNING_D3D_FULL_SCREEN || (st == QUNS_BUSY && !has_caption) {
                return Some(mon);
            }
        }
        None
    }
}

/// Z sırasına göre görünür üst düzey pencerelerin çerçeve dikdörtgenleri.
pub fn window_snapshot() -> Vec<RECT> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<RECT>) };
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return BOOL(1);
            }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TRANSPARENT.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 && ex & WS_EX_TOOLWINDOW.0 != 0 {
                return BOOL(1);
            }
            let mut cloaked: u32 = 0;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
            if cloaked != 0 {
                return BOOL(1);
            }
            let cls = class_name(h);
            if matches!(cls.as_str(), "Progman" | "WorkerW") {
                return BOOL(1);
            }
            if let Some(r) = frame_rect(h) {
                if r.right - r.left > 8 && r.bottom - r.top > 8 {
                    v.push(r);
                }
            }
        }
        BOOL(1)
    }
    let mut v: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub fn contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

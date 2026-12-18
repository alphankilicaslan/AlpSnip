//! Dondurulmuş kare üzerinde bölge seçim katmanı (ham Win32 + GDI).
use crate::capture::{Bitmap, monitors};
use crate::sys;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub enum Sel {
    /// Sanal ekran koordinatlarında seçili dikdörtgen
    Rect(RECT),
    Cancel,
}

struct State {
    vr: RECT,
    orig_dc: HDC,
    dim_dc: HDC,
    orig_bmp: HBITMAP,
    dim_bmp: HBITMAP,
    old_o: HGDIOBJ,
    old_d: HGDIOBJ,
    wins: Vec<RECT>,
    dragging: bool,
    start: POINT,
    cur: POINT,
    hover: Option<RECT>,
    last_drawn: Option<RECT>,
    result: Option<Sel>,
    font: HFONT,
    dpi: i32,
}

fn norm(a: POINT, b: POINT) -> RECT {
    RECT { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x) + 1, bottom: a.y.max(b.y) + 1 }
}

fn make_dib(w: i32, h: i32, dc: HDC) -> (HBITMAP, *mut u8) {
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let b = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
        (b, bits as *mut u8)
    }
}

fn sel_rect(s: &State) -> Option<RECT> {
    if s.dragging {
        let moved = (s.cur.x - s.start.x).abs() >= 4 || (s.cur.y - s.start.y).abs() >= 4;
        if moved {
            return Some(norm(s.start, s.cur));
        }
        return s.hover;
    }
    s.hover
}

fn is_drag(s: &State) -> bool {
    s.dragging && ((s.cur.x - s.start.x).abs() >= 4 || (s.cur.y - s.start.y).abs() >= 4)
}

unsafe fn get_state<'a>(h: HWND) -> Option<&'a mut State> {
    let p = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *mut State;
    if p.is_null() { None } else { Some(unsafe { &mut *p }) }
}

fn inflate(r: RECT, d: i32) -> RECT {
    RECT { left: r.left - d, top: r.top - d, right: r.right + d, bottom: r.bottom + d }
}

fn union(a: RECT, b: RECT) -> RECT {
    RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

fn refresh(h: HWND, s: &mut State) {
    let now = sel_rect(s);
    let margin = 12 + 40 * s.dpi / 96;
    let inv = match (s.last_drawn, now) {
        (Some(a), Some(b)) => Some(union(inflate(a, margin), inflate(b, margin))),
        (Some(a), None) => Some(inflate(a, margin)),
        (None, Some(b)) => Some(inflate(b, margin)),
        _ => None,
    };
    s.last_drawn = now;
    unsafe {
        match inv {
            Some(r) => {
                let _ = InvalidateRect(Some(h), Some(&r), false);
            }
            None => {}
        }
    }
}

fn finish(h: HWND, s: &mut State, r: Sel) {
    s.result = Some(r);
    unsafe {
        let _ = ReleaseCapture();
        let _ = DestroyWindow(h);
    }
}

fn monitor_sel(s: &State, p: POINT) -> Sel {
    let (gx, gy) = (p.x + s.vr.left, p.y + s.vr.top);
    match crate::capture::monitor_from_point(gx, gy) {
        Some(m) => Sel::Rect(m.rect),
        None => Sel::Cancel,
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                if let Some(s) = get_state(h) {
                    paint(h, s);
                    return LRESULT(0);
                }
            }
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(None, IDC_CROSS).ok());
                return LRESULT(1);
            }
            WM_MOUSEMOVE => {
                if let Some(s) = get_state(h) {
                    s.cur = pt;
                    if !s.dragging {
                        let (gx, gy) = (pt.x + s.vr.left, pt.y + s.vr.top);
                        s.hover = s.wins.iter().find(|r| sys::contains(r, gx, gy)).map(|r| RECT {
                            left: r.left - s.vr.left,
                            top: r.top - s.vr.top,
                            right: r.right - s.vr.left,
                            bottom: r.bottom - s.vr.top,
                        });
                    }
                    refresh(h, s);
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                if let Some(s) = get_state(h) {
                    s.dragging = true;
                    s.start = pt;
                    s.cur = pt;
                    SetCapture(h);
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if let Some(s) = get_state(h) {
                    s.cur = pt;
                    if is_drag(s) {
                        let r = norm(s.start, s.cur);
                        let vr = s.vr;
                        finish(h, s, Sel::Rect(RECT { left: r.left + vr.left, top: r.top + vr.top, right: r.right + vr.left, bottom: r.bottom + vr.top }));
                    } else if let Some(r) = s.hover {
                        let vr = s.vr;
                        finish(h, s, Sel::Rect(RECT { left: r.left + vr.left, top: r.top + vr.top, right: r.right + vr.left, bottom: r.bottom + vr.top }));
                    } else {
                        let r = monitor_sel(s, pt);
                        finish(h, s, r);
                    }
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                if let Some(s) = get_state(h) {
                    let r = monitor_sel(s, pt);
                    finish(h, s, r);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if let Some(s) = get_state(h) {
                    let vk = wp.0 as u16;
                    if vk == VK_ESCAPE.0 {
                        finish(h, s, Sel::Cancel);
                    } else if vk == VK_RETURN.0 {
                        let p = sys::cursor_pos();
                        let lp = POINT { x: p.x - s.vr.left, y: p.y - s.vr.top };
                        let r = monitor_sel(s, lp);
                        finish(h, s, r);
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                // Odak kaybolsa bile Esc çalışsın
                if GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000 != 0 {
                    if let Some(s) = get_state(h) {
                        finish(h, s, Sel::Cancel);
                    }
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, msg, wp, lp)
    }
}

unsafe fn paint(h: HWND, s: &mut State) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(h, &mut ps);
        let rc = ps.rcPaint;
        let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
        if cw > 0 && ch > 0 {
            let mdc = CreateCompatibleDC(Some(hdc));
            let mb = CreateCompatibleBitmap(hdc, cw, ch);
            let old = SelectObject(mdc, mb.into());
            let _ = BitBlt(mdc, 0, 0, cw, ch, Some(s.dim_dc), rc.left, rc.top, SRCCOPY);
            let sel = sel_rect(s);
            if let Some(r) = sel {
                let (l, t, rr, b) = (r.left.max(rc.left), r.top.max(rc.top), r.right.min(rc.right), r.bottom.min(rc.bottom));
                if rr > l && b > t {
                    let _ = BitBlt(mdc, l - rc.left, t - rc.top, rr - l, b - t, Some(s.orig_dc), l, t, SRCCOPY);
                }
                // kenarlık
                let pen = CreatePen(PS_SOLID, 2, COLORREF(0x00F5_9E3B)); // mavi-turuncu vurgu (BGR)
                let op = SelectObject(mdc, pen.into());
                let ob = SelectObject(mdc, GetStockObject(NULL_BRUSH));
                let _ = Rectangle(mdc, r.left - rc.left, r.top - rc.top, r.right - rc.left, r.bottom - rc.top);
                SelectObject(mdc, ob);
                SelectObject(mdc, op);
                let _ = DeleteObject(pen.into());
                // etiket
                let txt = format!("{} × {} px", r.right - r.left, r.bottom - r.top);
                let mut tw: Vec<u16> = txt.encode_utf16().collect();
                let of = SelectObject(mdc, s.font.into());
                let mut tr = RECT::default();
                DrawTextW(mdc, &mut tw, &mut tr, DT_CALCRECT | DT_SINGLELINE);
                let pad = 6 * s.dpi / 96;
                let (bw, bh) = (tr.right - tr.left + pad * 2, tr.bottom - tr.top + pad);
                let mut bx = r.left;
                let mut by = r.top - bh - 4;
                if by < 0 {
                    by = r.top + 4;
                }
                bx = bx.clamp(0, (s.vr.right - s.vr.left - bw).max(0));
                let lab = RECT { left: bx - rc.left, top: by - rc.top, right: bx + bw - rc.left, bottom: by + bh - rc.top };
                let br = CreateSolidBrush(COLORREF(0x0020_1A18));
                FillRect(mdc, &lab, br);
                let _ = DeleteObject(br.into());
                SetBkMode(mdc, TRANSPARENT);
                SetTextColor(mdc, COLORREF(0x00FF_FFFF));
                let mut lr = RECT { left: lab.left + pad, top: lab.top + pad / 2, right: lab.right, bottom: lab.bottom };
                DrawTextW(mdc, &mut tw, &mut lr, DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(mdc, of);
            } else {
                // ipucu şeridi (imlecin bulunduğu monitörün üstünde)
                let hint = "Sürükle: bölge seç   •   Tıkla: pencere   •   Sağ tık / Enter: tüm ekran   •   Esc: iptal";
                let mut hw: Vec<u16> = hint.encode_utf16().collect();
                let of = SelectObject(mdc, s.font.into());
                let mut tr = RECT::default();
                DrawTextW(mdc, &mut hw, &mut tr, DT_CALCRECT | DT_SINGLELINE);
                let pad = 10 * s.dpi / 96;
                let (bw, bh) = (tr.right - tr.left + pad * 2, tr.bottom - tr.top + pad);
                let gp = (s.cur.x + s.vr.left, s.cur.y + s.vr.top);
                if let Some(m) = crate::capture::monitor_from_point(gp.0, gp.1) {
                    let cx = (m.rect.left + m.rect.right) / 2 - s.vr.left;
                    let bx = cx - bw / 2;
                    let by = m.rect.top - s.vr.top + 24 * s.dpi / 96;
                    let lab = RECT { left: bx - rc.left, top: by - rc.top, right: bx + bw - rc.left, bottom: by + bh - rc.top };
                    let br = CreateSolidBrush(COLORREF(0x0020_1A18));
                    FillRect(mdc, &lab, br);
                    let _ = DeleteObject(br.into());
                    SetBkMode(mdc, TRANSPARENT);
                    SetTextColor(mdc, COLORREF(0x00FF_FFFF));
                    let mut lr = RECT { left: lab.left + pad, top: lab.top + pad / 2, right: lab.right, bottom: lab.bottom };
                    DrawTextW(mdc, &mut hw, &mut lr, DT_SINGLELINE | DT_NOPREFIX);
                }
                SelectObject(mdc, of);
            }
            let _ = BitBlt(hdc, rc.left, rc.top, cw, ch, Some(mdc), 0, 0, SRCCOPY);
            SelectObject(mdc, old);
            let _ = DeleteObject(mb.into());
            let _ = DeleteDC(mdc);
        }
        let _ = EndPaint(h, &ps);
    }
}

/// Seçim katmanını gösterir ve kullanıcı bitirene kadar bekler.
pub fn run(frame: &Bitmap, vr: RECT) -> Sel {
    unsafe {
        let hi = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("AlpSnipOverlay");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hi.into(),
            lpszClassName: cls,
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let (w_, h_) = (vr.right - vr.left, vr.bottom - vr.top);
        let wins = sys::window_snapshot();
        let sdc = GetDC(None);
        let orig_dc = CreateCompatibleDC(Some(sdc));
        let dim_dc = CreateCompatibleDC(Some(sdc));
        ReleaseDC(None, sdc);
        let (orig_bmp, op) = make_dib(w_, h_, orig_dc);
        let (dim_bmp, dp) = make_dib(w_, h_, dim_dc);
        if op.is_null() || dp.is_null() {
            let _ = DeleteDC(orig_dc);
            let _ = DeleteDC(dim_dc);
            return Sel::Cancel;
        }
        let n = frame.data.len();
        std::ptr::copy_nonoverlapping(frame.data.as_ptr(), op, n);
        {
            let src = std::slice::from_raw_parts(frame.data.as_ptr(), n);
            let dst = std::slice::from_raw_parts_mut(dp, n);
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d[0] = s[0] >> 1;
                d[1] = s[1] >> 1;
                d[2] = s[2] >> 1;
                d[3] = 255;
            }
        }
        let old_o = SelectObject(orig_dc, orig_bmp.into());
        let old_d = SelectObject(dim_dc, dim_bmp.into());
        let cp = sys::cursor_pos();
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem() as i32;
        let font = CreateFontW(-(15 * dpi / 96), 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let st = Box::new(State {
            vr,
            orig_dc,
            dim_dc,
            orig_bmp,
            dim_bmp,
            old_o,
            old_d,
            wins,
            dragging: false,
            start: POINT::default(),
            cur: POINT { x: cp.x - vr.left, y: cp.y - vr.top },
            hover: None,
            last_drawn: None,
            result: None,
            font,
            dpi,
        });
        let sp = Box::into_raw(st);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cls,
            w!("AlpSnip"),
            WS_POPUP,
            vr.left,
            vr.top,
            w_,
            h_,
            None,
            None,
            Some(hi.into()),
            None,
        );
        let result = if let Ok(hwnd) = hwnd {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, sp as isize);
            // başlangıç vurgusu
            let s = &mut *sp;
            let (gx, gy) = (cp.x, cp.y);
            s.hover = s.wins.iter().find(|r| sys::contains(r, gx, gy)).map(|r| RECT { left: r.left - vr.left, top: r.top - vr.top, right: r.right - vr.left, bottom: r.bottom - vr.top });
            s.last_drawn = s.hover;
            let _ = ShowWindow(hwnd, SW_SHOW);
            force_foreground(hwnd);
            let _ = SetTimer(Some(hwnd), 1, 40, None);
            let _ = InvalidateRect(Some(hwnd), None, false);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            (*sp).result.take().unwrap_or(Sel::Cancel)
        } else {
            Sel::Cancel
        };
        let s = Box::from_raw(sp);
        SelectObject(s.orig_dc, s.old_o);
        SelectObject(s.dim_dc, s.old_d);
        let _ = DeleteObject(s.orig_bmp.into());
        let _ = DeleteObject(s.dim_bmp.into());
        let _ = DeleteObject(s.font.into());
        let _ = DeleteDC(s.orig_dc);
        let _ = DeleteDC(s.dim_dc);
        let _ = monitors();
        result
    }
}

unsafe fn force_foreground(hwnd: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        let cur = GetCurrentThreadId();
        let fgt = GetWindowThreadProcessId(fg, None);
        let attached = fgt != 0 && fgt != cur && windows::Win32::System::Threading::AttachThreadInput(cur, fgt, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        let _ = SetActiveWindow(hwnd);
        if attached {
            let _ = windows::Win32::System::Threading::AttachThreadInput(cur, fgt, false);
        }
    }
}

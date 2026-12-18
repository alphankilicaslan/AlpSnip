//! PNG kaydetme, panoya kopyalama, ses ve flaş efekti.
use crate::capture::Bitmap;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{FOLDERID_Pictures, FOLDERID_Screenshots, KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub fn screenshots_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("ALPSNIP_OUT") {
        let p = PathBuf::from(d);
        let _ = std::fs::create_dir_all(&p);
        return p;
    }
    unsafe {
        for (id, sub) in [(&FOLDERID_Screenshots, false), (&FOLDERID_Pictures, true)] {
            if let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_CREATE, None) {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                if !s.is_empty() {
                    let mut pb = PathBuf::from(s);
                    if sub {
                        pb.push("Screenshots");
                    }
                    if std::fs::create_dir_all(&pb).is_ok() {
                        return pb;
                    }
                }
            }
        }
    }
    let pb = alp_common::paths::desktop_dir();
    let _ = std::fs::create_dir_all(&pb);
    pb
}

pub fn unique_path() -> PathBuf {
    let t = unsafe { GetLocalTime() };
    let base = format!("AlpSnip_{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let dir = screenshots_dir();
    let mut p = dir.join(format!("{base}.png"));
    let mut n = 1;
    while p.exists() {
        p = dir.join(format!("{base}.{n}.png"));
        n += 1;
    }
    // Aynı saniyede yarış olmaması için yer tutucu dosya oluştur.
    let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(&p);
    p
}

pub fn encode_png(b: &Bitmap) -> Result<Vec<u8>, String> {
    let mut rgb = Vec::with_capacity((b.w * b.h * 3) as usize);
    for px in b.data.chunks_exact(4) {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }
    let mut out = Vec::with_capacity(rgb.len() / 3);
    {
        let mut enc = png::Encoder::new(&mut out, b.w as u32, b.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::Filter::Sub);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&rgb).map_err(|e| e.to_string())?;
        w.finish().map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// Pano sahibi olarak kullanılan gizli ileti penceresi (OpenClipboard(NULL) SetClipboardData'yı bozar).
static CLIP_OWNER: OnceLock<isize> = OnceLock::new();

fn clip_owner() -> Option<HWND> {
    let v = CLIP_OWNER.get_or_init(|| unsafe {
        CreateWindowExW(Default::default(), w!("STATIC"), w!("AlpSnipClip"), WS_POPUP, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)
            .map(|h| h.0 as isize)
            .unwrap_or(0)
    });
    if *v == 0 { None } else { Some(HWND(*v as *mut _)) }
}

fn open_clipboard() -> bool {
    let owner = clip_owner();
    for _ in 0..15 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

unsafe fn set_global(fmt: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let p = GlobalLock(h);
        if p.is_null() {
            let _ = windows::Win32::Foundation::GlobalFree(Some(h));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        let _ = GlobalUnlock(h);
        if SetClipboardData(fmt, Some(HANDLE(h.0))).is_err() {
            let _ = windows::Win32::Foundation::GlobalFree(Some(h));
            return false;
        }
        true
    }
}

/// Panoya CF_DIBV5 olarak kopyalar; döndürülen değer kopyalama sonrası pano sıra numarası.
pub fn clipboard_set_dib(b: &Bitmap) -> Option<u32> {
    let hdr_size = std::mem::size_of::<BITMAPV5HEADER>();
    let mut buf = vec![0u8; hdr_size + b.data.len()];
    let mut h = BITMAPV5HEADER::default();
    h.bV5Size = hdr_size as u32;
    h.bV5Width = b.w;
    h.bV5Height = b.h; // alttan üste
    h.bV5Planes = 1;
    h.bV5BitCount = 32;
    h.bV5Compression = BI_BITFIELDS;
    h.bV5SizeImage = b.data.len() as u32;
    h.bV5RedMask = 0x00FF_0000;
    h.bV5GreenMask = 0x0000_FF00;
    h.bV5BlueMask = 0x0000_00FF;
    h.bV5AlphaMask = 0xFF00_0000;
    h.bV5CSType = 0x7352_4742; // sRGB
    h.bV5Intent = 4; // LCS_GM_IMAGES
    unsafe {
        std::ptr::copy_nonoverlapping(&h as *const _ as *const u8, buf.as_mut_ptr(), hdr_size);
    }
    let stride = (b.w as usize) * 4;
    for y in 0..b.h as usize {
        let src = &b.data[y * stride..(y + 1) * stride];
        let dy = (b.h as usize - 1 - y) * stride;
        buf[hdr_size + dy..hdr_size + dy + stride].copy_from_slice(src);
    }
    if !open_clipboard() {
        return None;
    }
    let ok = unsafe {
        let _ = EmptyClipboard();
        set_global(17, &buf) // CF_DIBV5
    };
    let _ = unsafe { CloseClipboard() };
    let seq = unsafe { GetClipboardSequenceNumber() };
    if ok { Some(seq) } else { None }
}

/// Kayıtlı "PNG" biçimini, pano hâlâ bizimkiyse ekler.
pub fn clipboard_add_png(png: &[u8], _expect_seq: u32) {
    // Pano hâlâ bizimse (sahibi gizli pencerimiz) PNG biçimini ekle; sıra numarası
    // DIB'den sentezlenen biçimler yüzünden güvenilir değil.
    let owner = clip_owner();
    if owner.is_none() || unsafe { GetClipboardOwner() }.ok() != owner || !open_clipboard() {
        return;
    }
    unsafe {
        if GetClipboardOwner().ok() == owner {
            let fmt = RegisterClipboardFormatW(w!("PNG"));
            if fmt != 0 {
                set_global(fmt, png);
            }
        }
        let _ = CloseClipboard();
    }
}

// ---- Ses ----
static WAV: OnceLock<Vec<u8>> = OnceLock::new();

fn make_wav() -> Vec<u8> {
    let sr = 44_100u32;
    let n = (sr as f32 * 0.16) as usize;
    let mut s: Vec<i16> = Vec::with_capacity(n);
    let mut rng = 0x1234_5678u32;
    for i in 0..n {
        let t = i as f32 / sr as f32;
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((rng >> 16) as f32 / 32768.0) - 1.0;
        // iki "tık": 0 ms ve 70 ms
        let e1 = (-t * 90.0).exp();
        let e2 = if t > 0.07 { (-(t - 0.07) * 70.0).exp() } else { 0.0 };
        let tone = (t * 2.0 * std::f32::consts::PI * 1800.0).sin();
        let v = (noise * 0.6 + tone * 0.4) * (e1 + e2 * 0.8) * 0.5;
        s.push((v.clamp(-1.0, 1.0) * 32000.0) as i16);
    }
    let data_len = (s.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&sr.to_le_bytes());
    w.extend_from_slice(&(sr * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for v in s {
        w.extend_from_slice(&v.to_le_bytes());
    }
    w
}

pub fn play_shutter() {
    let wav = WAV.get_or_init(make_wav);
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

// ---- Flaş kenarlığı ----
pub fn flash_border(r: RECT) {
    std::thread::spawn(move || unsafe {
        let hi = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("AlpSnipFlash");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(flash_proc),
            hInstance: hi.into(),
            lpszClassName: cls,
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let (w_, h_) = (r.right - r.left, r.bottom - r.top);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            cls,
            w!(""),
            WS_POPUP,
            r.left,
            r.top,
            w_,
            h_,
            None,
            None,
            Some(hi.into()),
            None,
        ) else {
            return;
        };
        let t = 6.min(w_ / 4).min(h_ / 4).max(1);
        let outer = CreateRectRgn(0, 0, w_, h_);
        let inner = CreateRectRgn(t, t, w_ - t, h_ - t);
        CombineRgn(Some(outer), Some(outer), Some(inner), RGN_DIFF);
        let _ = DeleteObject(inner.into());
        SetWindowRgn(hwnd, Some(outer), false);
        let _ = SetLayeredWindowAttributes(hwnd, Default::default(), 230, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        pump(hwnd);
        for a in (0..=10).rev() {
            std::thread::sleep(std::time::Duration::from_millis(18));
            pump(hwnd);
            let _ = SetLayeredWindowAttributes(hwnd, Default::default(), (a * 23) as u8, LWA_ALPHA);
        }
        let _ = DestroyWindow(hwnd);
        let _ = HWND::default();
    });
}

/// Bu iş parçacığının iletilerini işler (pencere boyansın diye).
unsafe fn pump(_h: HWND) {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn flash_proc(h: HWND, m: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

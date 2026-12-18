//! Ekran yakalama arka uçları: Windows.Graphics.Capture -> DXGI Desktop Duplication -> GDI.
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result as WResult};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::{HMODULE, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;

/// BGRA, üstten alta, alfa her zaman 255.
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}

impl Bitmap {
    pub fn crop(&self, x: i32, y: i32, w: i32, h: i32) -> Option<Bitmap> {
        let x0 = x.clamp(0, self.w);
        let y0 = y.clamp(0, self.h);
        let x1 = (x + w).clamp(0, self.w);
        let y1 = (y + h).clamp(0, self.h);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut data = Vec::with_capacity(cw * ch * 4);
        for row in y0..y1 {
            let s = ((row * self.w + x0) as usize) * 4;
            data.extend_from_slice(&self.data[s..s + cw * 4]);
        }
        Some(Bitmap { w: cw as i32, h: ch as i32, data })
    }
}

#[derive(Clone, Copy)]
pub struct Mon {
    pub hmon: HMONITOR,
    pub rect: RECT,
}

pub fn monitors() -> Vec<Mon> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, r: *mut RECT, lp: LPARAM) -> windows::core::BOOL {
        let v = unsafe { &mut *(lp.0 as *mut Vec<Mon>) };
        v.push(Mon { hmon: h, rect: unsafe { *r } });
        TRUE
    }
    let mut v: Vec<Mon> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

pub fn monitor_from_point(x: i32, y: i32) -> Option<Mon> {
    let h = unsafe { MonitorFromPoint(windows::Win32::Foundation::POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    monitors().into_iter().find(|m| m.hmon == h)
}

pub fn virtual_rect() -> RECT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
    }
}

fn opaque(b: &mut Bitmap) {
    for px in b.data.chunks_exact_mut(4) {
        px[3] = 255;
    }
}

pub fn looks_black(b: &Bitmap) -> bool {
    let n = (b.w as usize) * (b.h as usize);
    if n == 0 {
        return true;
    }
    let step = (n / 997).max(1);
    let mut i = 0;
    while i < n {
        let p = &b.data[i * 4..i * 4 + 3];
        if p[0] != 0 || p[1] != 0 || p[2] != 0 {
            return false;
        }
        i += step;
    }
    true
}

// ---------------- D3D cihaz önbelleği ----------------
struct Dev {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
}
unsafe impl Send for Dev {}
const DEFAULT_ADAPTER: u32 = u32::MAX;
static DEVS: Mutex<Vec<(u32, Dev)>> = Mutex::new(Vec::new());
static CAP_LOCK: Mutex<()> = Mutex::new(());

fn get_dev(key: u32, adapter: Option<&IDXGIAdapter>) -> WResult<(ID3D11Device, ID3D11DeviceContext)> {
    let mut g = DEVS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, d)) = g.iter().find(|(k, _)| *k == key) {
        return Ok((d.dev.clone(), d.ctx.clone()));
    }
    let mut dev: Option<ID3D11Device> = None;
    let mut ctx: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            adapter,
            if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )?;
    }
    let (dev, ctx) = (dev.ok_or_else(windows::core::Error::empty)?, ctx.ok_or_else(windows::core::Error::empty)?);
    g.push((key, Dev { dev: dev.clone(), ctx: ctx.clone() }));
    Ok((dev, ctx))
}

fn drop_devs() {
    DEVS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

// ---------------- FP16 / HDR ----------------
fn f16_to_f32(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = if e == 0 {
        if m == 0 {
            s << 31
        } else {
            let mut e2 = 127 - 15 + 1;
            let mut m2 = m;
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            (s << 31) | ((e2 as u32) << 23) | ((m2 & 0x3ff) << 13)
        }
    } else if e == 31 {
        (s << 31) | 0x7f80_0000 | (m << 13)
    } else {
        (s << 31) | ((e + 112) << 23) | (m << 13)
    };
    f32::from_bits(bits)
}

fn tonemap_to_srgb8(v: f32) -> u8 {
    // scRGB: 1.0 = 80 nit. SDR beyaz ~ 203 nit -> ölçek 1/2.5; Reinhard benzeri yumuşak kırpma.
    let mut x = (v.max(0.0)) / 2.5;
    if x > 0.8 {
        x = 0.8 + 0.2 * (1.0 - (-(x - 0.8) / 0.2).exp());
    }
    let x = x.clamp(0.0, 1.0);
    let s = if x <= 0.003_130_8 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0 + 0.5) as u8
}

fn readback(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, tex: &ID3D11Texture2D, w: i32, h: i32) -> WResult<Bitmap> {
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        let mut sd = desc;
        sd.Usage = D3D11_USAGE_STAGING;
        sd.BindFlags = 0;
        sd.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        sd.MiscFlags = 0;
        sd.MipLevels = 1;
        sd.ArraySize = 1;
        sd.SampleDesc.Count = 1;
        sd.SampleDesc.Quality = 0;
        let mut st: Option<ID3D11Texture2D> = None;
        dev.CreateTexture2D(&sd, None, Some(&mut st))?;
        let st = st.ok_or_else(windows::core::Error::empty)?;
        ctx.CopyResource(&st, tex);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let (cw, ch) = ((w.min(desc.Width as i32)) as usize, (h.min(desc.Height as i32)) as usize);
        let mut out = vec![0u8; cw * ch * 4];
        let base = m.pData as *const u8;
        for y in 0..ch {
            let dst = &mut out[y * cw * 4..(y + 1) * cw * 4];
            match desc.Format {
                DXGI_FORMAT_R16G16B16A16_FLOAT => {
                    let row = std::slice::from_raw_parts(base.add(y * m.RowPitch as usize), cw * 8);
                    for x in 0..cw {
                        let r = f16_to_f32(u16::from_le_bytes([row[x * 8], row[x * 8 + 1]]));
                        let g = f16_to_f32(u16::from_le_bytes([row[x * 8 + 2], row[x * 8 + 3]]));
                        let b = f16_to_f32(u16::from_le_bytes([row[x * 8 + 4], row[x * 8 + 5]]));
                        dst[x * 4] = tonemap_to_srgb8(b);
                        dst[x * 4 + 1] = tonemap_to_srgb8(g);
                        dst[x * 4 + 2] = tonemap_to_srgb8(r);
                        dst[x * 4 + 3] = 255;
                    }
                }
                DXGI_FORMAT_R10G10B10A2_UNORM => {
                    let row = std::slice::from_raw_parts(base.add(y * m.RowPitch as usize), cw * 4);
                    for x in 0..cw {
                        let v = u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]);
                        dst[x * 4] = (((v >> 20) & 0x3ff) >> 2) as u8;
                        dst[x * 4 + 1] = (((v >> 10) & 0x3ff) >> 2) as u8;
                        dst[x * 4 + 2] = ((v & 0x3ff) >> 2) as u8;
                        dst[x * 4 + 3] = 255;
                    }
                }
                _ => {
                    // B8G8R8A8 (veya R8G8B8A8 için kanal takası)
                    let src = std::slice::from_raw_parts(base.add(y * m.RowPitch as usize), cw * 4);
                    dst.copy_from_slice(src);
                    if desc.Format == DXGI_FORMAT_R8G8B8A8_UNORM {
                        for px in dst.chunks_exact_mut(4) {
                            px.swap(0, 2);
                        }
                    }
                }
            }
        }
        ctx.Unmap(&st, 0);
        let mut b = Bitmap { w: cw as i32, h: ch as i32, data: out };
        opaque(&mut b);
        Ok(b)
    }
}

// ---------------- Arka uç 1: Windows.Graphics.Capture ----------------
pub fn capture_wgc(hmon: HMONITOR) -> WResult<Bitmap> {
    let (dev, ctx) = get_dev(DEFAULT_ADAPTER, None)?;
    unsafe {
        let dxgi: IDXGIDevice = dev.cast()?;
        let wdev: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = interop.CreateForMonitor(hmon)?;
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&wdev, DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture()?;
        let t0 = Instant::now();
        let frame = loop {
            if let Ok(f) = pool.TryGetNextFrame() {
                break f;
            }
            if t0.elapsed() > Duration::from_millis(700) {
                let _ = session.Close();
                let _ = pool.Close();
                return Err(windows::core::Error::new(windows::core::HRESULT(0x8000_000Fu32 as i32), "WGC zaman aşımı"));
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let surf = frame.Surface()?;
        let access: IDirect3DDxgiInterfaceAccess = surf.cast()?;
        let tex: ID3D11Texture2D = access.GetInterface()?;
        let cs = frame.ContentSize()?;
        let res = readback(&dev, &ctx, &tex, cs.Width, cs.Height);
        let _ = frame.Close();
        let _ = session.Close();
        let _ = pool.Close();
        res
    }
}

// ---------------- Arka uç 2: DXGI Desktop Duplication ----------------
pub fn capture_dxgi(hmon: HMONITOR) -> WResult<Bitmap> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut ai = 0u32;
        loop {
            let adapter = match factory.EnumAdapters1(ai) {
                Ok(a) => a,
                Err(_) => break,
            };
            let mut oi = 0u32;
            while let Ok(output) = adapter.EnumOutputs(oi) {
                oi += 1;
                let desc = output.GetDesc()?;
                if desc.Monitor != hmon {
                    continue;
                }
                let (dev, ctx) = get_dev(ai, Some(&adapter.cast::<IDXGIAdapter>()?))?;
                let dup = match output.cast::<IDXGIOutput5>() {
                    Ok(o5) => {
                        let fm = [DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT];
                        o5.DuplicateOutput1(&dev, 0, &fm).or_else(|_| output.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev))?
                    }
                    Err(_) => output.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev)?,
                };
                let (w, h) = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left, desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top);
                let t0 = Instant::now();
                loop {
                    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
                    let mut res: Option<IDXGIResource> = None;
                    match dup.AcquireNextFrame(100, &mut info, &mut res) {
                        Ok(()) => {
                            let r = res.and_then(|r| r.cast::<ID3D11Texture2D>().ok());
                            if let Some(tex) = r {
                                if info.LastPresentTime != 0 || t0.elapsed() > Duration::from_millis(250) {
                                    let bmp = readback(&dev, &ctx, &tex, w, h);
                                    let _ = dup.ReleaseFrame();
                                    return bmp;
                                }
                            }
                            let _ = dup.ReleaseFrame();
                        }
                        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                        Err(e) => return Err(e),
                    }
                    if t0.elapsed() > Duration::from_millis(600) {
                        return Err(windows::core::Error::new(windows::core::HRESULT(0x8000_000Fu32 as i32), "DXGI zaman aşımı"));
                    }
                }
            }
            ai += 1;
        }
    }
    Err(windows::core::Error::new(windows::core::HRESULT(0x8000_0004u32 as i32), "DXGI çıkışı bulunamadı"))
}

// ---------------- Arka uç 3: GDI ----------------
pub fn capture_gdi(r: RECT) -> WResult<Bitmap> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    unsafe {
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(Some(mdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0);
        let hbm = match hbm {
            Ok(b) => b,
            Err(e) => {
                let _ = DeleteDC(mdc);
                ReleaseDC(None, sdc);
                return Err(e);
            }
        };
        let old = SelectObject(mdc, hbm.into());
        let ok = BitBlt(mdc, 0, 0, w, h, Some(sdc), r.left, r.top, SRCCOPY | CAPTUREBLT);
        let mut out = Bitmap { w, h, data: vec![0u8; (w as usize) * (h as usize) * 4] };
        if ok.is_ok() {
            std::ptr::copy_nonoverlapping(bits as *const u8, out.data.as_mut_ptr(), out.data.len());
        }
        SelectObject(mdc, old);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        ok?;
        opaque(&mut out);
        Ok(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backend {
    Wgc,
    Dxgi,
    Gdi,
}
impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::Wgc => "Windows.Graphics.Capture",
            Backend::Dxgi => "DXGI Desktop Duplication",
            Backend::Gdi => "GDI BitBlt",
        }
    }
}

pub fn capture_with(b: Backend, m: &Mon) -> WResult<Bitmap> {
    let _g = CAP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match b {
        Backend::Wgc => capture_wgc(m.hmon),
        Backend::Dxgi => capture_dxgi(m.hmon),
        Backend::Gdi => capture_gdi(m.rect),
    }
}

/// Yedekli zincir: ilk siyah olmayan sonucu döndürür.
pub fn capture_monitor(m: &Mon) -> Option<(Bitmap, Backend, u128)> {
    let t0 = Instant::now();
    let mut fallback: Option<(Bitmap, Backend)> = None;
    for b in [Backend::Wgc, Backend::Dxgi, Backend::Gdi] {
        match capture_with(b, m) {
            Ok(bmp) => {
                if !looks_black(&bmp) {
                    return Some((bmp, b, t0.elapsed().as_millis()));
                }
                alp_common::log::warn("capture", &format!("{} siyah kare döndürdü, sonraki arka uç deneniyor", b.name()));
                if fallback.is_none() {
                    fallback = Some((bmp, b));
                }
            }
            Err(e) => {
                alp_common::log::warn("capture", &format!("{} başarısız: {e}", b.name()));
                if b != Backend::Gdi {
                    drop_devs();
                }
            }
        }
    }
    fallback.map(|(b, k)| (b, k, t0.elapsed().as_millis()))
}

/// Tüm sanal ekranı (tüm monitörler) tek bitmap olarak birleştirir.
pub fn capture_virtual() -> Option<(Bitmap, RECT)> {
    let vr = virtual_rect();
    let (vw, vh) = (vr.right - vr.left, vr.bottom - vr.top);
    let mut canvas = Bitmap { w: vw, h: vh, data: vec![0u8; (vw as usize) * (vh as usize) * 4] };
    for px in canvas.data.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let mut any = false;
    for m in monitors() {
        if let Some((b, _, _)) = capture_monitor(&m) {
            any = true;
            let (ox, oy) = (m.rect.left - vr.left, m.rect.top - vr.top);
            for y in 0..b.h {
                let dy = oy + y;
                if dy < 0 || dy >= vh {
                    continue;
                }
                let n = b.w.min(vw - ox).max(0) as usize;
                let s = (y * b.w) as usize * 4;
                let d = ((dy * vw + ox) as usize) * 4;
                canvas.data[d..d + n * 4].copy_from_slice(&b.data[s..s + n * 4]);
            }
        }
    }
    if any { Some((canvas, vr)) } else { None }
}

/// İlk gerçek yakalamanın hızlı olması için aygıtları/WinRT'yi ısıtır.
pub fn prewarm() {
    if let Some(m) = monitors().first() {
        let _ = capture_with(Backend::Wgc, m);
        let _ = capture_with(Backend::Dxgi, m);
    }
}

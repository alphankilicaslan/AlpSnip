//! Yakalama iş parçacığı: komutları alır, yakalar, kaydeder, panoya koyar, bildirim gösterir.
use crate::capture::{self, Bitmap, Mon};
use crate::{output, overlay, settings, sys};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::OnceLock;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    /// PrtSc: oyunda anında, değilse bölge seçimi
    Auto,
    /// Shift+PrtSc
    Region,
    /// Ctrl+PrtSc
    Monitor,
    /// Alt+PrtSc
    Window,
}

static TX: OnceLock<Sender<Cmd>> = OnceLock::new();
static BUSY: AtomicBool = AtomicBool::new(false);

/// Kanca iş parçacığından çağrılır: bloklamaz.
pub fn send(c: Cmd) {
    if BUSY.load(Ordering::Relaxed) {
        return;
    }
    if let Some(tx) = TX.get() {
        let _ = tx.send(c);
    }
}

pub fn start() {
    let (tx, rx) = channel::<Cmd>();
    let _ = TX.set(tx);
    std::thread::Builder::new()
        .name("alpsnip-worker".into())
        .spawn(move || {
            crate::capture::prewarm();
            trim_memory();
            while let Ok(c) = rx.recv() {
                BUSY.store(true, Ordering::Relaxed);
                handle(c);
                BUSY.store(false, Ordering::Relaxed);
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(2000));
                    trim_memory();
                });
                while rx.try_recv().is_ok() {}
            }
        })
        .ok();
}

fn handle(c: Cmd) {
    match c {
        Cmd::Auto => match sys::fullscreen_target() {
            Some(m) => instant_monitor(m, true),
            None => region(),
        },
        Cmd::Region => region(),
        Cmd::Monitor => {
            let game = sys::fullscreen_target().is_some();
            if let Some(m) = sys::fullscreen_target().or_else(sys::monitor_under_cursor) {
                instant_monitor(m, game);
            }
        }
        Cmd::Window => active_window(),
    }
}

fn instant_monitor(m: Mon, game: bool) {
    match capture::capture_monitor(&m) {
        Some((b, be, ms)) => {
            alp_common::log::info("capture", &format!("{} {}x{} {} ms", be.name(), b.w, b.h, ms));
            finish(b, game, Some(m.rect));
        }
        None => alp_common::log::error("capture", "Hiçbir arka uç ekran görüntüsü alamadı", None),
    }
}

fn active_window() {
    if let Some(m) = sys::fullscreen_target() {
        return instant_monitor(m, true);
    }
    let fg = unsafe { GetForegroundWindow() };
    let Some(fr) = (!fg.0.is_null()).then(|| sys::frame_rect(fg)).flatten() else {
        if let Some(m) = sys::monitor_under_cursor() {
            instant_monitor(m, false);
        }
        return;
    };
    let Some(m) = sys::monitor_of_window(fg) else { return };
    if let Some((b, _, _)) = capture::capture_monitor(&m) {
        if let Some(c) = b.crop(fr.left - m.rect.left, fr.top - m.rect.top, fr.right - fr.left, fr.bottom - fr.top) {
            finish(c, false, Some(fr));
        }
    }
}

fn region() {
    let Some((frame, vr)) = capture::capture_virtual() else {
        alp_common::log::error("capture", "Bölge seçimi için ekran alınamadı", None);
        return;
    };
    match overlay::run(&frame, vr) {
        overlay::Sel::Rect(r) => {
            if let Some(c) = frame.crop(r.left - vr.left, r.top - vr.top, r.right - r.left, r.bottom - r.top) {
                // katmanın kaybolması için kısa bekleme (flaş kenarlığı doğru yerde görünsün)
                finish(c, false, Some(r));
            }
        }
        overlay::Sel::Cancel => {}
    }
}

/// Kaydet + panoya kopyala + bildirim.
pub fn finish(bmp: Bitmap, game: bool, flash_rect: Option<RECT>) {
    let s = settings::get();
    let seq = output::clipboard_set_dib(&bmp);
    if s.sound {
        output::play_shutter();
    }
    if s.flash && !game {
        if let Some(r) = flash_rect {
            output::flash_border(r);
        }
    }
    let path = output::unique_path();
    std::thread::spawn(move || match output::encode_png(&bmp) {
        Ok(png) => {
            if let Err(e) = std::fs::write(&path, &png) {
                let _ = std::fs::remove_file(&path);
                alp_common::log::error("output", "PNG yazılamadı", Some(&e));
                alp_common::toast::show("Kaydedilemedi", &e.to_string(), None);
                return;
            }
            if let Some(sq) = seq {
                output::clipboard_add_png(&png, sq);
            }
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            alp_common::log::info("output", &format!("Kaydedildi: {}", path.display()));
            // Oyun içinde ekrana hiçbir şey çizilmez (bildirim de yok): oyunu bölmemek için.
            if game {
                return;
            }
            let p = path.to_string_lossy().to_string();
            alp_common::toast::show(
                "Ekran görüntüsü kaydedildi",
                &name,
                Some(Box::new(move || {
                    let _ = alp_common::elevation::shell_execute_unelevated(&p, "", None);
                })),
            );
        }
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            alp_common::log::error("output", &format!("PNG kodlanamadı: {e}"), None);
        }
    });
}

/// Boştayken çalışma kümesini küçültür (hedef: < 15 MB RAM).
pub fn trim_memory() {
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

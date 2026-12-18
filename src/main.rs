#![windows_subsystem = "windows"]
//! AlpSnip - oyunlarda da çalışan hızlı ekran görüntüsü aracı.
mod capture;
mod hook;
mod output;
mod overlay;
mod settings;
mod sys;
mod worker;

use alp_common::tray::{TrayEvent, TrayHandle, TrayItem};
use alp_common::{autostart, elevation, log, single_instance, toast, tray, update, wide};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{HANDLE, WPARAM, LPARAM};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Console::*;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
use windows::core::PCWSTR;

const APP: &str = "AlpSnip";
const APP_ID: &str = "alpsnip";
const VERSION: &str = env!("CARGO_PKG_VERSION");

static MAIN_TID: AtomicU32 = AtomicU32::new(0);
static TRAY: OnceLock<TrayHandle> = OnceLock::new();

const ID_REGION: u32 = 1;
const ID_FOLDER: u32 = 2;
const ID_SOUND: u32 = 3;
const ID_WINPRTSC: u32 = 4;
const ID_AUTOSTART: u32 = 5;
const ID_ELEVATED: u32 = 6;
const ID_UPDATE: u32 = 7;
const ID_VERSION: u32 = 8;
const ID_QUIT: u32 = 9;

/// GUI uygulamasından konsola yazabilmek için ebeveyn konsoluna bağlanır.
fn attach_console() {
    unsafe {
        let cur = GetStdHandle(STD_OUTPUT_HANDLE).unwrap_or_default();
        if !cur.is_invalid() && !cur.0.is_null() {
            return; // yönlendirme / boru zaten var
        }
        if AttachConsole(ATTACH_PARENT_PROCESS).is_ok() {
            let name = wide("CONOUT$");
            if let Ok(h) = CreateFileW(
                PCWSTR(name.as_ptr()),
                0xC000_0000u32,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
                let _ = SetStdHandle(STD_ERROR_HANDLE, h);
            }
        }
    }
    let _ = HANDLE::default();
}

fn out(s: &str) {
    use std::io::Write;
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{s}");
    let _ = o.flush();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = args.first().map(|s| s.to_lowercase()).unwrap_or_default();
    match flag.as_str() {
        "--version" | "-v" => {
            attach_console();
            out(&format!("{APP} {VERSION}"));
        }
        "--capture-full" => {
            attach_console();
            cli_capture_full(args.get(1).map(String::as_str));
        }
        "--capture-test" => {
            attach_console();
            cli_capture_test(args.get(1).map(String::as_str));
        }
        "--setup-task" => {
            log::init(APP);
            let r = autostart::install_logon_task(APP, "", true).and_then(|_| autostart::set_run_key(APP, false, ""));
            if let Err(e) = r {
                log::error("setup", "Görev kurulamadı", Some(&*e));
                std::process::exit(1);
            }
        }
        "--remove-task" => {
            log::init(APP);
            let _ = autostart::remove_logon_task(APP);
        }
        "--install" => {
            log::init(APP);
            attach_console();
            cli_install();
        }
        "--uninstall" => {
            log::init(APP);
            attach_console();
            cli_uninstall();
        }
        _ => run_tray(),
    }
}

fn cli_capture_full(path: Option<&str>) {
    log::init(APP);
    let Some(path) = path else {
        out("Kullanım: alpsnip --capture-full <cikti.png>");
        return;
    };
    let mons = capture::monitors();
    let prim = mons.iter().find(|m| m.rect.left == 0 && m.rect.top == 0).or(mons.first());
    let Some(m) = prim else {
        out("Monitör bulunamadı");
        return;
    };
    match capture::capture_monitor(m) {
        Some((b, be, ms)) => {
            let ok = output::encode_png(&b).map(|p| std::fs::write(path, p));
            out(&format!("Arka uç: {} | {}x{} | yakalama {} ms | dosya: {} ({})", be.name(), b.w, b.h, ms, path, if matches!(ok, Ok(Ok(()))) { "yazıldı" } else { "YAZILAMADI" }));
        }
        None => out("Hiçbir arka uç başarılı olmadı"),
    }
}

fn cli_capture_test(dir: Option<&str>) {
    log::init(APP);
    let dir = std::path::PathBuf::from(dir.unwrap_or("."));
    let _ = std::fs::create_dir_all(&dir);
    for (i, m) in capture::monitors().iter().enumerate() {
        out(&format!("Monitör {i}: {}x{} @ ({},{})", m.rect.right - m.rect.left, m.rect.bottom - m.rect.top, m.rect.left, m.rect.top));
        for be in [capture::Backend::Wgc, capture::Backend::Dxgi, capture::Backend::Gdi] {
            let _ = capture::capture_with(be, m); // ısınma turu
            let t0 = std::time::Instant::now();
            match capture::capture_with(be, m) {
                Ok(b) => {
                    let ms = t0.elapsed().as_millis();
                    let f = dir.join(format!("mon{i}_{:?}.png", be));
                    let w = output::encode_png(&b).map(|p| std::fs::write(&f, p));
                    out(&format!("  {:<26} OK  {:>4} ms  siyah={}  {}", be.name(), ms, capture::looks_black(&b), if matches!(w, Ok(Ok(()))) { f.display().to_string() } else { "yazılamadı".into() }));
                }
                Err(e) => out(&format!("  {:<26} HATA {}", be.name(), e)),
            }
        }
    }
}

fn exe_str() -> String {
    alp_common::paths::exe_path().to_string_lossy().to_string()
}

fn cli_install() {
    settings::update(|s| {
        s.autostart = true;
        s.run_elevated = false;
    });
    let _ = autostart::set_run_key(APP, true, "");
    settings::apply_disable_win_prtsc();
    let _ = elevation::shell_execute_unelevated(&exe_str(), "", None);
    out("AlpSnip kuruldu: başlangıçta çalışacak, Windows PrtSc eşlemesi kapatıldı.");
}

fn cli_uninstall() {
    let _ = autostart::set_run_key(APP, false, "");
    if autostart::remove_logon_task(APP).is_err() && task_exists() {
        let _ = elevation::relaunch_elevated("--remove-task");
    }
    settings::restore_win_prtsc();
    let _ = single_instance::send_to_running(APP, "quit");
    out("AlpSnip kaldırıldı: otomatik başlatma silindi, Windows PrtSc ayarı geri yüklendi.");
}

fn task_exists() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", APP])
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn item(id: u32, label: &str, checked: bool) -> TrayItem {
    TrayItem::new(id, label, checked)
}

fn build_items() -> Vec<TrayItem> {
    let s = settings::get();
    vec![
        item(ID_REGION, "Ekran görüntüsü al (bölge)", false),
        item(ID_FOLDER, "Ekran görüntüleri klasörünü aç", false),
        TrayItem::separator(),
        item(ID_SOUND, "Ses efekti", s.sound),
        item(ID_WINPRTSC, "Windows'un PrtSc ayarını devre dışı bırak", s.disable_win_prtsc),
        item(ID_AUTOSTART, "Başlangıçta çalıştır", s.autostart),
        item(ID_ELEVATED, "Yönetici yetkisiyle başlat (yönetici olarak çalışan oyunlar için)", s.run_elevated),
        TrayItem::separator(),
        item(ID_UPDATE, "Güncellemeleri denetle", false),
        item(ID_VERSION, &format!("Sürüm {VERSION}"), false),
        item(ID_QUIT, "Çıkış", false),
    ]
}

fn quit() {
    if let Some(t) = TRAY.get() {
        t.remove();
    }
    settings::restore_win_prtsc();
    unsafe {
        let _ = PostThreadMessageW(MAIN_TID.load(Ordering::Relaxed), WM_QUIT, WPARAM(0), LPARAM(0));
    }
}

fn set_check(id: u32, v: bool) {
    if let Some(t) = TRAY.get() {
        t.set_checked(id, v);
    }
}

fn apply_run_key() {
    if settings::test_mode() {
        return;
    }
    let s = settings::get();
    let _ = autostart::set_run_key(APP, s.autostart && !s.run_elevated, "");
}

fn set_elevated_task(enable: bool) -> bool {
    let arg = if enable { "--setup-task" } else { "--remove-task" };
    if elevation::is_elevated() {
        let r = if enable { autostart::install_logon_task(APP, "", true) } else { autostart::remove_logon_task(APP) };
        return r.is_ok();
    }
    let _ = elevation::relaunch_elevated(arg);
    task_exists() == enable
}

fn manual_update_check() {
    toast::show("Güncellemeler denetleniyor", "Lütfen bekleyin...", None);
    match update::check(APP_ID, VERSION) {
        Some(info) => {
            toast::show("Güncelleme bulundu", &format!("Sürüm {} indiriliyor...", info.latest_version), None);
            match update::apply_self_update(&info, true) {
                Ok(true) => std::process::exit(0),
                _ => toast::show("Güncelleme uygulanamadı", "Daha sonra tekrar deneyin.", None),
            }
        }
        None => toast::show("AlpSnip güncel", &format!("Sürüm {VERSION}"), None),
    }
}

fn on_menu(id: u32) {
    match id {
        ID_REGION => worker::send(worker::Cmd::Region),
        ID_FOLDER => {
            let d = output::screenshots_dir();
            let _ = elevation::shell_execute_unelevated(&d.to_string_lossy(), "", None);
        }
        ID_SOUND => {
            let v = !settings::get().sound;
            settings::update(|s| s.sound = v);
            set_check(ID_SOUND, v);
            if v {
                output::play_shutter();
            }
        }
        ID_WINPRTSC => {
            let v = !settings::get().disable_win_prtsc;
            settings::update(|s| s.disable_win_prtsc = v);
            if v {
                settings::apply_disable_win_prtsc();
            } else {
                settings::restore_win_prtsc();
            }
            set_check(ID_WINPRTSC, v);
        }
        ID_AUTOSTART => {
            let v = !settings::get().autostart;
            std::thread::spawn(move || {
                if !v && settings::get().run_elevated && set_elevated_task(false) {
                    settings::update(|s| s.run_elevated = false);
                    set_check(ID_ELEVATED, false);
                }
                settings::update(|s| s.autostart = v);
                apply_run_key();
                set_check(ID_AUTOSTART, v);
            });
        }
        ID_ELEVATED => {
            let v = !settings::get().run_elevated;
            std::thread::spawn(move || {
                if set_elevated_task(v) {
                    settings::update(|s| {
                        s.run_elevated = v;
                        if v {
                            s.autostart = true;
                        }
                    });
                    apply_run_key();
                    set_check(ID_ELEVATED, v);
                    set_check(ID_AUTOSTART, settings::get().autostart);
                    toast::show(
                        if v { "Yönetici başlatma açık" } else { "Yönetici başlatma kapalı" },
                        if v { "Bir sonraki oturum açışında AlpSnip yönetici olarak başlar." } else { "Normal başlangıca dönüldü." },
                        None,
                    );
                } else {
                    set_check(ID_ELEVATED, !v);
                    toast::show("İşlem tamamlanamadı", "Yönetici izni verilmedi veya görev kurulamadı.", None);
                }
            });
        }
        ID_UPDATE => {
            std::thread::spawn(manual_update_check);
        }
        ID_QUIT => quit(),
        _ => {}
    }
}

fn run_tray() {
    log::install_crash_guard(APP_ID, APP);
    log::set_restart_on_crash(""); // tepsi modu: çökerse PrtSc çalışmaya devam etsin diye kendini yeniden başlatır
    let Some(_guard) = single_instance::acquire(APP) else {
        let _ = single_instance::send_to_running(APP, "hello");
        return;
    };
    log::info("main", &format!("AlpSnip {VERSION} başlıyor (yönetici: {})", elevation::is_elevated()));
    MAIN_TID.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);

    let s = settings::get();
    if s.disable_win_prtsc {
        settings::apply_disable_win_prtsc();
    }
    apply_run_key();

    single_instance::listen(APP, |m| match m.trim() {
        "region" => worker::send(worker::Cmd::Region),
        "quit" => quit(),
        _ => toast::show("AlpSnip zaten çalışıyor", "PrtSc ile ekran görüntüsü alabilirsiniz.", None),
    });

    worker::start();
    if let Some(h) = tray::spawn(&format!("AlpSnip {VERSION}"), build_items(), |ev| match ev {
        TrayEvent::DoubleClick => worker::send(worker::Cmd::Region),
        TrayEvent::Menu(id) => on_menu(id),
        TrayEvent::LeftClick => {}
    }) {
        let _ = TRAY.set(h);
    }

    std::thread::spawn(|| {
        loop {
            update::spawn_auto_update(APP_ID, VERSION, true);
            std::thread::sleep(std::time::Duration::from_secs(6 * 3600));
        }
    });

    hook::run_loop();
    log::info("main", "Çıkılıyor");
}

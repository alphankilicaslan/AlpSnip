//! Ayarlar (%LOCALAPPDATA%\AlpSnip\settings.json) ve Windows PrtSc kayıt defteri ayarı.
use serde_json::{json, Value};
use std::sync::Mutex;
use windows::Win32::System::Registry::*;
use windows::core::w;

#[derive(Clone, Debug)]
pub struct Settings {
    pub sound: bool,
    pub flash: bool,
    pub disable_win_prtsc: bool,
    pub autostart: bool,
    pub run_elevated: bool,
    /// Windows'un özgün PrintScreenKeyForSnippingEnabled değeri (None = değer yoktu)
    pub orig_prtsc: Option<u32>,
    pub orig_saved: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { sound: false, flash: true, disable_win_prtsc: true, autostart: true, run_elevated: false, orig_prtsc: None, orig_saved: false }
    }
}

pub static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    alp_common::paths::app_data_dir("AlpSnip").join("settings.json")
}

pub fn get() -> Settings {
    let mut g = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some(load());
    }
    g.clone().unwrap_or_default()
}

pub fn update(f: impl FnOnce(&mut Settings)) {
    let mut g = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = g.clone().unwrap_or_else(load);
    f(&mut s);
    save(&s);
    *g = Some(s);
}

fn load() -> Settings {
    let mut s = Settings::default();
    if let Ok(t) = std::fs::read_to_string(file()) {
        if let Ok(v) = serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')) {
            let b = |k: &str, d: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(d);
            s.sound = b("sound", s.sound);
            s.flash = b("flash", s.flash);
            s.disable_win_prtsc = b("disable_win_prtsc", s.disable_win_prtsc);
            s.autostart = b("autostart", s.autostart);
            s.run_elevated = b("run_elevated", s.run_elevated);
            s.orig_saved = b("orig_saved", false);
            s.orig_prtsc = v.get("orig_prtsc").and_then(|x| x.as_u64()).map(|x| x as u32);
        }
    }
    s
}

fn save(s: &Settings) {
    let v = json!({
        "sound": s.sound, "flash": s.flash, "disable_win_prtsc": s.disable_win_prtsc,
        "autostart": s.autostart, "run_elevated": s.run_elevated,
        "orig_saved": s.orig_saved, "orig_prtsc": s.orig_prtsc,
    });
    if let Ok(t) = serde_json::to_string_pretty(&v) {
        let _ = std::fs::write(file(), t);
    }
}

// ---- Windows PrtSc -> Snipping Tool eşlemesi ----
fn open_kbd(write: bool) -> Option<HKEY> {
    unsafe {
        let mut k = HKEY::default();
        let access = if write { KEY_READ | KEY_WRITE } else { KEY_READ };
        RegCreateKeyExW(HKEY_CURRENT_USER, w!("Control Panel\\Keyboard"), None, None, REG_OPTION_NON_VOLATILE, access, None, &mut k, None).ok().ok()?;
        Some(k)
    }
}

pub fn read_prtsc() -> Option<u32> {
    unsafe {
        let k = open_kbd(false)?;
        let mut v: u32 = 0;
        let mut n = 4u32;
        let r = RegQueryValueExW(k, w!("PrintScreenKeyForSnippingEnabled"), None, None, Some(&mut v as *mut u32 as *mut u8), Some(&mut n));
        let _ = RegCloseKey(k);
        if r.is_ok() { Some(v) } else { None }
    }
}

fn write_prtsc(v: Option<u32>) {
    unsafe {
        let Some(k) = open_kbd(true) else { return };
        match v {
            Some(x) => {
                let b = x.to_le_bytes();
                let _ = RegSetValueExW(k, w!("PrintScreenKeyForSnippingEnabled"), None, REG_DWORD, Some(&b));
            }
            None => {
                let _ = RegDeleteValueW(k, w!("PrintScreenKeyForSnippingEnabled"));
            }
        }
        let _ = RegCloseKey(k);
    }
}

/// Windows'un PrtSc eşlemesini kapatır (özgün değeri ilk seferde saklar).
pub fn apply_disable_win_prtsc() {
    if test_mode() {
        return;
    }
    let s = get();
    if !s.orig_saved {
        let cur = read_prtsc();
        update(|s| {
            s.orig_prtsc = cur;
            s.orig_saved = true;
        });
    }
    if read_prtsc() != Some(0) {
        write_prtsc(Some(0));
    }
}

pub fn restore_win_prtsc() {
    if test_mode() {
        return;
    }
    let s = get();
    if s.orig_saved {
        write_prtsc(s.orig_prtsc);
        update(|s| s.orig_saved = false);
    } else if read_prtsc() == Some(0) {
        write_prtsc(Some(1));
    }
}

/// Test modu: sistem ayarlarına (kayıt defteri, Run anahtarı) dokunulmaz.
pub fn test_mode() -> bool {
    std::env::var_os("ALPSNIP_TEST").is_some()
}

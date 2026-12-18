//! Düşük seviyeli klavye kancası: PrtSc'yi yakalar ve yutar. Geri çağrım minimum iş yapar.
use crate::worker::{self, Cmd};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static DOWN: AtomicBool = AtomicBool::new(false);
static LAST_DOWN: AtomicU64 = AtomicU64::new(0);
static HOOK: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        if kb.vkCode == VK_SNAPSHOT.0 as u32 {
            let key = |vk: VIRTUAL_KEY| unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000 != 0;
            // Win+PrtSc Windows'a bırakılır
            if key(VK_LWIN) || key(VK_RWIN) {
                return unsafe { CallNextHookEx(None, code, wp, lp) };
            }
            let w = wp.0 as u32;
            if w == WM_KEYDOWN || w == WM_SYSKEYDOWN {
                // Otomatik tekrarı yut; keyup kaçırılmışsa 3 sn sonra yeni basış say.
                let now = unsafe { GetTickCount64() };
                let stale = now.wrapping_sub(LAST_DOWN.load(Ordering::Relaxed)) > 3000;
                if !DOWN.swap(true, Ordering::Relaxed) || stale {
                    LAST_DOWN.store(now, Ordering::Relaxed);
                    let alt = kb.flags.0 & 0x20 != 0 || key(VK_MENU);
                    let cmd = if key(VK_SHIFT) {
                        Cmd::Region
                    } else if key(VK_CONTROL) {
                        Cmd::Monitor
                    } else if alt {
                        Cmd::Window
                    } else {
                        Cmd::Auto
                    };
                    worker::send(cmd);
                }
            } else {
                DOWN.store(false, Ordering::Relaxed);
            }
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn install() {
    unsafe {
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        match SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), Some(hi), 0) {
            Ok(h) => {
                let old = HOOK.swap(h.0 as isize, Ordering::SeqCst);
                if old != 0 {
                    let _ = UnhookWindowsHookEx(HHOOK(old as *mut _));
                }
            }
            Err(e) => alp_common::log::error("hook", "Klavye kancası kurulamadı", Some(&e)),
        }
    }
}

/// Ana iş parçacığını kanca mesaj döngüsü olarak çalıştırır; WM_QUIT ile döner.
pub fn run_loop() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        install();
        // 30 sn'de bir kancayı yenile (Windows yavaş kancaları sessizce kaldırabilir)
        SetTimer(None, 0x5A5A, 30_000, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_TIMER && msg.wParam.0 == 0x5A5A {
                install();
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let h = HOOK.swap(0, Ordering::SeqCst);
        if h != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut _));
        }
    }
}

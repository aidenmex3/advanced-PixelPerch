//! The Windows key on its own opens our Start pane. Shortcuts with it (Win+E,
//! Win+D, ...) work as before.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_LWIN, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, PostMessageW, WM_APP, WM_KEYDOWN, WM_SYSKEYDOWN};

use crate::window::keyhook::KeyHook;

pub const WM_APP_WINKEY: u32 = WM_APP + 91;

static APP: AtomicIsize = AtomicIsize::new(0);
/// The Windows key is down and nothing else was pressed with it.
static ALONE: AtomicBool = AtomicBool::new(false);

pub fn start(app: HWND) -> Result<KeyHook, String> {
    APP.store(app.0 as isize, Ordering::Relaxed);
    KeyHook::start("win-key", hook)
}

/// A key that does nothing: pressed before the Windows key is let go, it
/// keeps Windows from opening its own Start.
fn mask() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            if k.flags.0 & LLKHF_INJECTED.0 == 0 {
                let win = k.vkCode == u32::from(VK_LWIN.0) || k.vkCode == u32::from(VK_RWIN.0);
                let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                if down {
                    ALONE.store(win, Ordering::Relaxed);
                } else if win && ALONE.swap(false, Ordering::Relaxed) {
                    mask();
                    let app = HWND(APP.load(Ordering::Relaxed) as *mut _);
                    let _ = PostMessageW(Some(app), WM_APP_WINKEY, WPARAM(0), LPARAM(0));
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

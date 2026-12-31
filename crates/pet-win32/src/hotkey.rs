use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};

/// Hotkey identifier for `Ctrl + Shift + H` (instant hide/show).
pub const HOTKEY_TOGGLE_HIDE_ID: i32 = 1;
/// Hotkey identifier for opt-in `Alt + Space` (stateless 1-step AI action).
pub const HOTKEY_AI_ACTION_ID: i32 = 2;

pub fn register_toggle_hide_hotkey(hwnd: HWND) -> Result<()> {
    unsafe {
        RegisterHotKey(
            hwnd,
            HOTKEY_TOGGLE_HIDE_ID,
            MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
            u32::from(b'H'),
        )
    }
}

pub fn unregister_toggle_hide_hotkey(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_TOGGLE_HIDE_ID);
    }
}

pub fn register_ai_hotkey(hwnd: HWND) -> Result<()> {
    unsafe {
        RegisterHotKey(hwnd, HOTKEY_AI_ACTION_ID, MOD_ALT | MOD_NOREPEAT, 0x20)
    }
}

pub fn unregister_ai_hotkey(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_AI_ACTION_ID);
    }
}

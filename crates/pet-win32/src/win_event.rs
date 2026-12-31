use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS};

/// Safe callback type for out-of-context WinEvent hooks.
pub type WinEventCallback =
    unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32);

/// RAII wrapper around `SetWinEventHook` that enforces
/// `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS` (zero DLL injection).
pub struct OutOfContextWinEventHook {
    hook: HWINEVENTHOOK,
}

impl OutOfContextWinEventHook {
    /// Installs an out-of-context event hook for `[event_min, event_max]`.
    /// Callers cannot pass `WINEVENT_INCONTEXT`.
    pub fn install(event_min: u32, event_max: u32, callback: WinEventCallback) -> Option<Self> {
        let hook = unsafe {
            SetWinEventHook(
                event_min,
                event_max,
                None,
                Some(callback),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            None
        } else {
            Some(Self { hook })
        }
    }
}

impl Drop for OutOfContextWinEventHook {
    fn drop(&mut self) {
        if !self.hook.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.hook);
            }
            self.hook = HWINEVENTHOOK::default();
        }
    }
}

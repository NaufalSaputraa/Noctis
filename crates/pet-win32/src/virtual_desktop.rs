use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

/// Wrapper around the **official** public `IVirtualDesktopManager` COM interface.
/// Uses a follow-on-switch policy (`IsWindowOnCurrentVirtualDesktop` + `MoveWindowToDesktop`)
/// instead of undocumented `IVirtualDesktopPinnedWindow` internals.
pub struct VirtualDesktopPolicy {
    manager: Option<IVirtualDesktopManager>,
}

impl Default for VirtualDesktopPolicy {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualDesktopPolicy {
    pub fn new() -> Self {
        let manager = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() };
        Self { manager }
    }

    /// Moves `pet_hwnd` onto the virtual desktop hosting `fg_hwnd` when the user switches desktops.
    pub fn follow_foreground(&self, pet_hwnd: HWND, fg_hwnd: HWND) {
        let Some(ref mgr) = self.manager else {
            return;
        };
        if pet_hwnd.is_invalid() || fg_hwnd.is_invalid() || pet_hwnd == fg_hwnd {
            return;
        }
        unsafe {
            let on_current = mgr.IsWindowOnCurrentVirtualDesktop(pet_hwnd).unwrap_or_default();
            if on_current.as_bool() {
                return;
            }
            if let Ok(desktop_id) = mgr.GetWindowDesktopId(fg_hwnd) {
                let _ = mgr.MoveWindowToDesktop(pet_hwnd, &desktop_id);
            }
        }
    }
}

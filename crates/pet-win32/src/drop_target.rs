use std::path::PathBuf;
use std::sync::mpsc::Sender;

use windows::core::{implement, Result};
use windows::Win32::Foundation::{HWND, LPARAM, POINTL, WPARAM};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const CF_UNICODETEXT: u16 = 13;
const CF_HDROP: u16 = 15;

/// Events emitted from COM `IDropTarget` to the daemon UI loop.
///
/// **UIPI Note:** Windows User Interface Privilege Isolation (UIPI) blocks drag-and-drop
/// from elevated (Admin) processes into a non-elevated `pet-daemon` window.
#[derive(Debug, Clone)]
pub enum DropEvent {
    DragEnter { hwnd: isize },
    DragOver { hwnd: isize },
    DragLeave { hwnd: isize },
    Drop {
        hwnd: isize,
        files: Vec<PathBuf>,
        text: Option<String>,
        screen_x: i32,
        screen_y: i32,
    },
}

/// Thread-scoped OLE initialization guard (must live on the UI message-loop thread).
pub struct OleRuntimeGuard {
    initialized: bool,
}

impl OleRuntimeGuard {
    pub fn init() -> Self {
        let initialized = unsafe { OleInitialize(None).is_ok() };
        Self { initialized }
    }
}

impl Drop for OleRuntimeGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { OleUninitialize() };
        }
    }
}

/// Per-HWND COM `IDropTarget` registration guard.
pub struct DropTargetRegistration {
    hwnd: HWND,
    active: bool,
}

impl DropTargetRegistration {
    pub fn register(hwnd: HWND, wake_hwnd: HWND, wake_msg: u32, tx: Sender<DropEvent>) -> Result<Self> {
        let target: IDropTarget = PetDropTarget {
            hwnd: hwnd.0 as isize,
            wake_hwnd: wake_hwnd.0 as isize,
            wake_msg,
            tx,
        }
        .into();
        unsafe { RegisterDragDrop(hwnd, &target)? };
        Ok(Self { hwnd, active: true })
    }
}

impl Drop for DropTargetRegistration {
    fn drop(&mut self) {
        if self.active && !self.hwnd.is_invalid() {
            unsafe {
                let _ = RevokeDragDrop(self.hwnd);
            }
            self.active = false;
        }
    }
}

#[implement(IDropTarget)]
struct PetDropTarget {
    hwnd: isize,
    wake_hwnd: isize,
    wake_msg: u32,
    tx: Sender<DropEvent>,
}

impl PetDropTarget {
    fn send(&self, ev: DropEvent) {
        let _ = self.tx.send(ev);
        unsafe {
            let _ = PostMessageW(
                HWND(self.wake_hwnd as *mut _),
                self.wake_msg,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

fn has_supported_format(data_obj: &IDataObject) -> bool {
    let hdrop_fmt = FORMATETC {
        cfFormat: CF_HDROP,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let text_fmt = FORMATETC {
        cfFormat: CF_UNICODETEXT,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe { data_obj.QueryGetData(&hdrop_fmt).is_ok() || data_obj.QueryGetData(&text_fmt).is_ok() }
}

fn extract_files(data_obj: &IDataObject) -> Vec<PathBuf> {
    let fmt = FORMATETC {
        cfFormat: CF_HDROP,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let mut files = Vec::new();
    unsafe {
        if let Ok(mut medium) = data_obj.GetData(&fmt) {
            // Never reinterpret the STGMEDIUM union without checking tymed.
            if medium.tymed != TYMED_HGLOBAL.0 as u32 {
                ReleaseStgMedium(&mut medium);
                return files;
            }
            let hdrop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; (len as usize) + 1];
                    let written = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if written > 0 {
                        let s = String::from_utf16_lossy(&buf[..written as usize]);
                        files.push(PathBuf::from(s));
                    }
                }
            }
            ReleaseStgMedium(&mut medium);
        }
    }
    files
}

fn extract_text(data_obj: &IDataObject) -> Option<String> {
    let fmt = FORMATETC {
        cfFormat: CF_UNICODETEXT,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let mut medium = data_obj.GetData(&fmt).ok()?;
        if medium.tymed != TYMED_HGLOBAL.0 as u32 {
            ReleaseStgMedium(&mut medium);
            return None;
        }
        let ptr = GlobalLock(medium.u.hGlobal) as *const u16;
        let result = if ptr.is_null() {
            None
        } else {
            // Bound by the real allocation size, not an assumed cap.
            let max_units = (GlobalSize(medium.u.hGlobal) / 2).min(16_384);
            let mut len = 0usize;
            while len < max_units && *ptr.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(medium.u.hGlobal);
            if text.trim().is_empty() {
                None
            } else {
                Some(text)
            }
        };
        ReleaseStgMedium(&mut medium);
        result
    }
}

impl IDropTarget_Impl for PetDropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let ok = pdataobj.is_some_and(has_supported_format);
        if !pdweffect.is_null() {
            unsafe { *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        }
        if ok {
            self.send(DropEvent::DragEnter { hwnd: self.hwnd });
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        if !pdweffect.is_null() {
            unsafe { *pdweffect = DROPEFFECT_COPY };
        }
        self.send(DropEvent::DragOver { hwnd: self.hwnd });
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.send(DropEvent::DragLeave { hwnd: self.hwnd });
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Option<&IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let Some(data_obj) = pdataobj else {
            if !pdweffect.is_null() {
                unsafe { *pdweffect = DROPEFFECT_NONE };
            }
            return Ok(());
        };
        let files = extract_files(data_obj);
        let text = if files.is_empty() {
            extract_text(data_obj)
        } else {
            None
        };
        let accepted = !files.is_empty() || text.is_some();
        if !pdweffect.is_null() {
            unsafe {
                *pdweffect = if accepted {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
        }
        if accepted {
            self.send(DropEvent::Drop {
                hwnd: self.hwnd,
                files,
                text,
                screen_x: pt.x,
                screen_y: pt.y,
            });
        } else {
            self.send(DropEvent::DragLeave { hwnd: self.hwnd });
        }
        Ok(())
    }
}

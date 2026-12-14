use std::ptr::null_mut;

use w10wheel::ScrollAxis;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CopyIcon, DestroyCursor, IDC_SIZENS, IDC_SIZEWE, LoadCursorW, OCR_HAND, OCR_IBEAM, OCR_NORMAL,
    SPI_SETCURSORS, SYSTEM_CURSOR_ID, SetSystemCursor, SystemParametersInfoW,
};

use crate::win::{Handle, kill_timer, set_timer};

pub(super) const RESTORE_TIMER: usize = 2;
const RESTORE_INTERVAL_MS: u32 = 150;

const CURSOR_ROLES: [SYSTEM_CURSOR_ID; 3] = [OCR_NORMAL, OCR_IBEAM, OCR_HAND];

#[derive(Default)]
pub(super) struct ScrollCursor {
    requested: Option<ScrollAxis>,
    installed: Option<ScrollAxis>,
    changed: bool,
}

impl ScrollCursor {
    pub(super) fn set_axis(&mut self, hwnd: Handle, axis: Option<ScrollAxis>) {
        self.requested = axis;
        if let Some(axis) = axis {
            kill_timer(hwnd, RESTORE_TIMER);
            self.show(axis);
        } else {
            self.retry_restore(hwnd);
        }
    }

    pub(super) fn retry_restore(&mut self, hwnd: Handle) {
        // A timer message queued before KillTimer can still arrive during the next drag.
        if self.requested.is_some() || self.restore() {
            kill_timer(hwnd, RESTORE_TIMER);
        } else {
            set_timer(hwnd, RESTORE_TIMER, RESTORE_INTERVAL_MS);
        }
    }

    fn show(&mut self, axis: ScrollAxis) {
        if self.installed == Some(axis) {
            return;
        }
        let id = match axis {
            ScrollAxis::Vertical => IDC_SIZENS,
            ScrollAxis::Horizontal => IDC_SIZEWE,
        };
        // Shared: not destroyed
        let arrow = unsafe { LoadCursorW(null_mut(), id) };
        if arrow.is_null() {
            return;
        }
        let mut complete = true;
        for role in CURSOR_ROLES {
            let copy = unsafe { CopyIcon(arrow) };
            // SetSystemCursor takes the copy; destroyed here only if it fails
            if !copy.is_null() && unsafe { SetSystemCursor(copy, role) } != 0 {
                self.changed = true;
            } else {
                if !copy.is_null() {
                    unsafe { DestroyCursor(copy) };
                }
                complete = false;
            }
        }
        self.installed = complete.then_some(axis);
    }

    pub(super) fn restore(&mut self) -> bool {
        self.installed = None;
        if !self.changed {
            return true;
        }
        let restored = unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, null_mut(), 0) != 0 };
        if restored {
            self.changed = false;
        }
        restored
    }
}

impl Drop for ScrollCursor {
    fn drop(&mut self) {
        self.restore();
    }
}

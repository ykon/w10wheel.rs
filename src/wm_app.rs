//! The private messages of W10Wheel (WM_APP + n), to all its windows and threads, in one place so
//! that none is used twice.

const WM_APP: u32 = 0x8000;

/// To the hook thread (a thread message): commands were queued (EngineControl)
pub const COMMAND_WAKE_MESSAGE: u32 = WM_APP;
/// To the GUI: a notification of the tray icon (NOTIFYICONDATA's uCallbackMessage)
pub const TRAY_CALLBACK_MESSAGE: u32 = WM_APP + 1;
// WM_APP + 2: not used
/// To the GUI: scroll cursor state starts, changes axis, or stops
pub const SCROLL_ACTIVITY_MESSAGE: u32 = WM_APP + 3;
/// To the GUI: a command (--sendExit...) to be run, taken by the window of the commands (see ipc),
/// or the exit at the end of the session (from the hook thread). wparam is its value (ipc), lparam
/// 0.
pub const IPC_COMMAND_MESSAGE: u32 = WM_APP + 4;
/// To the tray window: the restart as administrator started, or failed
pub const ADMIN_RESTART_MESSAGE: u32 = WM_APP + 5;
/// To the tray window: the tray icon and its tooltip to be updated
pub const TRAY_SYNC_MESSAGE: u32 = WM_APP + 7;
/// To the GUI: the keyboard hook could not be installed (HookFailure)
pub const KEYBOARD_HOOK_FAILED_MESSAGE: u32 = WM_APP + 8;
/// To the tray window: what both dialogs show changed (the remap settings were applied: the
/// settings dialog shows whether the trigger pauses them; a restart as administrator started:
/// both gray their button)
pub const DIALOG_STATE_MESSAGE: u32 = WM_APP + 9;
/// To the settings window: excluded programs were looked up (their texts queued for it)
pub const EXCLUSION_DESCRIBED_MESSAGE: u32 = WM_APP + 10;
/// To the dialog of the open windows to exclude from: the windows were listed (queued for it)
pub const WINDOWS_LISTED_MESSAGE: u32 = WM_APP + 11;
/// To the dialog of the open windows: the focus moved, its default button to be set (after the
/// keys of the dialog have set theirs)
pub const DEFAULT_BUTTON_MESSAGE: u32 = WM_APP + 12;
/// To the GUI: the mouse hook could not be installed at the end of a pause, which goes on.
/// wparam is the Win32 error code.
pub const MOUSE_HOOK_FAILED_MESSAGE: u32 = WM_APP + 13;

/// To the GUI: the devices connected changed, or the last one used (take_connected_devices), while
/// they are shown
pub const DEVICES_CHANGED_MESSAGE: u32 = WM_APP + 14;
/// To the GUI, from itself: the menu of the tray icon, made, to be opened
pub const TRAY_MENU_MESSAGE: u32 = WM_APP + 15;

/// The parameters of KEYBOARD_HOOK_FAILED_MESSAGE
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HookFailure {
    /// The Win32 error code
    pub error: i32,
    /// Installed for a load of a profile (at startup, Reload, switching...): the setting is
    /// then turned off without being written to the file, as .NET does. Otherwise (the setting
    /// changed in the dialog) the change is stored as off.
    pub on_load: bool,
    /// The number of the last load the hook thread had done (EngineControl::load_config, 0 at
    /// startup): the failure is not of the settings loaded after it (e.g. of another profile
    /// switched to before the GUI got the message)
    pub load: u32,
}

impl HookFailure {
    pub fn to_params(self) -> (usize, isize) {
        (self.error as u32 as usize, (self.load as isize) << 1 | isize::from(self.on_load))
    }

    pub fn from_params(wparam: usize, lparam: isize) -> Self {
        Self {
            error: wparam as u32 as i32,
            on_load: lparam & 1 != 0,
            load: (lparam >> 1) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_failure_is_read_back_from_its_message() {
        for error in [0, 5, -1] {
            for on_load in [false, true] {
                for load in [0, 1, u32::MAX] {
                    let failure = HookFailure { error, on_load, load };
                    let (wparam, lparam) = failure.to_params();
                    assert_eq!(HookFailure::from_params(wparam, lparam), failure);
                }
            }
        }
    }

    #[test]
    fn every_message_is_its_own() {
        let messages = [
            COMMAND_WAKE_MESSAGE,
            TRAY_CALLBACK_MESSAGE,
            SCROLL_ACTIVITY_MESSAGE,
            IPC_COMMAND_MESSAGE,
            ADMIN_RESTART_MESSAGE,
            TRAY_SYNC_MESSAGE,
            KEYBOARD_HOOK_FAILED_MESSAGE,
            DIALOG_STATE_MESSAGE,
            EXCLUSION_DESCRIBED_MESSAGE,
            WINDOWS_LISTED_MESSAGE,
            DEFAULT_BUTTON_MESSAGE,
            MOUSE_HOOK_FAILED_MESSAGE,
            DEVICES_CHANGED_MESSAGE,
            TRAY_MENU_MESSAGE,
        ];
        for (i, a) in messages.iter().enumerate() {
            assert!((WM_APP..0xC000).contains(a));
            assert!(messages[i + 1..].iter().all(|b| b != a));
        }
    }
}

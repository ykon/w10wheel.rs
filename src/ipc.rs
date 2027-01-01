//! The commands (--sendExit, --sendPause, --sendReloadProp, --sendInitState, --sendLoadProp) are sent
//! by another instance of W10Wheel, started with the command, to the one running, as window messages
//! (no hook is needed to receive them: the mouse hook is removed while paused). The protocol is shared
//! by W10Wheel.NET, W10Wheel (Java) and W10Wheel.rs, so that the command of any of them reaches any of
//! them running: keep it the same in all three.
//!
//! Protocol (version 1):
//! - The window: a message-only window (its parent HWND_MESSAGE) of the class "W10Wheel.Command",
//!   the same in all three. Made by the running instance once it is ready (its hooks and tray icon
//!   made, before its message loop), not if it is exiting already, and destroyed at its exit.
//!   From the exit asked (Exit, a command, the end of the session...) until it is destroyed, the
//!   commands are refused (they would not run), but EXIT (taken: it is exiting).
//! - The sender finds every such window with FindWindowEx(HWND_MESSAGE, after, "W10Wheel.Command",
//!   NULL), after = the window found before (NULL first): FindWindow does not find message-only
//!   windows. Only those of its own session (desktop). It finds them all first, then sends the
//!   command to each (e.g. two implementations running at once): a window destroyed by the command
//!   (EXIT) would end the search from it.
//! - The message: RegisterWindowMessage("W10Wheel.Command"), the same number in all the processes
//!   of the session. Not a WM_APP number (those are each program's own, see wm_app), and a window
//!   of another program with the same class name does not take it for a command (it returns 0).
//! - wParam: the command, as the values of the commands of before (sent as a wheel event to the
//!   mouse hook, W10Wheel 2.12 and before):
//!   ```text
//!   EXIT        0x0FC8C5BC
//!   PAUSE       0x0FC8C5BD (off), 0x1FC8C5BD (on: 0x10000000 set; any of the top 4 bits read)
//!   ```
//!   The others are read as they are: no bit of the top 4 set.
//!   ```text
//!   RELOAD_PROP 0x0FC8C5BE
//!   INIT_STATE  0x0FC8C5BF
//!   PAUSE_TOGGLE 0x0FC8C5C1 (off if W10Wheel is paused when it runs the command, else on)
//!   ```
//!   A version without PAUSE_TOGGLE refuses it. Not a bit of PAUSE: that version would read it as on.
//!   lParam: 0 (reserved: a message with another lParam, or another wParam, is refused).
//! - LOAD_PROP (switch to the profile of a name) is sent as WM_COPYDATA instead, to the same
//!   windows: its text does not fit in the message above (refused with this number).
//!   ```text
//!   dwData: 0x0FC8C5C0, all its 64 bits compared
//!   lpData: the name in UTF-16LE, without a NUL at its end
//!   cbData: the bytes of the name, 2 to 510, even
//!   ```
//!   wParam: 0 (not read). A version without it does not handle WM_COPYDATA: it returns 0.
//!   The receiver looks the name up in the profiles it has read only (no path is made of it, see
//!   app::find_profile_for_command): refused if there is none of that name, or if W10Wheel cannot
//!   switch now (app::is_switch_blocked). Checked again when it is run: nothing is done then.
//! - RELOAD_PROP is refused, and checked again, as LOAD_PROP: if W10Wheel cannot read its settings
//!   again now.
//! - Sent with SendMessageTimeout (SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 5000 ms). The receiver
//!   returns 1 if it has taken the command, else 0. It does not run it while answering: it runs it
//!   later on its own thread, the commands in the order they are received. The sender exits with 0
//!   if a window has taken it, else 1 (also if none is running: nothing is shown).
//! - EXIT: the sender waits for the processes that have taken it to end (5000 ms at most each,
//!   opened with SYNCHRONIZE before it is sent), so that W10Wheel can be started again right after
//!   (its lock released). 1000 ms if one could not be opened. The exit code stays 0 (taken) if one
//!   has not ended in time: it may still hold its lock then.
//! - The receiver allows the message from the processes of a lower integrity
//!   (ChangeWindowMessageFilterEx, MSGFLT_ALLOW), WM_COPYDATA too: a command started as a user
//!   reaches W10Wheel running as administrator (UIPI would drop it).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::thread;
use std::time::Duration;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::cli::IpcCommand;
use crate::win32;
use crate::wm_app::IPC_COMMAND_MESSAGE;

const W10_MESSAGE_BASE: u32 = 264_816_059 & 0x0FFF_FFFF;
pub const W10_MESSAGE_EXIT: u32 = W10_MESSAGE_BASE + 1;
pub const W10_MESSAGE_PAUSE: u32 = W10_MESSAGE_BASE + 2;
pub const W10_MESSAGE_RELOAD_PROP: u32 = W10_MESSAGE_BASE + 3;
pub const W10_MESSAGE_INIT_STATE: u32 = W10_MESSAGE_BASE + 4;
pub const W10_MESSAGE_LOAD_PROP: u32 = W10_MESSAGE_BASE + 5;
pub const W10_MESSAGE_PAUSE_TOGGLE: u32 = W10_MESSAGE_BASE + 6;

const FLAG_MASK: u32 = 0x0FFF_FFFF;
const BOOL_SET_BIT: u32 = 0x1000_0000;
const BOOL_GET_MASK: u32 = 0xF000_0000;

const CLASS_NAME: &str = "W10Wheel.Command";
const MESSAGE_NAME: &str = "W10Wheel.Command";
const SEND_TIMEOUT_MS: u32 = 5000;
const EXIT_WAIT_MS: u32 = 5000;
const MAX_NAME_BYTES: u32 = 510;
const EXIT_WAIT_UNOPENED: Duration = Duration::from_millis(1000);

/// The number of the message (RegisterWindowMessage), registered once, with its error (the Win32
/// error code) read at once: the last error of a later call would be another's
static MESSAGE_ID: OnceLock<Result<u32, i32>> = OnceLock::new();

fn message_id() -> Result<u32, i32> {
    *MESSAGE_ID.get_or_init(|| win32::register_window_message(MESSAGE_NAME))
}

pub fn encode_command(command: &IpcCommand) -> u32 {
    match *command {
        IpcCommand::SendExit => W10_MESSAGE_EXIT,
        IpcCommand::SendPause(true) => W10_MESSAGE_PAUSE | BOOL_SET_BIT,
        IpcCommand::SendPause(false) => W10_MESSAGE_PAUSE,
        IpcCommand::SendPauseToggle => W10_MESSAGE_PAUSE_TOGGLE,
        IpcCommand::SendReloadProp => W10_MESSAGE_RELOAD_PROP,
        IpcCommand::SendInitState => W10_MESSAGE_INIT_STATE,
    }
}

/// The command of a message (wParam, lParam: see the protocol), None if it is not one
pub fn decode_command(wparam: usize, lparam: isize) -> Option<IpcCommand> {
    if lparam != 0 {
        return None;
    }
    let raw = u32::try_from(wparam).ok()?;
    if raw == W10_MESSAGE_EXIT {
        Some(IpcCommand::SendExit)
    } else if raw & FLAG_MASK == W10_MESSAGE_PAUSE {
        Some(IpcCommand::SendPause((raw & BOOL_GET_MASK) != 0))
    } else if raw == W10_MESSAGE_PAUSE_TOGGLE {
        Some(IpcCommand::SendPauseToggle)
    } else if raw == W10_MESSAGE_RELOAD_PROP {
        Some(IpcCommand::SendReloadProp)
    } else if raw == W10_MESSAGE_INIT_STATE {
        Some(IpcCommand::SendInitState)
    } else {
        None
    }
}

/// To each W10Wheel running (see the protocol): true if one has taken it. EXIT: then waits for the
/// processes that have taken it to end.
pub fn send_command(command: &IpcCommand) -> bool {
    let Ok(id) = message_id() else {
        return false;
    };
    send_to_all(id, encode_command(command) as usize, 0, *command == IpcCommand::SendExit)
}

/// LOAD_PROP: as send_command
pub fn send_load_prop(name: &str) -> bool {
    with_load_prop_data(name, |lparam| send_to_all(win32::WM_COPYDATA, 0, lparam, false))
}

/// `run` with the lparam of the WM_COPYDATA of LOAD_PROP, valid until it returns
fn with_load_prop_data<T>(name: &str, run: impl FnOnce(isize) -> T) -> T {
    let bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    win32::with_copy_data(W10_MESSAGE_LOAD_PROP as usize, &bytes, run)
}

/// The name in a WM_COPYDATA, None if it is not LOAD_PROP (or not a valid text: no name of a
/// profile)
///
/// # Safety
/// As win32::read_copy_data
unsafe fn decode_load_prop(lparam: isize) -> Option<String> {
    let bytes = unsafe {
        win32::read_copy_data(lparam, |number, size| {
            number == W10_MESSAGE_LOAD_PROP as usize && (2..=MAX_NAME_BYTES).contains(&size) && size % 2 == 0
        })
    }?;
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    String::from_utf16(&units).ok()
}

fn send_to_all(message: u32, wparam: usize, lparam: isize, wait_exit: bool) -> bool {
    // Sent to each, also after one has taken it. Whether it has taken it, and its process (opened
    // before: not another one given its ID after it has ended).
    let results: Vec<(bool, Option<win32::WindowProcess>)> = win32::find_message_windows(CLASS_NAME)
        .into_iter()
        .map(|window| {
            let process = if wait_exit {
                win32::WindowProcess::open(window)
            } else {
                None
            };
            let taken = win32::send_message_timeout(window, message, wparam, lparam, SEND_TIMEOUT_MS) == Some(1);
            (taken, process)
        })
        .collect();
    if wait_exit {
        let mut unopened = false;
        for (taken, process) in &results {
            match process {
                // Not ended in time: taken all the same (it may still hold its lock)
                Some(process) if *taken => {
                    let _ = process.wait(EXIT_WAIT_MS);
                }
                None if *taken => unopened = true,
                _ => {}
            }
        }
        if unopened {
            thread::sleep(EXIT_WAIT_UNOPENED);
        }
    }
    results.iter().any(|(taken, _)| *taken)
}

// The window the commands taken are posted to (IPC_COMMAND_MESSAGE), and whether the exit has
// been asked: one window of the commands in the process, on the GUI thread
static TARGET: AtomicUsize = AtomicUsize::new(0);
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// The profile of a name received (LOAD_PROP): its name as listed if it can be switched to now, else
/// None
type FindProfile = Box<dyn Fn(&str) -> Option<String>>;
/// Whether the settings can be read again now (RELOAD_PROP)
type CanReload = Box<dyn Fn() -> bool>;

thread_local! {
    // Of the window of the commands, on its thread
    static FIND_PROFILE: RefCell<Option<FindProfile>> = const { RefCell::new(None) };
    static CAN_RELOAD: RefCell<Option<CanReload>> = const { RefCell::new(None) };
    /// The names of the LOAD_PROP taken, in the order of their IPC_COMMAND_MESSAGE
    static LOAD_PROPS: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

/// The name of the LOAD_PROP posted (an IPC_COMMAND_MESSAGE with W10_MESSAGE_LOAD_PROP in wparam)
pub fn next_load_prop() -> Option<String> {
    LOAD_PROPS.with_borrow_mut(VecDeque::pop_front)
}

/// The exit has been asked (see the protocol): the commands are refused from now on, but EXIT
pub fn request_exit() {
    EXIT_REQUESTED.store(true, Ordering::Release);
}

pub fn is_exit_requested() -> bool {
    EXIT_REQUESTED.load(Ordering::Acquire)
}

/// The window of the commands (see the protocol), on the GUI thread, which takes its messages.
/// Destroyed when dropped.
pub struct CommandWindow {
    _window: win32::MessageWindow,
}

impl CommandWindow {
    /// The commands taken are posted to `target` (IPC_COMMAND_MESSAGE, the value of the command in
    /// wparam: see next_load_prop for LOAD_PROP), on the same thread: run later, in the order
    /// received. find_profile and can_reload (see FindProfile, CanReload) are called while the sender
    /// waits, maybe while the thread is in a call to Windows.
    pub fn create(
        target: usize,
        find_profile: impl Fn(&str) -> Option<String> + 'static,
        can_reload: impl Fn() -> bool + 'static,
    ) -> io::Result<Self> {
        let id = message_id().map_err(io::Error::from_raw_os_error)?;
        TARGET.store(target, Ordering::Release);
        FIND_PROFILE.set(Some(Box::new(find_profile)));
        CAN_RELOAD.set(Some(Box::new(can_reload)));
        let window = win32::MessageWindow::create(CLASS_NAME, command_window_proc)?;
        // Not fatal: only the commands from the processes of a lower integrity are dropped
        for message in [id, win32::WM_COPYDATA] {
            let _ = window.allow_message(message);
        }
        Ok(Self { _window: window })
    }
}

impl Drop for CommandWindow {
    fn drop(&mut self) {
        // Before the window is destroyed (dropped after this)
        TARGET.store(0, Ordering::Release);
    }
}

/// Whether the command of a message is taken: posted to run later (see CommandWindow::create)
fn receive(wparam: usize, lparam: isize) -> bool {
    let Some(command) = decode_command(wparam, lparam) else {
        return false;
    };
    // Exiting (see the protocol): it would not run. EXIT is taken, with nothing more to do.
    if is_exit_requested() {
        return command == IpcCommand::SendExit;
    }
    if command == IpcCommand::SendReloadProp && !CAN_RELOAD.with_borrow(|can| can.as_ref().is_some_and(|can| can())) {
        return false;
    }
    let target = TARGET.load(Ordering::Acquire);
    target != 0
        && win32::post_window_message(target, IPC_COMMAND_MESSAGE, encode_command(&command) as usize, 0)
}

/// As receive, for a WM_COPYDATA (LOAD_PROP). Whether the profile is the selected one is seen when it
/// is run: a switch taken before may not be done yet.
///
/// # Safety
/// As win32::read_copy_data
unsafe fn receive_copy_data(lparam: isize) -> bool {
    if is_exit_requested() {
        return false;
    }
    let name = unsafe { decode_load_prop(lparam) }
        .and_then(|name| FIND_PROFILE.with_borrow(|find| find.as_ref().and_then(|find| find(&name))));
    let (Some(name), target) = (name, TARGET.load(Ordering::Acquire)) else {
        return false;
    };
    if target == 0 || !win32::post_window_message(target, IPC_COMMAND_MESSAGE, W10_MESSAGE_LOAD_PROP as usize, 0) {
        return false;
    }
    // Posted, not run yet: on this thread
    LOAD_PROPS.with_borrow_mut(|names| names.push_back(name));
    true
}

unsafe extern "system" fn command_window_proc(
    hwnd: win32::Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message != 0 && message_id() == Ok(message) {
        return isize::from(receive(wparam, lparam));
    }
    if message == win32::WM_COPYDATA {
        return isize::from(unsafe { receive_copy_data(lparam) });
    }
    win32::def_window_proc(hwnd, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    //! Only the encoding and the decoding: no window is made, and none is sent to (the sender
    //! finds every W10Wheel running, the user's included)

    use super::*;

    fn decode(wparam: u64, lparam: isize) -> Option<IpcCommand> {
        decode_command(wparam as usize, lparam)
    }

    #[test]
    fn the_values_of_the_commands_are_those_of_the_protocol() {
        assert_eq!(W10_MESSAGE_EXIT, 0x0FC8_C5BC);
        assert_eq!(W10_MESSAGE_PAUSE, 0x0FC8_C5BD);
        assert_eq!(W10_MESSAGE_RELOAD_PROP, 0x0FC8_C5BE);
        assert_eq!(W10_MESSAGE_INIT_STATE, 0x0FC8_C5BF);
        assert_eq!(W10_MESSAGE_LOAD_PROP, 0x0FC8_C5C0);
        assert_eq!(W10_MESSAGE_PAUSE_TOGGLE, 0x0FC8_C5C1);

        assert_eq!(encode_command(&IpcCommand::SendExit), 0x0FC8_C5BC);
        assert_eq!(encode_command(&IpcCommand::SendPause(true)), 0x1FC8_C5BD);
        assert_eq!(encode_command(&IpcCommand::SendPause(false)), 0x0FC8_C5BD);
        assert_eq!(encode_command(&IpcCommand::SendReloadProp), 0x0FC8_C5BE);
        assert_eq!(encode_command(&IpcCommand::SendInitState), 0x0FC8_C5BF);
        assert_eq!(encode_command(&IpcCommand::SendPauseToggle), 0x0FC8_C5C1);
    }

    #[test]
    fn each_command_is_read_from_its_value() {
        assert_eq!(decode(0x0FC8_C5BC, 0), Some(IpcCommand::SendExit));
        assert_eq!(decode(0x0FC8_C5BD, 0), Some(IpcCommand::SendPause(false)));
        assert_eq!(decode(0x1FC8_C5BD, 0), Some(IpcCommand::SendPause(true)));
        assert_eq!(decode(0x0FC8_C5BE, 0), Some(IpcCommand::SendReloadProp));
        assert_eq!(decode(0x0FC8_C5BF, 0), Some(IpcCommand::SendInitState));
        assert_eq!(decode(0x0FC8_C5C1, 0), Some(IpcCommand::SendPauseToggle));
    }

    #[test]
    fn pause_is_on_with_any_of_the_top_4_bits() {
        for top in [0x2u64, 0x4, 0x8, 0xF] {
            assert_eq!(
                decode((top << 28) | 0x0FC8_C5BD, 0),
                Some(IpcCommand::SendPause(true))
            );
        }
    }

    #[test]
    fn the_other_commands_are_refused_with_a_top_bit_set() {
        for value in [0x0FC8_C5BCu64, 0x0FC8_C5BE, 0x0FC8_C5BF, 0x0FC8_C5C1] {
            for top in [0x1u64, 0x8, 0xF] {
                assert_eq!(decode((top << 28) | value, 0), None);
            }
        }
    }

    #[test]
    fn other_values_and_a_parameter_other_than_0_are_refused() {
        for value in [
            0u64, 0x0FC8_C5BB, 0x0FC8_C5C0, 0x0FC8_C5C2, 0xFFFF_FFFF, u64::MAX, 0x1_0FC8_C5BC, 0x1_0FC8_C5BD,
        ] {
            assert_eq!(decode(value, 0), None);
        }
        assert_eq!(decode(0x0FC8_C5BC, 1), None);
        assert_eq!(decode(0x0FC8_C5BD, -1), None);
        assert_eq!(decode(0x0FC8_C5C1, 1), None);
    }

    #[test]
    fn every_command_is_read_back_from_its_value() {
        for command in [
            IpcCommand::SendExit,
            IpcCommand::SendPause(true),
            IpcCommand::SendPause(false),
            IpcCommand::SendPauseToggle,
            IpcCommand::SendReloadProp,
            IpcCommand::SendInitState,
        ] {
            assert_eq!(decode(u64::from(encode_command(&command)), 0), Some(command));
        }
    }

    /// As Windows gives it to the window: the number, the size told, and what is at lpData
    fn decode_data(number: usize, size: u32, bytes: Option<&[u8]>) -> Option<String> {
        let mut data = windows_sys::Win32::System::DataExchange::COPYDATASTRUCT {
            dwData: number,
            cbData: size,
            ..Default::default()
        };
        if let Some(bytes) = bytes {
            data.lpData = bytes.as_ptr().cast_mut().cast();
        }
        unsafe { decode_load_prop((&raw const data) as isize) }
    }

    #[test]
    fn the_name_of_load_prop_is_read_from_the_data_of_wm_copydata() {
        let sent = |name: &str| with_load_prop_data(name, |lparam| unsafe { decode_load_prop(lparam) });
        let longest = "x".repeat(255);
        for name in ["Game", "a b", "ゲーム用", "x", "😀", &longest] {
            assert_eq!(sent(name).as_deref(), Some(name));
        }
        assert_eq!(sent(""), None);
        assert_eq!(sent(&"x".repeat(256)), None);

        // Its bytes: UTF-16LE, only those of cbData
        let mut game: Vec<u8> = "Gameboy".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(game[..4], [b'G', 0, b'a', 0]);
        game.resize(1024, 0);
        let load_prop = 0x0FC8_C5C0;
        assert_eq!(decode_data(load_prop, 8, Some(&game)).as_deref(), Some("Game"));
        for number in [0, 0x0FC8_C5BE, 0x0FC8_C5C1, 0x1FC8_C5C0, 0x1_0FC8_C5C0, 0xFFFF_FFFF_0FC8_C5C0] {
            assert_eq!(decode_data(number, 8, Some(&game)), None);
        }
        for size in [0, 1, 7, 511, 512, 0x8000_0008, 0xFFFF_FFFE] {
            assert_eq!(decode_data(load_prop, size, Some(&game)), None);
        }
        assert_eq!(decode_data(load_prop, 8, None), None);
        assert_eq!(unsafe { decode_load_prop(0) }, None);
        // A lone surrogate
        assert_eq!(decode_data(load_prop, 2, Some(&[0x00, 0xD8])), None);
    }

    #[test]
    fn load_prop_is_refused_without_a_window_to_run_it() {
        FIND_PROFILE.set(Some(Box::new(|name| Some(name.to_owned()))));
        let received = with_load_prop_data("Game", |lparam| unsafe { receive_copy_data(lparam) });
        assert!(!received);
        assert_eq!(next_load_prop(), None);
    }
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
compile_error!("This crate targets 64-bit x86 Windows.");

mod atomic_file;
pub mod autostart;
pub mod cli;
pub mod config;
pub mod config_store;
pub mod device_settings;
pub mod devices;
mod hscroll;
pub mod inertia;
pub mod ipc;
pub mod locale;
pub mod notch_sound;
mod old_settings;
pub mod program_list;
pub mod program_settings;
mod raw_devices;
pub mod remap;
pub mod scroll;
pub mod sender;
pub mod settings;
pub mod trigger;
pub mod update_check;
mod win32;
pub mod wm_app;

use std::cell::RefCell;
use std::io;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use device_settings::DeviceEntries;
use devices::ConnectedDevice;
pub use program_list::{ListKind, ProgramList, ProgramMap, ProgramMatcher};
pub use program_settings::{Overrides, ScrollSettings, SettingUses};
pub use raw_devices::product_name;
pub use scroll::{ScrollAxis, ScrollConfig, WheelEvent};
pub use sender::MouseButton;
use sender::{InputSender, InputSenderHandle, Point, ResendTags};
pub use trigger::{EngineConfig, TriggerConfig};
use trigger::{HookDecision, HookKeyEvent, HookMouseEvent, TriggerEngine, TriggerHost};
use win32::{Command, LoopEvent};
pub use win32::{
    AdminStartResult, ComApartment, InstanceLock, allow_setting_change_message,
    allow_taskbar_created_message, is_process_elevated, post_window_message, restart_as_admin,
    set_process_priority, system_ui_language,
};
/// The program of a window as the settings dialog adds it to the excluded programs
pub use win32::{
    app_id_of_frame, app_id_of_process, is_app_frame_window, process_path, window_process_id,
};

thread_local! {
    // Low-level hooks, Wait timers, and the Raw Input loop run on the same thread.
    static APP: RefCell<Option<HookApp>> = const { RefCell::new(None) };
}

/// The devices connected, told by the hook thread and not yet taken by the GUI
static CONNECTED_DEVICES: Mutex<Option<Vec<ConnectedDevice>>> = Mutex::new(None);

/// The devices connected, on DEVICES_CHANGED_MESSAGE: None if they were taken already
pub fn take_connected_devices() -> Option<Vec<ConnectedDevice>> {
    CONNECTED_DEVICES.lock().unwrap_or_else(|err| err.into_inner()).take()
}

/// The inputs a mouse hook takes from the queue, at most
const MAX_TAKEN_INPUTS: usize = 256;

const GUI_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

// How many times the mouse hook is tried at the end of a pause, and the wait in between
const RESUME_HOOK_TRIES: u32 = 3;
const RESUME_HOOK_RETRY_DELAY: Duration = Duration::from_millis(100);

pub use wm_app::{
    DEVICES_CHANGED_MESSAGE, HookFailure, IPC_COMMAND_MESSAGE, KEYBOARD_HOOK_FAILED_MESSAGE,
    MOUSE_HOOK_FAILED_MESSAGE, SCROLL_ACTIVITY_MESSAGE, TRAY_CALLBACK_MESSAGE, TRAY_MENU_MESSAGE,
};

struct Win32Host {
    window: win32::InputWindow,
    sender: InputSenderHandle,
    /// To this thread, for what is looked up on another one
    control: EngineControl,
    scroll_window: usize,
    reported_axis: Option<ScrollAxis>,
    // A keyboard hook failure before the GUI watched (at startup): told when it does
    pending_hook_failure: Option<HookFailure>,
    /// The number of the last load (HookFailure::load)
    load: u32,
    /// The scroll bar of H-Scroll Compatibility of the scroll mode, None to send WM_MOUSEHWHEEL
    hscroll: Option<hscroll::HScroll>,
    /// The start of the fine clock (TriggerHost::clock)
    clock_start: Instant,
}

impl Win32Host {
    fn new(window: win32::InputWindow, sender: InputSenderHandle, control: EngineControl) -> Self {
        Self {
            window,
            sender,
            control,
            scroll_window: 0,
            reported_axis: None,
            pending_hook_failure: None,
            load: 0,
            hscroll: None,
            clock_start: Instant::now(),
        }
    }

    fn report_keyboard_hook_failure(&mut self, error: i32, on_load: bool) {
        self.post_hook_failure(HookFailure { error, on_load, load: self.load });
    }

    fn post_hook_failure(&mut self, failure: HookFailure) {
        let (wparam, lparam) = failure.to_params();
        if self.scroll_window == 0
            || !win32::post_window_message(self.scroll_window, KEYBOARD_HOOK_FAILED_MESSAGE, wparam, lparam)
        {
            self.pending_hook_failure = Some(failure);
        }
    }

    /// The mouse hook could not be installed at the end of a pause: told to the GUI, which shows
    /// the pause again, then the error. Not told if the GUI does not watch (it has asked the
    /// end of the pause).
    fn report_mouse_hook_failure(&mut self, error_code: i32) {
        if self.scroll_window != 0 {
            let _ = win32::post_window_message(
                self.scroll_window,
                MOUSE_HOOK_FAILED_MESSAGE,
                error_code as u32 as usize,
                0,
            );
        }
    }
}

impl TriggerHost for Win32Host {
    fn start_raw_input(&mut self) -> bool {
        self.window.register_mouse()
    }

    fn stop_raw_input(&mut self) {
        self.window.unregister_mouse();
    }

    fn start_device_input(&mut self) -> bool {
        self.window.register_mouse_devices()
    }

    fn raw_mice(&self) -> Option<Vec<usize>> {
        raw_devices::raw_mice()
    }

    fn device_path(&self, device: usize) -> Option<String> {
        raw_devices::device_path(device)
    }

    fn look_up_device(&mut self, device: usize, path: String) {
        let control = self.control.clone();
        thread::spawn(move || {
            let id = raw_devices::hardware_id(&path);
            let _ = control.send(Command::DeviceId { device, path, id });
        });
    }

    fn are_buttons_swapped(&self) -> bool {
        win32::are_buttons_swapped()
    }

    /// Told once for the changes until the GUI takes them
    fn show_devices(&mut self, devices: Vec<ConnectedDevice>) {
        let mut connected = CONNECTED_DEVICES.lock().unwrap_or_else(|err| err.into_inner());
        if connected.replace(devices).is_none()
            && !win32::post_window_message(self.scroll_window, DEVICES_CHANGED_MESSAGE, 0, 0)
        {
            *connected = None;
        }
    }

    fn set_poll_timer(&mut self, timeout_ms: u32) {
        self.window.set_poll_timer(timeout_ms);
    }

    fn kill_poll_timer(&mut self) {
        self.window.kill_poll_timer();
    }

    fn set_glide_timer(&mut self) {
        self.window.set_glide_timer();
    }

    fn kill_glide_timer(&mut self) {
        self.window.kill_glide_timer();
    }

    fn clock(&self) -> inertia::Clock {
        inertia::Clock {
            ms: self.clock_start.elapsed().as_secs_f64() * 1000.0,
            ticks: win32::tick_count(),
        }
    }

    fn update_cursor(&mut self, axis: Option<ScrollAxis>) {
        if self.scroll_window != 0
            && self.reported_axis != axis
            && win32::post_scroll(self.scroll_window, axis)
        {
            self.reported_axis = axis;
        }
    }

    fn notify_scroll_activity(&mut self) {}

    fn window_at(&mut self, point: Point) -> usize {
        win32::window_at(point)
    }

    fn program_settings(&self, window: usize, programs: &ProgramMap<Overrides>) -> Option<Overrides> {
        win32::program_of_window(window, programs).copied()
    }

    fn begin_hscroll(&mut self, listed: Option<(usize, &ProgramMatcher)>) {
        self.hscroll = listed.and_then(|(window, programs)| hscroll::HScroll::find(window, programs));
    }

    /// Deltas of the horizontal wheel: to the scroll bar of H-Scroll Compatibility if there is one,
    /// together. If it is gone, or a message cannot be posted, the rest of the scroll is sent as
    /// WM_MOUSEHWHEEL, and so are the deltas none of whose lines was posted, each an input (see
    /// hscroll::Sent).
    fn send_wheels(&mut self, event: WheelEvent, count: u32, generation: u64) {
        let mut wheels = count;
        if let (WheelEvent::Horizontal(delta), Some(h)) = (event, self.hscroll.as_mut()) {
            if h.is_gone() {
                self.hscroll = None;
            } else {
                match h.send(delta, count, hscroll::post) {
                    hscroll::Sent::Posted => wheels = 0,
                    hscroll::Sent::Stopped { unposted } => {
                        self.hscroll = None;
                        wheels = unposted;
                    }
                }
            }
        }
        for _ in 0..wheels {
            self.sender.send_wheel(event, generation);
        }
    }

    fn play_notches(&mut self, count: u32, kind: config::NotchSoundKind, volume: i32) {
        notch_sound::play(count as usize, kind, volume);
    }

    fn send_click(&mut self, button: MouseButton, point: Point, extra_info: usize) {
        self.sender.send_click(button, point, extra_info);
    }

    fn send_diff_point_click(
        &mut self,
        button: MouseButton,
        down_point: Point,
        up_point: Point,
        extra_info: usize,
    ) {
        self.sender
            .send_diff_point_click(button, down_point, up_point, extra_info);
    }

    fn send_down(&mut self, button: MouseButton, point: Point, extra_info: usize) {
        self.sender.send_down(button, point, extra_info);
    }

    fn send_up(&mut self, button: MouseButton, point: Point, extra_info: usize) {
        self.sender.send_up(button, point, extra_info);
    }

    fn set_sender_paused(&mut self, paused: bool) {
        self.sender.set_paused(paused);
    }

    fn set_sender_generation(&mut self, generation: u64) {
        self.sender.set_generation(generation);
    }

    fn cursor_pos(&self) -> Option<Point> {
        win32::cursor_pos()
    }

    fn is_escape_down(&self) -> bool {
        win32::is_escape_down()
    }

    fn is_modifier_down(&self) -> bool {
        win32::is_modifier_down()
    }

    fn is_key_down(&self, vk_code: u32) -> bool {
        win32::is_key_down(vk_code)
    }

    fn is_excluded(&self, point: Point, exclusions: &ProgramMatcher) -> bool {
        win32::is_point_excluded(point, exclusions)
    }
}

struct HookApp {
    host: Win32Host,
    engine: TriggerEngine,
    commands: Receiver<Command>,
}

impl HookApp {
    fn new(
        window: win32::InputWindow,
        sender: InputSenderHandle,
        control: EngineControl,
        commands: Receiver<Command>,
        config: EngineConfig,
        (remap, devices): (remap::RemapConfig, DeviceEntries),
        tags: ResendTags,
    ) -> Self {
        let mut host = Win32Host::new(window, sender, control);
        let mut engine = TriggerEngine::new(config, tags);
        engine.set_mappings(remap, devices, &mut host);
        Self { host, engine, commands }
    }

    fn on_event(&mut self, event: LoopEvent, hooks: &mut win32::Hooks) {
        match event {
            LoopEvent::RawInput { mouse, time } => {
                self.engine.on_raw_input(mouse, time, &mut self.host);
            }
            LoopEvent::DeviceArrived(device) => {
                self.engine.on_device_arrived(device, &mut self.host);
            }
            LoopEvent::DeviceRemoved(device) => {
                self.engine.on_device_removed(device, &mut self.host);
            }
            LoopEvent::PollTimeout => {
                self.engine.on_poll_timeout(&mut self.host);
            }
            LoopEvent::GlideTick => {
                self.engine.on_glide_tick(&mut self.host);
            }
            LoopEvent::Wake => {
                while let Ok(command) = self.commands.try_recv() {
                    match command {
                        Command::Pause(paused) => self.set_paused(paused, hooks),
                        Command::Config(config) => {
                            self.engine.set_config(*config, &mut self.host);
                            self.sync_keyboard_hook(&mut hooks.keyboard, false);
                        }
                        Command::Load(config, load) => {
                            self.host.load = load;
                            self.engine.set_config(*config, &mut self.host);
                            // Installed again on every load, as in .NET (e.g. a Reload after
                            // Windows removed it for a timeout)
                            self.sync_keyboard_hook(&mut hooks.keyboard, true);
                            self.engine.end_scroll_after_load(&mut self.host);
                        }
                        Command::InitState => {
                            self.engine.init_state(&mut self.host);
                            self.sync_keyboard_hook(&mut hooks.keyboard, true);
                        }
                        Command::ReinstallHooks => self.reinstall_hooks(hooks),
                        Command::InputLost => self.engine.on_input_lost(&mut self.host),
                        Command::Mappings(remap, devices) => {
                            self.engine.set_mappings(remap, devices, &mut self.host);
                        }
                        Command::LoadMappings(remap, devices) => {
                            self.engine.load_mappings(remap, devices, &mut self.host);
                        }
                        Command::Devices(devices) => {
                            self.engine.set_device_settings(devices, &mut self.host);
                        }
                        Command::ShowDevices(shown) => self.engine.show_devices(shown, &mut self.host),
                        Command::RefreshDevices => self.engine.refresh_devices(&mut self.host),
                        Command::DeviceId { device, path, id } => {
                            self.engine.on_device_id(device, path, id, &mut self.host);
                        }
                        Command::Stop => win32::quit(),
                        Command::WatchScroll(window) => {
                            self.host.scroll_window = window;
                            self.host.reported_axis = None;
                            if window != 0
                                && let Some(failure) = self.host.pending_hook_failure.take()
                            {
                                self.host.post_hook_failure(failure);
                            }
                        }
                    }
                }
            }
        }
    }

    /// While paused, both hooks are removed: nothing of the input goes through W10Wheel. The
    /// state is reset first, as at the exit (TriggerEngine::set_paused: the buttons held as others
    /// are released, the presses forgotten). The up of a key held when the pause starts passes
    /// alone; the trigger key held when it ends passes until its up (on_keyboard_hook_installed),
    /// the other keys and the buttons pass anyway.
    /// When the pause ends, the mouse hook is installed again first (up to RESUME_HOOK_TRIES
    /// times): if it cannot be, the pause goes on and the GUI is told (MOUSE_HOOK_FAILED_MESSAGE).
    /// Then the keyboard hook. Ended while not paused, the hooks are installed again
    /// (reinstall_hooks): the way to put them first again by hand, e.g. after mouse software that
    /// was turned off and on installed its hook again.
    fn set_paused(&mut self, paused: bool, hooks: &mut win32::Hooks) {
        if paused {
            self.engine.set_paused(true, &mut self.host);
            hooks.remove_mouse();
            self.sync_keyboard_hook(&mut hooks.keyboard, false);
        } else if hooks.has_mouse() {
            self.engine.set_paused(false, &mut self.host);
            self.reinstall_hooks(hooks);
        } else {
            match hooks.install_mouse(RESUME_HOOK_TRIES, RESUME_HOOK_RETRY_DELAY) {
                Ok(()) => {
                    self.engine.set_paused(false, &mut self.host);
                    self.sync_keyboard_hook(&mut hooks.keyboard, true);
                }
                Err(error_code) => self.host.report_mouse_hook_failure(error_code),
            }
        }
    }

    /// Installs the hooks again, to be first in the chain again (the newest hook is called
    /// first). Each new hook is installed before the old one is removed: a scroll in progress
    /// goes on. If one cannot be installed now, the old one stays and nothing is reported. While
    /// paused, none is installed (both are removed: see set_paused). At the end of a pause the
    /// keyboard hook is installed where there was none, and a failure is reported as at a load
    /// (the setting turned off, not stored).
    /// Only a hook that Windows had removed already has its records reset (events may have been
    /// missed); the input missed while the session was locked or the system asleep is reset by
    /// the InputLost sent then (see app.rs, on_input_lost).
    fn reinstall_hooks(&mut self, hooks: &mut win32::Hooks) {
        if let Ok(true) = hooks.reinstall_mouse() {
            self.engine.on_mouse_hook_lost(&mut self.host);
        }
        self.sync_keyboard_hook(&mut hooks.keyboard, true);
    }

    fn sync_keyboard_hook(&mut self, keyboard_hook: &mut Option<win32::KeyboardHook>, reinstall: bool) {
        let enabled = self.engine.keyboard_hook_enabled();
        match win32::KeyboardHook::sync(keyboard_hook, enabled, reinstall) {
            // Replaced seamlessly: the records of the keys still hold.
            win32::KeyboardHookSync::Unchanged
            | win32::KeyboardHookSync::Replaced {
                old_hook_lost: false,
            } => {}
            // Installed where there was none (the end of a pause, startup, turned on): no records
            // of keys are kept (reset when it was removed or could not be installed); a trigger
            // key held now passes until its up.
            win32::KeyboardHookSync::Installed => {
                self.engine.on_keyboard_hook_installed(&mut self.host);
            }
            win32::KeyboardHookSync::Replaced {
                old_hook_lost: true,
            } => {
                self.engine.on_keyboard_hook_lost(&mut self.host);
            }
            win32::KeyboardHookSync::Removed => {
                self.engine.on_keyboard_hook_removed(&mut self.host);
            }
            win32::KeyboardHookSync::Failed(error_code) => {
                // No hook (there was none): as when it is turned off. The GUI turns the setting
                // off and says why (.NET: Ctx.setKeyboardHookOf).
                self.engine.on_keyboard_hook_removed(&mut self.host);
                self.host.report_keyboard_hook_failure(error_code, reinstall);
            }
        }
    }

    fn shutdown(&mut self) {
        self.engine.shutdown(&mut self.host);
    }
}

fn handle_session_end() {
    // The commands refused from now on (see ipc), before the GUI has taken the exit: one taken
    // meanwhile would not run
    ipc::request_exit();
    let _ = APP.try_with(|app| {
        if let Ok(mut app_opt) = app.try_borrow_mut()
            && let Some(app) = app_opt.as_mut()
        {
            app.shutdown();
            if app.host.scroll_window != 0 {
                let _ = win32::post_window_message(
                    app.host.scroll_window,
                    IPC_COMMAND_MESSAGE,
                    ipc::W10_MESSAGE_EXIT as usize,
                    0,
                );
            }
            win32::quit();
        }
    });
}

fn handle_mouse(event: HookMouseEvent) -> HookDecision {
    take_inputs_of(&event);
    APP.try_with(|app| {
        app.try_borrow_mut()
            .ok()
            .and_then(|mut app| {
                app.as_mut()
                    .map(|app| app.engine.handle_mouse(event, &mut app.host))
            })
            .unwrap_or(HookDecision::Pass)
    })
    .unwrap_or(HookDecision::Pass)
}

/// While the devices are told apart, the inputs in the queue up to that of a button, handled before
/// it (see devices). The app not borrowed while the queue is looked in.
fn take_inputs_of(event: &HookMouseEvent) {
    for _ in 0..MAX_TAKEN_INPUTS {
        let is_wanted = APP.try_with(|app| {
            app.try_borrow().is_ok_and(|app| app.as_ref().is_some_and(|app| app.engine.wants_raw_input(event)))
        });
        if is_wanted != Ok(true) {
            return;
        }
        let Some((mouse, time)) = win32::take_raw_input() else {
            return;
        };
        if let Some(mouse) = mouse {
            APP.with(|app| {
                if let Ok(mut app) = app.try_borrow_mut()
                    && let Some(app) = app.as_mut()
                {
                    app.engine.on_raw_input(mouse, time, &mut app.host);
                }
            });
        }
    }
}

fn handle_key(event: HookKeyEvent) -> HookDecision {
    APP.try_with(|app| {
        app.try_borrow_mut()
            .ok()
            .and_then(|mut app| {
                app.as_mut()
                    .map(|app| app.engine.handle_key(event, &mut app.host))
            })
            .unwrap_or(HookDecision::Pass)
    })
    .unwrap_or(HookDecision::Pass)
}

fn run_input_loop(
    config: EngineConfig,
    mappings: (remap::RemapConfig, DeviceEntries),
    control: EngineControl,
    commands: Receiver<Command>,
    on_ready: impl FnOnce(u32),
) -> io::Result<()> {
    let window = win32::InputWindow::new()?;
    let tags = ResendTags::next_unique();
    let initial_keyboard_hook = config.trigger.keyboard_enabled();
    let mut sender = InputSender::start(win32::Win32SendSink);
    let begin_close_handle = sender.handle();

    APP.with(|app| {
        app.replace(Some(HookApp::new(
            window,
            sender.handle(),
            control,
            commands,
            config,
            mappings,
            tags,
        )));
    });

    let result = win32::message_loop(
        initial_keyboard_hook,
        |installed| {
            APP.with_borrow_mut(|app| {
                if let Some(app) = app.as_mut() {
                    match installed {
                        // As a hook installed where there was none later (sync_keyboard_hook): a
                        // trigger key held at the start (e.g. W10Wheel started by a shortcut with
                        // it) passes until its up
                        Ok(()) => app.engine.on_keyboard_hook_installed(&mut app.host),
                        // Not fatal (as in .NET): W10Wheel runs without the keyboard trigger, and
                        // says why
                        Err(error_code) => app.host.report_keyboard_hook_failure(error_code, true),
                    }
                }
            });
        },
        on_ready,
        move || begin_close_handle.begin_close(),
        |event, hooks| {
            APP.with_borrow_mut(|app| {
                if let Some(app) = app.as_mut() {
                    app.on_event(event, hooks);
                }
            });
        },
    );

    APP.with(|app| {
        if let Some(mut app) = app.replace(None) {
            app.shutdown();
        }
    });
    sender.close();
    result
}

#[derive(Clone)]
pub struct EngineControl {
    thread: u32,
    commands: Sender<Command>,
}

impl EngineControl {
    fn send(&self, command: Command) -> io::Result<()> {
        self.commands.send(command).map_err(|_| {
            io::Error::new(io::ErrorKind::BrokenPipe, "input hook thread stopped")
        })?;
        win32::post_wake(self.thread)
    }

    pub fn set_paused(&self, paused: bool) -> io::Result<()> {
        self.send(Command::Pause(paused))
    }

    /// A setting changed: applied at once (a scroll in progress goes on)
    pub fn set_config(&self, config: EngineConfig) -> io::Result<()> {
        self.send(Command::Config(Box::new(config)))
    }

    /// A profile loaded (Reload, switching, adding, deleting or resetting it): applied, the
    /// keyboard hook installed again, and a scroll in progress ended. load: the number of this load,
    /// told with a failure of the hook since (HookFailure::load).
    pub fn load_config(&self, config: EngineConfig, load: u32) -> io::Result<()> {
        self.send(Command::Load(Box::new(config), load))
    }

    pub fn init_state(&self) -> io::Result<()> {
        self.send(Command::InitState)
    }

    /// Installs the hooks again (after a resume or an unlock): first in the chain again
    pub fn reinstall_hooks(&self) -> io::Result<()> {
        self.send(Command::ReinstallHooks)
    }

    /// The input was not seen (a lock, an unlock, a suspend or a resume): a scroll is ended and
    /// the records of all keys and buttons are reset
    pub fn input_lost(&self) -> io::Result<()> {
        self.send(Command::InputLost)
    }

    pub fn watch_scroll(&self, window: usize) -> io::Result<()> {
        self.send(Command::WatchScroll(window))
    }

    /// The mappings applied, with the settings of the devices: the presses held as other buttons are
    /// released. The caller passes `remap` off unless W10Wheel runs as administrator
    /// (RemapConfig::effective).
    pub fn set_mappings(&self, remap: remap::RemapConfig, devices: DeviceEntries) -> io::Result<()> {
        self.send(Command::Mappings(remap, devices))
    }

    /// As set_mappings, those read again (Reload): the double trigger's wait and a scroll in progress
    /// are ended too
    pub fn load_mappings(&self, remap: remap::RemapConfig, devices: DeviceEntries) -> io::Result<()> {
        self.send(Command::LoadMappings(remap, devices))
    }

    /// The settings of the devices changed (turned on or off, deleted): a scroll in
    /// progress is ended
    pub fn set_devices(&self, devices: DeviceEntries) -> io::Result<()> {
        self.send(Command::Devices(devices))
    }

    /// The devices are shown, or not any more: they are told while they are
    /// (DEVICES_CHANGED_MESSAGE, take_connected_devices)
    pub fn show_devices(&self, shown: bool) -> io::Result<()> {
        self.send(Command::ShowDevices(shown))
    }

    /// The devices connected are read again (after a resume or an unlock)
    pub fn refresh_devices(&self) -> io::Result<()> {
        self.send(Command::RefreshDevices)
    }
}

pub struct InputEngine {
    control: EngineControl,
    worker: JoinHandle<io::Result<()>>,
    completed: Receiver<()>,
}

impl InputEngine {
    /// remap, devices: see EngineControl::set_mappings. In use before the hooks are installed.
    pub fn start(config: EngineConfig, remap: remap::RemapConfig, devices: DeviceEntries) -> io::Result<Self> {
        let (ready, thread_id) = mpsc::sync_channel(0);
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (completion, completed) = mpsc::channel();
        let own_commands = cmd_tx.clone();
        let worker = thread::Builder::new()
            .name("w10wheel-hook".into())
            .spawn(move || {
                let control = EngineControl { thread: win32::current_thread_id(), commands: own_commands };
                let result = run_input_loop(config, (remap, devices), control, cmd_rx, move |id| {
                    if ready.send(id).is_err() {
                        win32::quit();
                    }
                });
                let _ = completion.send(());
                result
            })?;
        match thread_id.recv() {
            Ok(id) => Ok(Self {
                control: EngineControl {
                    thread: id,
                    commands: cmd_tx,
                },
                worker,
                completed,
            }),
            Err(_) => {
                join_engine(worker)?;
                Err(io::Error::other("input hook exited during startup"))
            }
        }
    }

    pub fn control(&self) -> EngineControl {
        self.control.clone()
    }

    pub fn shutdown(self) -> io::Result<()> {
        if !self.worker.is_finished() {
            self.control.send(Command::Stop)?;
            if matches!(
                self.completed.recv_timeout(GUI_SHUTDOWN_TIMEOUT),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                let _ = self.control.send(Command::Stop);
            }
        }
        join_engine(self.worker)
    }
}

fn join_engine(worker: JoinHandle<io::Result<()>>) -> io::Result<()> {
    worker
        .join()
        .map_err(|_| io::Error::other("input hook stopped unexpectedly"))?
}

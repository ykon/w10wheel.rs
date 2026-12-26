//! The auto start at sign-in as administrator (as the .NET version: AutoStart.fs): a task of Task
//! Scheduler, registered and deleted from the settings dialog (General page). A shortcut in the
//! Startup folder or a Run value, even set to run as administrator, is not started at sign-in:
//! Windows skips the items that need elevation. The task runs with the highest privileges of the
//! user (no UAC prompt). The other auto starts of a W10Wheel.exe (tasks, shortcuts in the Startup
//! folders, Run values) are found, to be deleted: with two, W10Wheel would be started twice (the
//! second exits as a double launch).

use std::cmp::Ordering;
use std::io;
use std::path::Path;
use std::sync::OnceLock;

use time::format_description::well_known::{Iso8601, Rfc3339};
use time::{OffsetDateTime, PrimitiveDateTime};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::System::TaskScheduler::{
    IAction, IExecAction, ILogonTrigger, IPrincipal, ITaskDefinition, ITaskFolder, ITaskService,
    ITrigger, TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE, TASK_ENUM_HIDDEN,
    TASK_LOGON_INTERACTIVE_TOKEN, TASK_RUNLEVEL_HIGHEST, TASK_TRIGGER_LOGON, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonStartup, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Startup,
    IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{BSTR, GUID, HRESULT, Interface};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE, Type};
use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
use windows_sys::Win32::Storage::FileSystem::SearchPathW;
use windows_sys::Win32::System::Registry::KEY_SET_VALUE;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW,
    SHFileOperationW,
};
use windows_sys::core::w;

use crate::cli::RESTART_ADMIN_ARG;
use crate::properties::PROGRAM_NAME;
use crate::win32::{self, ComApartment};

/// An error of Task Scheduler, of the registry (a windows::core::Error: its HRESULT and the
/// description of the object if it gives one) or of the shell: told by error_message
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

const EXE_NAME: &str = "W10Wheel.exe";
/// The author of the task, as W10Wheel.NET writes its own
const AUTHOR: &str = "W10Wheel.rs";

/// A value that a method of Task Scheduler writes (its out parameter)
fn out<T: Default>(get: impl FnOnce(*mut T) -> windows::core::Result<()>) -> Result<T> {
    let mut value = T::default();
    get(&mut value)?;
    Ok(value)
}

/// A text that a method of Task Scheduler writes (none: "")
fn text(get: impl FnOnce(*mut BSTR) -> windows::core::Result<()>) -> Result<String> {
    out(get).map(|b| String::from_utf16_lossy(&b))
}

fn is_true(value: VARIANT_BOOL) -> bool {
    value.as_bool()
}

/// The code of an error of Windows (an HRESULT)
fn hresult_of(e: &Error) -> Option<u32> {
    e.downcast_ref::<windows::core::Error>()
        .map(|e| e.code().0 as u32)
}

/// The task (or its folder, a key or a value of the registry) does not exist
fn is_not_found(e: &Error) -> bool {
    matches!(hresult_of(e), Some(0x8007_0002 | 0x8007_0003))
}

/// The message of a code of Windows (a Win32 error or an HRESULT), as the system tells it
fn system_message(code: u32) -> String {
    HRESULT(code as i32).message().trim_end().to_owned()
}

/// The message of an error, with its code (the description of Task Scheduler if it gives one)
pub fn error_message(e: &Error) -> String {
    match e.downcast_ref::<windows::core::Error>() {
        Some(e) => format!("{} (0x{:08X})", e.message().trim(), e.code().0 as u32),
        None => e.to_string(),
    }
}

fn connect() -> Result<ITaskService> {
    let service: ITaskService = unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }?;
    let none = VARIANT::default();
    unsafe { service.Connect(&none, &none, &none, &none) }?;
    Ok(service)
}

fn folder(service: &ITaskService, path: &str) -> Result<ITaskFolder> {
    Ok(unsafe { service.GetFolder(&BSTR::from(path)) }?)
}

/// The actions of a task (definition: of the task)
fn actions(definition: &ITaskDefinition) -> Result<Vec<IAction>> {
    let actions = unsafe { definition.Actions() }?;
    (1..=out(|n| unsafe { actions.Count(n) })?)
        .map(|i| Ok(unsafe { actions.get_Item(i) }?))
        .collect()
}

/// The triggers of a task (definition: of the task)
fn triggers(definition: &ITaskDefinition) -> Result<Vec<ITrigger>> {
    let triggers = unsafe { definition.Triggers() }?;
    (1..=out(|n| unsafe { triggers.Count(n) })?)
        .map(|i| Ok(unsafe { triggers.get_Item(i) }?))
        .collect()
}

/// The user who runs W10Wheel (who signs in): read once
struct Account {
    /// e.g. "S-1-5-21-..."
    sid: String,
    /// With the domain (or the computer), as Task Scheduler takes it
    name: String,
    /// Without it: as shown to the user
    short_name: String,
}

fn read_account() -> Option<Account> {
    win32::with_user_sid(account_of).flatten()
}

fn account_of(sid: *const std::ffi::c_void) -> Option<Account> {
    let sid_text = win32::sid_text(sid)?;
    let (account, domain) = win32::account_of_sid(sid)
        // Not resolved (e.g. an account of Microsoft Entra ID): by the name of the user
        .unwrap_or_else(|| (win32::user_name().unwrap_or_default(), String::new()));
    let name = if domain.is_empty() {
        account.clone()
    } else {
        format!("{domain}\\{account}")
    };
    Some(Account {
        sid: sid_text,
        name,
        short_name: account,
    })
}

fn account() -> Result<&'static Account> {
    static ACCOUNT: OnceLock<Option<Account>> = OnceLock::new();
    ACCOUNT
        .get_or_init(read_account)
        .as_ref()
        .ok_or_else(|| "The user could not be read".into())
}

/// The user, without the domain (or the computer, maybe long): as shown to the user
pub fn short_user_name() -> String {
    account().map(|a| a.short_name.clone()).unwrap_or_default()
}

/// The SID of the user (e.g. "S-1-5-21-..."): the user of the task, as the name may not be resolved
/// (e.g. an account of Microsoft Entra ID: 0x80070534) and changes with a rename
fn user_sid() -> Result<&'static str> {
    Ok(account()?.sid.as_str())
}

/// The task of W10Wheel in the root folder: one per user (each user of the computer can have one),
/// named W10Wheel, not W10Wheel.rs: the auto start of W10Wheel, whatever its version (the same as
/// the .NET and Java versions). With the SID of the account, as other programs name their tasks of
/// a user (e.g. "OneDrive Startup Task-S-1-5-21-..."): two accounts can have the same name (e.g. a
/// local and a domain account).
fn task_name() -> Result<String> {
    Ok(format!("{PROGRAM_NAME}-{}", user_sid()?))
}

/// Compared as Windows compares paths and names, in any case (CompareStringOrdinal: as NTFS, not as
/// Unicode lowercase, e.g. the Kelvin sign is not K)
fn eq_ignore_case(a: &str, b: &str) -> bool {
    let a: Vec<u16> = a.encode_utf16().collect();
    let b: Vec<u16> = b.encode_utf16().collect();
    eq_ignore_case_wide(&a, &b)
}

fn eq_ignore_case_wide(a: &[u16], b: &[u16]) -> bool {
    let (Ok(a_len), Ok(b_len)) = (i32::try_from(a.len()), i32::try_from(b.len())) else {
        return false;
    };
    unsafe { CompareStringOrdinal(a.as_ptr(), a_len, b.as_ptr(), b_len, 1) == CSTR_EQUAL }
}

fn trim_quotes(s: &str) -> &str {
    s.trim().trim_matches('"')
}

fn expand(s: &str) -> String {
    win32::expand_environment(s).unwrap_or_else(|| s.to_owned())
}

fn has_extension(path: &str) -> bool {
    Path::new(path).extension().is_some()
}

/// Whether a program (a task's program, a shortcut's target) is a W10Wheel.exe: its file name, in
/// any case, quoted or not (e.g. the Java or the .NET version too, or a copy in another folder)
pub(crate) fn is_w10wheel_program(program: &str) -> bool {
    Path::new(trim_quotes(program))
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| eq_ignore_case(n, EXE_NAME))
}

/// A file as CreateProcess searches it: a path as it is, a name alone in the folders of Windows and
/// of PATH (e.g. cmd); ".exe" added if it has no extension
fn find_file(part: &str) -> Option<String> {
    let path = expand(part);
    if path.contains(['\\', '/', ':']) {
        let names = if has_extension(&path) {
            vec![path]
        } else {
            vec![format!("{path}.exe"), path]
        };
        return names.into_iter().find(|p| Path::new(p).is_file());
    }
    let name: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut buf = vec![0u16; 1024];
    let len = unsafe {
        SearchPathW(
            std::ptr::null(),
            name.as_ptr(),
            w!(".exe"),
            buf.len() as u32,
            buf.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    } as usize;
    (len > 0 && len < buf.len()).then(|| String::from_utf16_lossy(&buf[..len]))
}

/// The program of a command line (a Run value), not its arguments: a W10Wheel.exe given to another
/// program is not an auto start of W10Wheel. Quoted; or else, as Windows reads an unquoted path with
/// spaces, the shortest part up to a space or the end that is a file (e.g. cmd in "cmd /c ...").
/// None if no file is found (e.g. moved: it starts nothing, and what it would run cannot be told).
/// Without an extension, ".exe" is added, as Windows does (quoted too: "C:\Tools\W10Wheel" runs
/// C:\Tools\W10Wheel.exe). With its arguments: the rest of the command line, trimmed.
pub(crate) fn command_parts(command: &str) -> Option<(String, String)> {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        let (program, args) = match rest.find('"') {
            Some(i) => (&rest[..i], rest[i + 1..].trim()),
            None => (rest, ""),
        };
        let program = if !program.is_empty() && !has_extension(program) {
            format!("{program}.exe")
        } else {
            program.to_owned()
        };
        return Some((program, args.to_owned()));
    }
    c.char_indices()
        .filter(|(_, ch)| ch.is_whitespace())
        .map(|(i, _)| i)
        .chain([c.len()])
        .filter(|&i| i > 0)
        .find_map(|i| find_file(&c[..i]).map(|p| (p, c[i..].trim().to_owned())))
}

/// Arguments that make W10Wheel exit at once, without starting: a command (e.g. --sendPause true,
/// to the W10Wheel running), or an unknown one (an error). Not an auto start: it does not start
/// W10Wheel twice. Their first argument (quoted or not, as the program reads it) starts with --,
/// but the argument of a restart as administrator (--restartAdmin: W10Wheel starts).
pub(crate) fn is_command_arguments(args: &str) -> bool {
    let a = args.trim_start();
    let first = match a.strip_prefix('"') {
        Some(rest) => rest.find('"').map_or(rest, |i| &rest[..i]),
        None => a.find([' ', '\t']).map_or(a, |i| &a[..i]),
    };
    first.starts_with("--") && first != RESTART_ADMIN_ARG
}

/// The program of a task's action as a full path (quoted or not, maybe with environment variables)
fn program_path(command: &str) -> String {
    let path = expand(trim_quotes(command));
    std::path::absolute(&path).map_or(path, |p| p.to_string_lossy().into_owned())
}

pub(crate) fn is_same_program(command: &str, exe_path: &str) -> bool {
    eq_ignore_case(&program_path(command), &program_path(exe_path))
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The definition of the task (the XML of Task Scheduler). Not as the defaults of Task Scheduler:
/// started on battery too (DisallowStartIfOnBatteries is true by default), never stopped (the
/// default ExecutionTimeLimit of 72 hours would end W10Wheel), at the normal priority (7 by default:
/// a lower I/O and memory priority; W10Wheel sets its CPU priority itself), and not started again
/// if it is running. No arguments: the Default properties, as W10Wheel started by hand. Started 10
/// seconds after sign-in (about when Windows starts the Startup and Run items): its hooks installed
/// after those of the programs started at sign-in, they are called first (the last installed low
/// level hook is called first), and the taskbar is ready for the tray icon. user: the SID of the
/// user (user_sid), for the trigger and the principal.
pub(crate) fn task_xml(user: &str, exe_path: &str) -> String {
    let dir = Path::new(exe_path)
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Quoted: a path with spaces
    let command = escape_xml(&format!("\"{exe_path}\""));
    let dir = escape_xml(&dir);
    format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>{AUTHOR}</Author>
    <Description>Starts W10Wheel.rs as administrator at sign-in (registered from its settings dialog)</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
      <Delay>PT10S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <WorkingDirectory>{dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>"#
    )
}

/// The program of an action and its arguments ("" if none), None for one that runs none (e.g. a
/// message)
type ActionProgram = Option<(String, String)>;

/// The actions of a task (definition: of the task)
fn action_programs(definition: &ITaskDefinition) -> Result<Vec<ActionProgram>> {
    actions(definition)?
        .iter()
        .map(|a| {
            Ok(if out(|t| unsafe { a.Type(t) })? == TASK_ACTION_EXEC {
                let exec: IExecAction = a.cast()?;
                Some((
                    text(|p| unsafe { exec.Path(p) })?,
                    text(|p| unsafe { exec.Arguments(p) })?,
                ))
            } else {
                None
            })
        })
        .collect()
}

/// The actions of a task (action_programs) run W10Wheel.exe only, and one starts it (not only
/// commands to the W10Wheel running, e.g. --sendPause true: they do not start it twice)
pub(crate) fn starts_w10wheel_only(actions: &[ActionProgram]) -> bool {
    !actions.is_empty()
        && actions
            .iter()
            .all(|a| a.as_ref().is_some_and(|(p, _)| is_w10wheel_program(p)))
        && actions.iter().any(|a| {
            a.as_ref()
                .is_some_and(|(_, args)| !is_command_arguments(args))
        })
}

/// A program and its arguments as shown to the user (arguments of spaces only: none)
fn command_line(program: &str, args: &str) -> String {
    let a = args.trim();
    if a.is_empty() {
        program.to_owned()
    } else {
        format!("{program} {a}")
    }
}

/// Whether a user of Task Scheduler (a name, with the domain or not, or a SID) is the user who runs
/// W10Wheel. Compared by SID: the same name can be of another account (e.g. a local and a domain
/// account); by name if it cannot be resolved. None (e.g. a principal that is a group): not.
fn is_current_user(user_id: &str) -> bool {
    let user_id = user_id.trim();
    let Ok(account) = account() else {
        return false;
    };
    if user_id.is_empty() {
        return false;
    }
    match win32::with_sid_of(user_id, win32::sid_text) {
        Some(sid) => sid.eq_ignore_ascii_case(&account.sid),
        None => eq_ignore_case(user_id, &account.name),
    }
}

/// Whether this user is in a group of Task Scheduler (a name or a SID), as the token of W10Wheel
/// tells it (e.g. Users, or Administrators: W10Wheel is running as administrator then)
fn is_in_group(group_id: &str) -> bool {
    let group_id = group_id.trim();
    !group_id.is_empty() && win32::with_sid_of(group_id, win32::token_has_sid).unwrap_or(false)
}

/// The user of a logon trigger ("": any user)
fn logon_user(trigger: &ITrigger) -> Result<String> {
    let logon: ILogonTrigger = trigger.cast()?;
    text(|p| unsafe { logon.UserId(p) })
}

/// A logon trigger for this user or any user (no user)
fn is_sign_in_trigger(trigger: &ITrigger) -> Result<bool> {
    if out(|t| unsafe { trigger.Type(t) })? != TASK_TRIGGER_LOGON {
        return Ok(false);
    }
    let user_id = logon_user(trigger)?;
    Ok(user_id.trim().is_empty() || is_current_user(&user_id))
}

/// Run as this user, in the session where the user signs in (InteractiveToken: not as another user,
/// nor whether the user is signed in or not, without a desktop), with the highest privileges (as
/// administrator) (definition: of the task)
fn runs_as_admin_of_this_user(definition: &ITaskDefinition) -> Result<bool> {
    let principal = unsafe { definition.Principal() }?;
    Ok(is_current_user(&principal_user(&principal)?)
        && out(|t| unsafe { principal.LogonType(t) })? == TASK_LOGON_INTERACTIVE_TOKEN
        && out(|l| unsafe { principal.RunLevel(l) })? == TASK_RUNLEVEL_HIGHEST)
}

fn principal_user(principal: &IPrincipal) -> Result<String> {
    text(|p| unsafe { principal.UserId(p) })
}

/// A boundary of a trigger (StartBoundary, EndBoundary, as Task Scheduler writes it): with its
/// offset (or Z), or in the local time (as Task Scheduler reads it: compared to the local time)
enum Boundary {
    At(OffsetDateTime),
    Local(PrimitiveDateTime),
}

/// None if none, or if it cannot be read (not told as passed)
fn boundary(text: &str) -> Option<Boundary> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    OffsetDateTime::parse(t, &Rfc3339)
        .map(Boundary::At)
        .or_else(|_| PrimitiveDateTime::parse(t, &Iso8601::DEFAULT).map(Boundary::Local))
        .ok()
}

/// How a boundary compares to now (now: in the local time, its offset)
fn compare(b: &Boundary, now: OffsetDateTime) -> Ordering {
    match b {
        Boundary::At(t) => t.cmp(&now),
        Boundary::Local(t) => t.cmp(&PrimitiveDateTime::new(now.date(), now.time())),
    }
}

/// A trigger that can start the task now (in the local time, its offset): its start reached, its
/// end not
pub(crate) fn is_active_between(start: &str, end: &str, now: OffsetDateTime) -> bool {
    boundary(start).is_none_or(|s| compare(&s, now) != Ordering::Greater)
        && boundary(end).is_none_or(|e| compare(&e, now) == Ordering::Greater)
}

fn is_active(trigger: &ITrigger) -> Result<bool> {
    let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    Ok(is_active_between(
        &text(|b| unsafe { trigger.StartBoundary(b) })?,
        &text(|b| unsafe { trigger.EndBoundary(b) })?,
        now,
    ))
}

/// Whom a task started at sign-in is for
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SignInScope {
    /// This user: run as this user
    ThisUser,
    /// All the users: run as a group of this user (as the user who signs in), at the sign-in of
    /// any user
    AllUsers,
}

/// Started at the sign-in of this user only (all its triggers are logon triggers of this user or
/// of any user: deleting the task deletes them all, none to start it at other times nor at the
/// sign-in of another user alone), and run as this user (ThisUser), or as a group of this user at
/// the sign-in of any user (AllUsers: e.g. a task made for all the users, as the Startup folder of
/// all users); None if not (e.g. run as another user, or as a group this user is not in). Enabled
/// or not, the task and its triggers: a disabled one would start W10Wheel twice once enabled again.
pub(crate) fn sign_in_scope(definition: &ITaskDefinition) -> Result<Option<SignInScope>> {
    let triggers = triggers(definition)?;
    let principal = unsafe { definition.Principal() }?;
    if triggers.is_empty() {
        return Ok(None);
    }
    for t in &triggers {
        if !is_sign_in_trigger(t)? {
            return Ok(None);
        }
    }
    if is_current_user(&principal_user(&principal)?) {
        return Ok(Some(SignInScope::ThisUser));
    }
    if !is_in_group(&text(|p| unsafe { principal.GroupId(p) })?) {
        return Ok(None);
    }
    // As a group at the sign-in of this user alone: for this user only
    for t in &triggers {
        if logon_user(t)?.trim().is_empty() {
            return Ok(Some(SignInScope::AllUsers));
        }
    }
    Ok(Some(SignInScope::ThisUser))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    NotRegistered,
    Registered,
    /// The task runs another W10Wheel.exe alone (e.g. the Java version, a copy in another folder,
    /// or W10Wheel moved): its program. Registering replaces it.
    OtherW10Wheel(String),
    /// For this program, but not started at sign-in: the task or its logon triggers disabled (e.g.
    /// in Task Scheduler). Registering again repairs it.
    Disabled,
    /// Changed so that it does not start W10Wheel as administrator when this user signs in (e.g.
    /// in Task Scheduler): to run another program than W10Wheel.exe, none or more than one (who
    /// registered it cannot be told: maybe this program), or, for this program, to a command (e.g.
    /// --sendPause true), not with the highest privileges, as another user or whether the user is
    /// signed in or not, no logon trigger of this user, or its logon triggers expired (or not
    /// active yet). Registering again repairs it. Other changes (e.g. its delay, or not on battery)
    /// are left as they are: it still does what it is for.
    Changed,
}

/// The state of a task of W10Wheel registered (enabled: the task; definition: its definition) for
/// this program (exe_path)
pub(crate) fn status_of(
    enabled: bool,
    definition: &ITaskDefinition,
    exe_path: &str,
) -> Result<Status> {
    let actions = action_programs(definition)?;
    let [Some((program, args))] = actions.as_slice() else {
        return Ok(Status::Changed);
    };
    if !is_same_program(program, exe_path) {
        return Ok(if is_w10wheel_program(program) {
            // Without quotes, as the program is shown
            Status::OtherW10Wheel(trim_quotes(program).to_owned())
        } else {
            Status::Changed
        });
    }
    // The logon triggers of this user or of any user
    let mut sign_in = Vec::new();
    for t in triggers(definition)? {
        if is_sign_in_trigger(&t)? {
            sign_in.push(t);
        }
    }
    if is_command_arguments(args) || !runs_as_admin_of_this_user(definition)? || sign_in.is_empty()
    {
        return Ok(Status::Changed);
    }
    let mut on = Vec::new();
    for t in sign_in {
        if is_true(out(|e| unsafe { t.Enabled(e) })?) {
            on.push(t);
        }
    }
    if !enabled || on.is_empty() {
        return Ok(Status::Disabled);
    }
    for t in &on {
        if is_active(t)? {
            return Ok(Status::Registered);
        }
    }
    Ok(Status::Changed)
}

/// The state of the task of W10Wheel for this program (exe_path). An error if Task Scheduler cannot
/// be read (e.g. access denied).
pub fn get_status(exe_path: &str) -> Result<Status> {
    let _com = ComApartment::init();
    let root = folder(&connect()?, "\\")?;
    let task = match unsafe { root.GetTask(&BSTR::from(task_name()?)) } {
        Ok(t) => t,
        Err(e) if is_not_found(&e.clone().into()) => return Ok(Status::NotRegistered),
        Err(e) => return Err(e.into()),
    };
    status_of(
        is_true(unsafe { task.Enabled() }?),
        &unsafe { task.Definition() }?,
        exe_path,
    )
}

/// Registered for this user, or updated (e.g. for another path). Needs W10Wheel running as
/// administrator (the highest privileges).
pub fn register(exe_path: &str) -> Result<()> {
    let _com = ComApartment::init();
    let xml = task_xml(user_sid()?, exe_path);
    let root = folder(&connect()?, "\\")?;
    let none = VARIANT::default();
    unsafe {
        root.RegisterTask(
            &BSTR::from(task_name()?),
            &BSTR::from(xml),
            TASK_CREATE_OR_UPDATE.0,
            &none,
            &none,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &none,
        )
    }?;
    Ok(())
}

fn delete_task(service: &ITaskService, path: &str) -> Result<()> {
    let (dir, name) = match path.rfind('\\') {
        Some(i) if i > 0 => (&path[..i], &path[i + 1..]),
        Some(i) => ("\\", &path[i + 1..]),
        None => ("\\", path),
    };
    let result = folder(service, dir)
        .and_then(|f| Ok(unsafe { f.DeleteTask(&BSTR::from(name), 0) }?));
    match result {
        Err(e) if !is_not_found(&e) => Err(e),
        _ => Ok(()),
    }
}

/// Nothing if it is not registered
pub fn unregister() -> Result<()> {
    let _com = ComApartment::init();
    delete_task(&connect()?, &format!("\\{}", task_name()?))
}

/// Another auto start of a W10Wheel.exe
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The path of the task (with its folders), its command, and whether it is for all the users
    ScheduledTask {
        path: String,
        command: String,
        all_users: bool,
    },
    /// A shortcut in a Startup folder (all_users: that of all users) and its target (with its
    /// arguments)
    Shortcut {
        file: String,
        target: String,
        all_users: bool,
    },
    /// A value of a Run key: of HKLM (all_users) or HKCU, of the 32-bit programs (wow32) or not,
    /// its name and its command
    RunValue {
        all_users: bool,
        wow32: bool,
        name: String,
        command: String,
    },
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_KEY_WOW32: &str = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run";

impl Found {
    /// Where it is, as shown to the user (e.g. "HKLM\Software\WOW6432Node\...\Run\W10Wheel")
    pub fn location(&self) -> String {
        match self {
            Self::ScheduledTask { path, .. } => path.clone(),
            Self::Shortcut { file, .. } => file.clone(),
            Self::RunValue {
                all_users,
                wow32,
                name,
                ..
            } => {
                let root = if *all_users { "HKLM" } else { "HKCU" };
                let key = if *wow32 { RUN_KEY_WOW32 } else { RUN_KEY };
                format!("{root}\\{key}\\{name}")
            }
        }
    }

    pub fn command(&self) -> &str {
        match self {
            Self::ScheduledTask { command, .. }
            | Self::Shortcut {
                target: command, ..
            }
            | Self::RunValue { command, .. } => command,
        }
    }

    /// For all the users of the computer (a task for all the users, the Startup folder of all
    /// users, a Run value of HKLM): deleting it changes their sign-in too
    pub fn is_for_all_users(&self) -> bool {
        match self {
            Self::ScheduledTask { all_users, .. }
            | Self::Shortcut { all_users, .. }
            | Self::RunValue { all_users, .. } => *all_users,
        }
    }
}

/// The tasks in all the folders (the hidden ones too) but the task of W10Wheel that start a
/// W10Wheel.exe at the sign-in of this user (enabled or not; not only a command:
/// is_command_arguments), and run nothing else: deleting a task deletes all its actions and
/// triggers (not a task run at other times, nor one of another user; one for all the users is, as
/// a Run value of HKLM: sign_in_scope). A task or a folder that cannot be read is skipped.
fn find_tasks() -> Result<Vec<Found>> {
    let own = format!("\\{}", task_name()?);
    let mut found = Vec::new();
    let mut folders = vec![folder(&connect()?, "\\")?];
    while let Some(f) = folders.pop() {
        let tasks = unsafe { f.GetTasks(TASK_ENUM_HIDDEN.0) }.ok();
        let count = tasks.as_ref().map_or(0, |c| unsafe { c.Count() }.unwrap_or(0));
        for i in 1..=count {
            let one = || -> Result<Option<Found>> {
                let t = unsafe { tasks.as_ref().unwrap().get_Item(&VARIANT::from(i)) }?;
                let path = String::from_utf16_lossy(&unsafe { t.Path() }?);
                if eq_ignore_case(&path, &own) {
                    return Ok(None);
                }
                let definition = unsafe { t.Definition() }?;
                let programs = action_programs(&definition)?;
                if !starts_w10wheel_only(&programs) {
                    return Ok(None);
                }
                Ok(
                    sign_in_scope(&definition)?.map(|scope| Found::ScheduledTask {
                        path,
                        command: programs
                            .iter()
                            .flatten()
                            .map(|(p, a)| command_line(p, a))
                            .collect::<Vec<_>>()
                            .join(", "),
                        all_users: scope == SignInScope::AllUsers,
                    }),
                )
            };
            if let Ok(Some(f)) = one() {
                found.push(f);
            }
        }
        // One that cannot be read is skipped, not the others
        let subfolders: Vec<ITaskFolder> = unsafe { f.GetFolders(0) }
            .and_then(|c| {
                let count = unsafe { c.Count() }?;
                Ok((1..=count)
                    .filter_map(|i| unsafe { c.get_Item(&VARIANT::from(i)) }.ok())
                    .collect())
            })
            .unwrap_or_default();
        // In their order (a stack)
        folders.extend(subfolders.into_iter().rev());
    }
    Ok(found)
}

fn startup_folder(all_users: bool) -> Option<String> {
    known_folder(if all_users { &FOLDERID_CommonStartup } else { &FOLDERID_Startup })
}

/// Whether this program (exe) is in Program Files (or in that of the 32-bit programs), where only
/// the administrators can change it as Windows sets it: the note that recommends such a folder is
/// not needed then. Told by its path only, not by the permissions (the note is only a
/// recommendation).
pub fn is_in_program_files(exe: &str) -> bool {
    let Ok(path) = std::path::absolute(exe) else {
        return false;
    };
    let path: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86]
        .into_iter()
        .filter_map(known_folder)
        .any(|folder| {
            let prefix: Vec<u16> = format!(r"{}\", folder.trim_end_matches('\\'))
                .encode_utf16()
                .collect();
            path.len() > prefix.len() && eq_ignore_case_wide(&path[..prefix.len()], &prefix)
        })
}

fn known_folder(id: &GUID) -> Option<String> {
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    let text = String::from_utf16_lossy(unsafe { path.as_wide() });
    unsafe { CoTaskMemFree(Some(path.0.cast_const().cast())) };
    Some(text)
}

/// The target of a shortcut (none: None) and its arguments, on a thread with COM
pub fn shortcut_target(file: &Path) -> Option<(String, String)> {
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file = windows::core::HSTRING::from(file);
    unsafe { link.cast::<IPersistFile>().ok()?.Load(&file, STGM_READ) }.ok()?;
    // Long paths too
    let mut buf = vec![0u16; 32768];
    unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0) }.ok()?;
    let target = from_wide_z(&buf);
    if target.is_empty() {
        return None;
    }
    // Not the target, if nothing is written
    buf[0] = 0;
    let args = match unsafe { link.GetArguments(&mut buf) } {
        Ok(()) => from_wide_z(&buf),
        Err(_) => String::new(),
    };
    Some((target, args))
}

fn from_wide_z(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// The shortcuts of the Startup folders (this user's and all users') that start W10Wheel (not a
/// command: is_command_arguments)
fn find_shortcuts() -> Vec<Found> {
    let mut found = Vec::new();
    for all_users in [false, true] {
        let Some(dir) = startup_folder(all_users) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                continue;
            }
            let file = path.to_string_lossy().into_owned();
            if let Some((program, args)) = shortcut_target(&path)
                && is_w10wheel_program(&program)
                && !is_command_arguments(&args)
            {
                found.push(Found::Shortcut {
                    target: command_line(&program, &args),
                    file,
                    all_users,
                });
            }
        }
    }
    found
}

/// The Run key of HKLM (all_users) or HKCU, of the 32-bit programs (wow32) or not, to read it or
/// to delete its values (write)
fn open_run_key(all_users: bool, wow32: bool, write: bool) -> windows::core::Result<Key> {
    let mut options = if all_users {
        LOCAL_MACHINE.options()
    } else {
        CURRENT_USER.options()
    };
    if write {
        options.access(KEY_SET_VALUE);
    } else {
        options.read();
    }
    if all_users {
        if wow32 {
            options.wow64_32();
        } else {
            options.wow64_64();
        }
    }
    options.open(RUN_KEY)
}

/// The Run values of this user and of all users (also those of the 32-bit programs) that start
/// W10Wheel (not a command: is_command_arguments)
fn find_run_values() -> Vec<Found> {
    let mut found = Vec::new();
    for (all_users, wow32) in [(false, false), (true, false), (true, true)] {
        let Ok(key) = open_run_key(all_users, wow32, false) else {
            continue;
        };
        let Ok(values) = key.values() else {
            continue;
        };
        for (name, value) in values {
            // Only a text (REG_SZ, or REG_EXPAND_SZ expanded)
            let ty = value.ty();
            let Ok(command) = String::try_from(value) else {
                continue;
            };
            let command = if ty == Type::ExpandString { expand(&command) } else { command };
            // Only those that name W10Wheel: the program of the others is not searched (an
            // unquoted path is looked up part by part, maybe on a network share that does not
            // answer, keeping the dialog busy)
            if command.to_ascii_lowercase().contains("w10wheel")
                && command_parts(&command)
                    .is_some_and(|(p, a)| is_w10wheel_program(&p) && !is_command_arguments(&a))
            {
                found.push(Found::RunValue {
                    all_users,
                    wow32,
                    name,
                    command,
                });
            }
        }
    }
    found
}

/// The other auto starts of a W10Wheel.exe (the task of W10Wheel left out: it is replaced). Each
/// place that cannot be read is skipped. Reading all the tasks takes a second or so.
pub fn find_others() -> Vec<Found> {
    let _com = ComApartment::init();
    let mut found = find_tasks().unwrap_or_default();
    found.extend(find_shortcuts());
    found.extend(find_run_values());
    found
}

/// The message of an error of SHFileOperation (its code shown too). Some codes are its own, not
/// Win32 errors (the DE_ codes of the old shell, 0x71 to 0x88, 0xB7 and 0x402): read as Win32
/// errors, they would tell another error (e.g. 0x78, DE_ACCESSDENIEDSRC, is
/// ERROR_CALL_NOT_IMPLEMENTED). Those that can be of a deletion are told as their Win32 errors; the
/// others by their code only.
pub(crate) fn shell_error_message(code: u32) -> String {
    let win32 = match code {
        0x78 => Some(5),                 // DE_ACCESSDENIEDSRC: ERROR_ACCESS_DENIED
        0x79 | 0x81 | 0xB7 => Some(206), // DE_PATHTOODEEP, DE_FILENAMETOOLONG, DE_ERROR_MAX
        0x7C => Some(2),                 // DE_INVALIDFILES: ERROR_FILE_NOT_FOUND
        0x75 => Some(1223),              // DE_OPCANCELLED: ERROR_CANCELLED
        0x71..=0x88 | 0x402 => None,
        c => Some(c),
    };
    match win32 {
        Some(w) => format!("{} (0x{code:X})", system_message(w)),
        None => format!("SHFileOperation (0x{code:X})"),
    }
}

/// A shortcut moved to the Recycle Bin (it can be put back), without the dialogs of the shell, its
/// error dialog too: the error is told by W10Wheel (else told twice)
fn recycle(file: &str) -> Result<()> {
    let full = std::path::absolute(file)
        .map_or_else(|_| file.to_owned(), |p| p.to_string_lossy().into_owned());
    // A list of paths: ended by two nulls
    let from: Vec<u16> = full.encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(io::Error::other(shell_error_message(code as u32)).into());
    }
    // Aborted, it may return 0: the shortcut left, W10Wheel would be started twice
    if op.fAnyOperationsAborted != 0 || Path::new(file).exists() {
        return Err(io::Error::other(format!("{} (SHFileOperation)", system_message(1223))).into());
    }
    Ok(())
}

/// A shortcut is moved to the Recycle Bin (it can be put back); a task or a Run value is deleted.
/// Nothing if it is already gone (e.g. deleted by hand after it was found).
pub fn delete(found: &Found) -> Result<()> {
    match found {
        Found::ScheduledTask { path, .. } => {
            let _com = ComApartment::init();
            delete_task(&connect()?, path)
        }
        Found::Shortcut { file, .. } if !Path::new(file).exists() => Ok(()),
        Found::Shortcut { file, .. } => {
            let _com = ComApartment::init();
            recycle(file)
        }
        Found::RunValue {
            all_users,
            wow32,
            name,
            ..
        } => {
            let result = open_run_key(*all_users, *wow32, true).and_then(|key| key.remove_value(name));
            match result.map_err(Error::from) {
                Err(e) if !is_not_found(&e) => Err(e),
                _ => Ok(()),
            }
        }
    }
}

// The commands of the other auto starts, and the definition of the task (made in memory, not
// registered). Nothing is registered nor deleted (that needs W10Wheel running as administrator and
// changes Task Scheduler): checked by hand.
#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Tools\W10Wheel.exe";

    fn system_dir() -> String {
        format!(r"{}\System32", std::env::var("SystemRoot").unwrap())
    }

    fn is_w10wheel_command(command: &str) -> bool {
        command_parts(command).is_some_and(|(p, _)| is_w10wheel_program(&p))
    }

    fn command_program(command: &str) -> Option<String> {
        command_parts(command).map(|(p, _)| p)
    }

    #[test]
    fn a_program_of_a_w10wheel_exe_is_found() {
        for p in [
            r"C:\Tools\W10Wheel.exe",
            r#""C:\Program Files\W10Wheel\W10Wheel.exe""#,
            r"C:\Tools\w10wheel.EXE",
            "W10Wheel.exe",
            "C:/Tools/W10Wheel.exe",
        ] {
            assert!(is_w10wheel_program(p), "{p}");
        }
        for p in [
            r"C:\Tools\MyW10Wheel.exe",
            r"C:\Tools\W10Wheel.exe.bak",
            r"C:\Tools\W10Wheel.jar",
            r"C:\W10Wheel.exe\other.exe",
            "",
        ] {
            assert!(!is_w10wheel_program(p), "{p}");
        }
    }

    #[test]
    fn a_quoted_command_line_is_read_without_the_file() {
        assert!(is_w10wheel_command(
            r#""C:\Program Files\W10Wheel\W10Wheel.exe""#
        ));
        assert!(is_w10wheel_command(
            r#""C:\Program Files\W10Wheel\W10Wheel.exe" Left"#
        ));
        // ".exe" added, as Windows does
        assert!(is_w10wheel_command(
            r#""C:\Program Files\W10Wheel\W10Wheel" Left"#
        ));
        assert_eq!(
            command_parts(r#""C:\Program Files\W10Wheel\W10Wheel.exe"  --sendPause true"#),
            Some((
                r"C:\Program Files\W10Wheel\W10Wheel.exe".to_owned(),
                "--sendPause true".to_owned()
            ))
        );
        assert_eq!(
            command_parts(r#""C:\Tools\W10Wheel.exe""#),
            Some((EXE.to_owned(), String::new()))
        );
    }

    // An unquoted program is the file found as Windows finds it (a path with spaces may be unquoted)
    #[test]
    fn an_unquoted_command_line_is_read_up_to_its_file() {
        // A path with spaces
        let temp = tempfile::Builder::new().prefix("W10Wheel Tests ").tempdir().unwrap();
        let dir = temp.path();
        let exe = dir.join("W10Wheel.exe").to_string_lossy().into_owned();
        std::fs::write(&exe, b"").unwrap();
        let without_ext = dir.join("W10Wheel").to_string_lossy().into_owned();
        let found = [
            command_program(&exe),
            command_program(&format!("{exe} --sendExit")),
            command_program(&format!("{without_ext} Left")),
        ];
        let args = command_parts(&format!("{exe}  Left")).map(|(_, a)| a);
        for f in found {
            assert_eq!(f.as_deref(), Some(exe.as_str()));
        }
        assert_eq!(args.as_deref(), Some("Left"));
    }

    // A name alone is found in the folders of Windows, as Windows finds it
    #[test]
    fn a_w10wheel_exe_given_to_another_program_is_not() {
        for c in [
            r#"notepad.exe "C:\Tools\W10Wheel.exe""#,
            r"notepad C:\Tools\W10Wheel.exe",
            r#""C:\Tools\notepad.exe" C:\Tools\W10Wheel.exe"#,
            r"cmd /c echo C:\Tools\W10Wheel.exe",
        ] {
            assert!(!is_w10wheel_command(c), "{c}");
        }
        let (program, args) = command_parts("cmd /c echo").unwrap();
        assert!(
            eq_ignore_case(&program, &format!(r"{}\cmd.exe", system_dir())),
            "{program}"
        );
        assert_eq!(args, "/c echo");
    }

    // What it would run cannot be told (e.g. W10Wheel moved): it starts nothing, nothing is offered
    #[test]
    fn an_unquoted_program_not_found_is_none() {
        assert_eq!(command_parts(r"C:\No Such Folder\W10Wheel.exe Left"), None);
    }

    // A command to the W10Wheel running (or an unknown one): W10Wheel exits at once, not started
    // twice. Restarted as administrator: W10Wheel starts.
    #[test]
    fn arguments_that_make_w10wheel_exit_at_once_are_a_command() {
        for a in [
            "--sendPause true",
            "--sendExit",
            "  --sendReloadProp",
            r#""--sendInitState""#,
            r#"--sendLoadProp "My Game""#,
            "--unknown",
        ] {
            assert!(is_command_arguments(a), "{a}");
        }
        for a in [
            "",
            "Left",
            r#""My Properties""#,
            "--restartAdmin",
            "--restartAdmin --openSettings Left",
            r#""--restartAdmin" Left"#,
        ] {
            assert!(!is_command_arguments(a), "{a}");
        }
    }

    #[test]
    fn a_task_that_only_sends_commands_to_w10wheel_is_not_offered() {
        let a = |args: &str| Some((EXE.to_owned(), args.to_owned()));
        assert!(starts_w10wheel_only(&[a("")]));
        assert!(starts_w10wheel_only(&[a("Left")]));
        assert!(!starts_w10wheel_only(&[a("--sendPause true")]));
        assert!(!starts_w10wheel_only(&[
            a("--sendPause true"),
            a("--sendExit")
        ]));
        // One starts it: started twice
        assert!(starts_w10wheel_only(&[a("--sendExit"), a("")]));
        // Another program or an action that runs none (e.g. a message): not deleted with the task
        let notepad = Some((r"C:\Tools\notepad.exe".to_owned(), String::new()));
        assert!(!starts_w10wheel_only(&[a(""), notepad]));
        assert!(!starts_w10wheel_only(&[a(""), None]));
        assert!(!starts_w10wheel_only(&[]));
    }

    #[test]
    fn the_program_of_a_task_is_compared_as_a_full_path() {
        let exe = r"C:\Program Files\W10Wheel\W10Wheel.exe";
        assert!(is_same_program(
            r#""C:\Program Files\W10Wheel\W10Wheel.exe""#,
            exe
        ));
        assert!(is_same_program(
            r"c:\program files\w10wheel\w10wheel.exe",
            exe
        ));
        assert!(is_same_program(
            r"C:\Program Files\W10Wheel\..\W10Wheel\W10Wheel.exe",
            exe
        ));
        assert!(!is_same_program(EXE, exe));
        // With environment variables
        let local = expand(r"%LOCALAPPDATA%\W10Wheel\W10Wheel.exe");
        assert!(is_same_program(
            r"%LOCALAPPDATA%\W10Wheel\W10Wheel.exe",
            &local
        ));
    }

    // As Windows compares the names of files (two folders on NTFS), not as Unicode lowercase
    #[test]
    fn names_are_compared_as_windows_compares_them() {
        assert!(eq_ignore_case(
            r"C:\Tools\W10Wheel.exe",
            r"c:\tools\w10wheel.EXE"
        ));
        assert!(eq_ignore_case("\u{e9}t\u{e9}", "\u{c9}T\u{c9}"));
        // The Kelvin sign
        assert!("\u{212a}elvin".to_lowercase() == "kelvin");
        assert!(!eq_ignore_case("\u{212a}elvin", "Kelvin"));
        assert!(!eq_ignore_case("W10Wheel.exe", "W10Wheel.ex"));
        assert!(!is_same_program(
            "C:\\\u{212a}elvin\\W10Wheel.exe",
            r"C:\Kelvin\W10Wheel.exe"
        ));
    }

    #[test]
    fn the_task_is_named_with_the_sid_of_the_account() {
        let sid = user_sid().unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
        assert_eq!(task_name().unwrap(), format!("W10Wheel-{sid}"));
        assert!(is_current_user(sid));
        assert!(!is_current_user("S-1-5-18"));
        assert!(!short_user_name().is_empty());
    }

    #[test]
    fn the_locations_of_the_run_values_are_shown_as_in_the_registry_editor() {
        let found = Found::RunValue {
            all_users: true,
            wow32: true,
            name: "W10Wheel".to_owned(),
            command: "W10Wheel.exe".to_owned(),
        };
        assert_eq!(
            found.location(),
            r"HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run\W10Wheel"
        );
    }

    // Gone after it was found (e.g. deleted by hand while the confirmation was shown): nothing to do
    #[test]
    fn an_auto_start_already_gone_is_deleted_without_an_error() {
        let folder = format!("W10Wheel Tests {}", std::process::id());
        delete(&Found::ScheduledTask {
            path: format!(r"\{folder}\W10Wheel"),
            command: "W10Wheel.exe".to_owned(),
            all_users: false,
        })
        .unwrap();
        let file = std::env::temp_dir().join(&folder).join("W10Wheel.lnk");
        delete(&Found::Shortcut {
            file: file.to_string_lossy().into_owned(),
            target: "W10Wheel.exe".to_owned(),
            all_users: false,
        })
        .unwrap();
    }

    #[test]
    fn a_shortcut_is_read_to_its_target_and_arguments() {
        let _com = ComApartment::init();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("W10Wheel.lnk");
        let target = system_dir() + r"\cmd.exe";
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&windows::core::HSTRING::from(&target)).unwrap();
            link.SetArguments(&windows::core::HSTRING::from("--sendPause true")).unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(&windows::core::HSTRING::from(file.as_path()), true)
                .unwrap();
        }
        let (program, args) = shortcut_target(&file).unwrap();
        assert!(eq_ignore_case(&program, &target), "{program}");
        assert_eq!(args, "--sendPause true");
    }

    // The own codes of SHFileOperation are not read as the Win32 errors of the same numbers
    #[test]
    fn an_error_of_the_shell_is_told_as_what_it_is_with_its_code() {
        // DE_ACCESSDENIEDSRC: access denied, not ERROR_CALL_NOT_IMPLEMENTED (0x78)
        assert_eq!(
            shell_error_message(0x78),
            format!("{} (0x78)", system_message(5))
        );
        assert_eq!(
            shell_error_message(0x81),
            format!("{} (0x81)", system_message(206))
        );
        // An own code that is not of a deletion: by its code only
        assert_eq!(shell_error_message(0x7A), "SHFileOperation (0x7A)");
        assert_eq!(shell_error_message(0x402), "SHFileOperation (0x402)");
        // A Win32 error (e.g. ERROR_SHARING_VIOLATION)
        assert_eq!(
            shell_error_message(32),
            format!("{} (0x20)", system_message(32))
        );
        assert!(!system_message(5).is_empty());
    }

    #[test]
    fn the_boundaries_of_a_trigger_are_read_with_their_offset_or_in_the_local_time() {
        // 2026-12-05T00:00:00Z, in a local time of +09:00
        let now = OffsetDateTime::parse("2026-12-05T09:00:00+09:00", &Rfc3339).unwrap();
        assert!(is_active_between("", "", now));
        assert!(is_active_between(
            "2026-12-04T23:00:00Z",
            "2026-12-05T01:00:00Z",
            now
        ));
        assert!(!is_active_between("", "2026-12-05T09:00:00+09:00", now));
        assert!(is_active_between("", "2026-12-05T09:00:01+09:00", now));
        assert!(!is_active_between("2026-12-05T00:00:01Z", "", now));
        // In the local time
        assert!(!is_active_between("", "2026-12-05T09:00:00", now));
        assert!(is_active_between("", "2026-12-05T09:00:01", now));
        assert!(!is_active_between("2026-12-05T09:00:01", "", now));
        assert!(is_active_between("2026-12-05T09:00:00", "", now));
        // Not readable: not told as passed
        assert!(is_active_between("soon", "later", now));
    }

    // The definitions of tasks made in memory (not registered), from the definition of the task of
    // W10Wheel changed (its XML: change)
    struct Definitions {
        service: ITaskService,
        sid: &'static str,
    }

    impl Definitions {
        fn new() -> Self {
            Self {
                service: connect().unwrap(),
                sid: user_sid().unwrap(),
            }
        }

        fn of(&self, change: impl FnOnce(String) -> String) -> ITaskDefinition {
            let xml = change(task_xml(self.sid, EXE));
            let definition = unsafe { self.service.NewTask(0) }.unwrap();
            unsafe { definition.SetXmlText(&BSTR::from(xml)) }.unwrap();
            definition
        }

        fn scope(&self, change: impl FnOnce(String) -> String) -> Option<SignInScope> {
            sign_in_scope(&self.of(change)).unwrap()
        }

        fn status(&self, exe: &str, change: impl FnOnce(String) -> String) -> Status {
            status_of(true, &self.of(change), exe).unwrap()
        }

        /// The user of the logon trigger (before its Delay), and of the principal (before its
        /// LogonType)
        fn trigger_user(&self) -> String {
            format!("<UserId>{}</UserId>\n      <Delay>", self.sid)
        }

        fn principal_user(&self) -> String {
            format!("<UserId>{}</UserId>\n      <LogonType>", self.sid)
        }
    }

    fn unchanged(xml: String) -> String {
        xml
    }

    fn element(xml: &str, name: &str) -> String {
        let start = xml.find(&format!("<{name}>")).unwrap() + name.len() + 2;
        let end = xml[start..].find(&format!("</{name}>")).unwrap();
        xml[start..start + end].to_owned()
    }

    #[test]
    fn the_task_runs_the_program_as_administrator_at_sign_in_unlike_the_defaults() {
        let exe = r"C:\Program Files\W10Wheel & Co\W10Wheel.exe";
        let sid = "S-1-5-21-1-2-3-1001";
        let xml = task_xml(sid, exe);
        for (name, value) in [
            ("Delay", "PT10S"),
            ("RunLevel", "HighestAvailable"),
            ("LogonType", "InteractiveToken"),
            ("DisallowStartIfOnBatteries", "false"),
            ("StopIfGoingOnBatteries", "false"),
            ("ExecutionTimeLimit", "PT0S"),
            ("Priority", "4"),
            ("MultipleInstancesPolicy", "IgnoreNew"),
            (
                "Command",
                "\"C:\\Program Files\\W10Wheel &amp; Co\\W10Wheel.exe\"",
            ),
            ("WorkingDirectory", r"C:\Program Files\W10Wheel &amp; Co"),
        ] {
            assert_eq!(element(&xml, name), value, "{name}");
        }
        assert_eq!(xml.matches(&format!("<UserId>{sid}</UserId>")).count(), 2);
        // No arguments: the Default properties
        assert!(!xml.contains("<Arguments>"));

        // As Task Scheduler reads it
        let _com = ComApartment::init();
        let definitions = Definitions::new();
        let definition = definitions.of(|_| task_xml(definitions.sid, exe));
        assert_eq!(
            action_programs(&definition).unwrap(),
            [Some((format!("\"{exe}\""), String::new()))]
        );
        assert_eq!(
            status_of(true, &definition, exe).unwrap(),
            Status::Registered
        );
    }

    #[test]
    fn the_tasks_started_at_the_sign_in_of_this_user_are_offered() {
        let _com = ComApartment::init();
        let d = Definitions::new();
        assert_eq!(d.scope(unchanged), Some(SignInScope::ThisUser));
        // At the sign-in of any user, as this user
        assert_eq!(
            d.scope(|x| x.replace(&d.trigger_user(), "<Delay>")),
            Some(SignInScope::ThisUser)
        );
        // Disabled: it would start W10Wheel twice once enabled again
        assert_eq!(
            d.scope(|x| x.replacen("<Enabled>true</Enabled>", "<Enabled>false</Enabled>", 1)),
            Some(SignInScope::ThisUser)
        );
        assert_eq!(
            d.scope(|x| x.replace(
                "<Enabled>true</Enabled>\n    <Hidden>",
                "<Enabled>false</Enabled>\n    <Hidden>"
            )),
            Some(SignInScope::ThisUser)
        );
    }

    #[test]
    fn the_tasks_started_at_other_times_or_of_another_user_are_not() {
        let _com = ComApartment::init();
        let d = Definitions::new();
        assert_eq!(
            d.scope(|x| x.replace(
                "</LogonTrigger>",
                "</LogonTrigger>\n    <TimeTrigger><StartBoundary>2026-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger>"
            )),
            None
        );
        assert_eq!(
            d.scope(|x| x.replace(
                &d.trigger_user(),
                "<UserId>S-1-5-18</UserId>\n      <Delay>"
            )),
            None
        );
        assert_eq!(
            d.scope(|x| x.replace(
                &d.principal_user(),
                "<UserId>S-1-5-18</UserId>\n      <LogonType>"
            )),
            None
        );
    }

    #[test]
    fn the_tasks_run_as_a_group_of_this_user_are_offered() {
        let _com = ComApartment::init();
        let d = Definitions::new();
        // Run as a group (as the user who signs in) instead of this user
        let as_group = |group: &str, any_user: bool| {
            let principal = format!("{}InteractiveToken</LogonType>", d.principal_user());
            let group = format!("<GroupId>{group}</GroupId>");
            let trigger = d.trigger_user();
            move |x: String| {
                let x = x.replace(&principal, &group);
                if any_user {
                    x.replace(&trigger, "<Delay>")
                } else {
                    x
                }
            }
        };
        // Users (S-1-5-32-545): this user is in it
        assert_eq!(
            d.scope(as_group("S-1-5-32-545", true)),
            Some(SignInScope::AllUsers)
        );
        assert_eq!(
            d.scope(as_group("S-1-5-32-545", false)),
            Some(SignInScope::ThisUser)
        );
        // A group of another domain: this user is not in it
        assert_eq!(d.scope(as_group("S-1-5-21-1-2-3-513", true)), None);
    }

    fn with_arguments(args: &str) -> impl FnOnce(String) -> String {
        let arguments = format!("</Command>\n      <Arguments>{args}</Arguments>");
        move |x| x.replace("</Command>", &arguments)
    }

    fn with_command(path: &str) -> impl FnOnce(String) -> String {
        let command = format!("<Command>{path}</Command>");
        move |x| x.replace(&format!("<Command>\"{EXE}\"</Command>"), &command)
    }

    #[test]
    fn the_task_of_w10wheel_is_registered_for_this_program() {
        let _com = ComApartment::init();
        let d = Definitions::new();
        assert_eq!(d.status(EXE, unchanged), Status::Registered);
        assert_eq!(d.status(EXE, with_arguments("Left")), Status::Registered);
        assert_eq!(
            d.status(EXE, |x| x.replacen(
                "<Enabled>true</Enabled>",
                "<Enabled>false</Enabled>",
                1
            )),
            Status::Disabled
        );
        assert_eq!(
            d.status(r"C:\Other\W10Wheel.exe", unchanged),
            Status::OtherW10Wheel(EXE.to_owned())
        );
    }

    // Registered for another W10Wheel.exe (e.g. the Java version): replaced by Register. Changed to
    // run another program, none or more than one (e.g. in Task Scheduler): repaired by Register,
    // not said to be of another W10Wheel.exe (who registered it cannot be told)
    #[test]
    fn only_a_task_running_another_w10wheel_exe_alone_is_for_another_w10wheel() {
        let _com = ComApartment::init();
        let d = Definitions::new();
        let other = r"C:\Other\W10Wheel.exe";
        assert_eq!(
            d.status(EXE, with_command(&format!("\"{other}\""))),
            Status::OtherW10Wheel(other.to_owned())
        );
        assert_eq!(
            d.status(EXE, |x| with_arguments("--sendPause true")(with_command(
                other
            )(x))),
            Status::OtherW10Wheel(other.to_owned())
        );
        assert_eq!(
            d.status(EXE, with_command(r"C:\Windows\notepad.exe")),
            Status::Changed
        );
        // No program: a message instead (a task cannot be without an action)
        assert_eq!(
            d.status(EXE, |x| {
                let start = x.find("<Exec>").unwrap();
                let end = x.find("</Exec>").unwrap() + "</Exec>".len();
                format!(
                    "{}<ShowMessage><Title>W10Wheel</Title><Body>Hello</Body></ShowMessage>{}",
                    &x[..start],
                    &x[end..]
                )
            }),
            Status::Changed
        );
        for path in [r"C:\Windows\notepad.exe", other] {
            let twice = format!("</Exec>\n    <Exec><Command>{path}</Command></Exec>");
            assert_eq!(
                d.status(EXE, |x| x.replace("</Exec>", &twice)),
                Status::Changed
            );
        }
    }

    // Changed so that it does not start W10Wheel as administrator when this user signs in (e.g. in
    // Task Scheduler): Register repairs it
    #[test]
    fn the_task_of_w10wheel_changed_in_how_it_starts_w10wheel_is_not_registered() {
        let _com = ComApartment::init();
        let d = Definitions::new();
        let with_boundary = |name: &str, value: &str| {
            let b = format!("<LogonTrigger>\n      <{name}>{value}</{name}>\n      <Enabled>");
            move |x: String| x.replace("<LogonTrigger>\n      <Enabled>", &b)
        };
        // To a command (W10Wheel is not started); as administrator again: it starts
        assert_eq!(
            d.status(EXE, with_arguments("--sendPause true")),
            Status::Changed
        );
        assert_eq!(
            d.status(EXE, with_arguments("--restartAdmin")),
            Status::Registered
        );
        // Not as administrator
        assert_eq!(
            d.status(EXE, |x| x.replace("HighestAvailable", "LeastPrivilege")),
            Status::Changed
        );
        // As another user, or without the desktop of the user (whether signed in or not)
        assert_eq!(
            d.status(EXE, |x| x.replace(
                &d.principal_user(),
                "<UserId>S-1-5-18</UserId>\n      <LogonType>"
            )),
            Status::Changed
        );
        assert_eq!(
            d.status(EXE, |x| x.replace("InteractiveToken", "S4U")),
            Status::Changed
        );
        // At the sign-in of another user only
        assert_eq!(
            d.status(EXE, |x| x.replace(
                &d.trigger_user(),
                "<UserId>S-1-5-18</UserId>\n      <Delay>"
            )),
            Status::Changed
        );
        // Its trigger expired, or not active yet
        assert_eq!(
            d.status(EXE, with_boundary("EndBoundary", "2000-01-01T00:00:00")),
            Status::Changed
        );
        assert_eq!(
            d.status(EXE, with_boundary("StartBoundary", "2999-01-01T00:00:00")),
            Status::Changed
        );

        // It still starts W10Wheel as administrator at sign-in: the user's choice, kept
        assert_eq!(
            d.status(EXE, with_boundary("EndBoundary", "2999-01-01T00:00:00")),
            Status::Registered
        );
        assert_eq!(
            d.status(EXE, with_boundary("StartBoundary", "2000-01-01T00:00:00")),
            Status::Registered
        );
        assert_eq!(
            d.status(EXE, |x| x.replace("PT10S", "PT1M")),
            Status::Registered
        );
        assert_eq!(
            d.status(EXE, |x| x.replace(
                "<DisallowStartIfOnBatteries>false",
                "<DisallowStartIfOnBatteries>true"
            )),
            Status::Registered
        );
    }

    // Only read: the state of the task and the other auto starts of this computer, whatever they
    // are. Not as administrator, the task of W10Wheel may not be readable (W10Wheel does not read
    // it then).
    #[test]
    fn task_scheduler_and_the_other_places_can_be_read() {
        if let Err(e) = get_status(EXE) {
            assert!(!error_message(&e).is_empty());
        }
        find_others();
    }

    // By the path only (the program need not exist): in Program Files or in that of the 32-bit
    // programs, also in a folder of theirs, whatever the case; not in a folder whose name only
    // starts the same, nor out of it with ".."
    #[test]
    fn a_program_in_program_files_is_told() {
        let program_files = known_folder(&FOLDERID_ProgramFiles).unwrap();
        let x86 = known_folder(&FOLDERID_ProgramFilesX86).unwrap();
        assert!(is_in_program_files(&format!(r"{program_files}\W10Wheel\W10Wheel.exe")));
        assert!(is_in_program_files(&format!(r"{program_files}\W10Wheel.exe")));
        assert!(is_in_program_files(&format!(r"{x86}\W10Wheel\W10Wheel.exe")));
        assert!(is_in_program_files(
            &format!(r"{program_files}\W10Wheel\W10Wheel.exe").to_uppercase()
        ));
        assert!(!is_in_program_files(&format!(r"{program_files}X\W10Wheel\W10Wheel.exe")));
        assert!(!is_in_program_files(&format!(r"{program_files}\..\Tools\W10Wheel.exe")));
        assert!(!is_in_program_files(EXE));
        assert!(!is_in_program_files(&std::env::temp_dir().join("W10Wheel.exe").to_string_lossy()));
    }
}

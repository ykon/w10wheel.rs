/// The argument of the instance started again as administrator: it starts W10Wheel, unlike the
/// other arguments starting with -- (autostart::is_command_arguments)
pub const RESTART_ADMIN_ARG: &str = "--restartAdmin";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IpcCommand {
    SendExit,
    SendPause(bool),
    /// --sendPause toggle
    SendPauseToggle,
    SendReloadProp,
    SendInitState,
}

/// The dialog opened again once running, after a restart as administrator from it
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OpenDialog {
    #[default]
    None,
    /// --openSettings
    Settings,
    /// --openRemapping: the dialog of the devices, on that tab (as .NET, Ctx.OPEN_REMAP_ARG)
    Remapping,
}

impl OpenDialog {
    const fn arg(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Settings => Some("--openSettings"),
            Self::Remapping => Some("--openRemapping"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub profile: Option<String>,
    pub wait_for_lock: bool,
    pub open: OpenDialog,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliAction {
    Run(LaunchOptions),
    Command(IpcCommand),
    /// --sendLoadProp: switch to the properties of a name
    LoadProp(String),
    /// --sendLoadProp without a name: not taken for Default (an argument forgotten would not be
    /// noticed)
    MissingProfileName,
    UnknownCommand(String),
    InvalidArg { command: String, value: String },
}

pub fn parse_args<I, S>(args: I) -> CliAction
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args: Vec<String> = args.into_iter().map(Into::into).collect();
    let Some(first) = args.first() else {
        return CliAction::Run(LaunchOptions::default());
    };

    match first.as_str() {
        "--sendExit" => CliAction::Command(IpcCommand::SendExit),
        "--sendPause" => match args.get(1) {
            None => CliAction::Command(IpcCommand::SendPause(true)),
            Some(value) if value.eq_ignore_ascii_case("true") => {
                CliAction::Command(IpcCommand::SendPause(true))
            }
            Some(value) if value.eq_ignore_ascii_case("false") => {
                CliAction::Command(IpcCommand::SendPause(false))
            }
            Some(value) if value.eq_ignore_ascii_case("toggle") => {
                CliAction::Command(IpcCommand::SendPauseToggle)
            }
            Some(value) => CliAction::InvalidArg {
                command: first.clone(),
                value: value.clone(),
            },
        },
        "--sendReloadProp" => CliAction::Command(IpcCommand::SendReloadProp),
        "--sendInitState" => CliAction::Command(IpcCommand::SendInitState),
        "--sendLoadProp" => match args.get(1) {
            Some(name) if !name.trim().is_empty() => CliAction::LoadProp(name.clone()),
            _ => CliAction::MissingProfileName,
        },
        RESTART_ADMIN_ARG => {
            let rest = &args[1..];
            let (open, remaining) = match rest.first().map(String::as_str) {
                Some("--openSettings") => (OpenDialog::Settings, &rest[1..]),
                Some("--openRemapping") => (OpenDialog::Remapping, &rest[1..]),
                _ => (OpenDialog::None, rest),
            };
            CliAction::Run(LaunchOptions {
                profile: remaining.first().cloned(),
                wait_for_lock: true,
                open,
            })
        }
        arg if arg.starts_with("--") => CliAction::UnknownCommand(first.clone()),
        _ => CliAction::Run(LaunchOptions {
            profile: Some(first.clone()),
            wait_for_lock: false,
            open: OpenDialog::None,
        }),
    }
}

pub fn build_restart_admin_args(profile: Option<&str>, open: OpenDialog) -> String {
    let mut args = String::from(RESTART_ADMIN_ARG);
    if let Some(arg) = open.arg() {
        args.push(' ');
        args.push_str(arg);
    }
    if let Some(name) = profile
        && !name.is_empty()
        && name != "Default"
    {
        args.push_str(" \"");
        args.push_str(name);
        args.push('"');
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_ipc_commands_restart_flags_and_profile_names() {
        assert_eq!(
            parse_args(Vec::<String>::new()),
            CliAction::Run(LaunchOptions::default())
        );
        assert_eq!(
            parse_args(["--sendExit"]),
            CliAction::Command(IpcCommand::SendExit)
        );
        assert_eq!(
            parse_args(["--sendPause"]),
            CliAction::Command(IpcCommand::SendPause(true))
        );
        assert_eq!(
            parse_args(["--sendPause", "True"]),
            CliAction::Command(IpcCommand::SendPause(true))
        );
        assert_eq!(
            parse_args(["--sendPause", "FALSE"]),
            CliAction::Command(IpcCommand::SendPause(false))
        );
        for toggle in ["toggle", "Toggle"] {
            assert_eq!(
                parse_args(["--sendPause", toggle]),
                CliAction::Command(IpcCommand::SendPauseToggle)
            );
        }
        assert_eq!(
            parse_args(["--sendPause", "nope"]),
            CliAction::InvalidArg {
                command: "--sendPause".into(),
                value: "nope".into(),
            }
        );
        assert_eq!(
            parse_args(["--sendReloadProp"]),
            CliAction::Command(IpcCommand::SendReloadProp)
        );
        assert_eq!(
            parse_args(["--sendInitState"]),
            CliAction::Command(IpcCommand::SendInitState)
        );
        assert_eq!(parse_args(["--sendLoadProp", "My Game"]), CliAction::LoadProp("My Game".into()));
        // As the other commands, what follows is ignored
        assert_eq!(parse_args(["--sendLoadProp", "My", "Game"]), CliAction::LoadProp("My".into()));
        assert_eq!(parse_args(["--sendLoadProp"]), CliAction::MissingProfileName);
        for blank in ["", " ", "\u{3000}"] {
            assert_eq!(parse_args(["--sendLoadProp", blank]), CliAction::MissingProfileName);
        }
        // Replaced by --sendPause
        assert_eq!(
            parse_args(["--sendPassMode"]),
            CliAction::UnknownCommand("--sendPassMode".into())
        );
        assert_eq!(
            parse_args(["--unknown"]),
            CliAction::UnknownCommand("--unknown".into())
        );
        assert_eq!(
            parse_args(["Gaming"]),
            CliAction::Run(LaunchOptions {
                profile: Some("Gaming".into()),
                wait_for_lock: false,
                open: OpenDialog::None,
            })
        );
        assert_eq!(
            parse_args(["--restartAdmin"]),
            CliAction::Run(LaunchOptions {
                profile: None,
                wait_for_lock: true,
                open: OpenDialog::None,
            })
        );
        assert_eq!(
            parse_args(["--restartAdmin", "--openSettings"]),
            CliAction::Run(LaunchOptions {
                profile: None,
                wait_for_lock: true,
                open: OpenDialog::Settings,
            })
        );
        assert_eq!(
            parse_args(["--restartAdmin", "--openSettings", "Work"]),
            CliAction::Run(LaunchOptions {
                profile: Some("Work".into()),
                wait_for_lock: true,
                open: OpenDialog::Settings,
            })
        );
        assert_eq!(
            parse_args(["--restartAdmin", "--openRemapping", "Work"]),
            CliAction::Run(LaunchOptions {
                profile: Some("Work".into()),
                wait_for_lock: true,
                open: OpenDialog::Remapping,
            })
        );
    }

    #[test]
    fn builds_restart_admin_arguments_preserving_profile_and_open_settings() {
        assert_eq!(build_restart_admin_args(None, OpenDialog::None), "--restartAdmin");
        assert_eq!(
            build_restart_admin_args(Some("Default"), OpenDialog::None),
            "--restartAdmin"
        );
        assert_eq!(
            build_restart_admin_args(Some(""), OpenDialog::Settings),
            "--restartAdmin --openSettings"
        );
        assert_eq!(
            build_restart_admin_args(Some("Gaming"), OpenDialog::None),
            "--restartAdmin \"Gaming\""
        );
        assert_eq!(
            build_restart_admin_args(Some("My Profile"), OpenDialog::Settings),
            "--restartAdmin --openSettings \"My Profile\""
        );
        assert_eq!(
            build_restart_admin_args(Some("Work"), OpenDialog::Remapping),
            "--restartAdmin --openRemapping \"Work\""
        );
    }
}

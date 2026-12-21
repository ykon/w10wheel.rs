use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let assets = [
        "assets/W10Wheel.rc",
        "assets/AppIcon.ico",
        "assets/TrayIcon-Run.ico",
        "assets/TrayIcon-Stop.ico",
    ];
    for asset in assets {
        println!("cargo:rerun-if-changed={asset}");
    }
    // The version is that of Cargo.toml
    println!("cargo:rerun-if-changed=Cargo.toml");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let assets_dir = manifest_dir.join("assets");

    // The version of Cargo.toml, the one source of the version: the version information of the
    // exe and About (env!("CARGO_PKG_VERSION")). The manifest is GPUI's (gpui-pre embeds it: DPI
    // awareness per monitor, asInvoker, Common Controls 6): a second one does not link.
    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let numbers = version_numbers(&version);
    let version4 = numbers.map(|n| n.to_string()).join(".");
    let version_commas = numbers.map(|n| n.to_string()).join(",");
    // The E2E test build (--features e2e, never a release) told by its product version, which
    // build/package.ps1 then refuses: not the version of Cargo.toml (e.g. one built with
    // --all-features, then packaged with -SkipBuild)
    let product_version = if env::var_os("CARGO_FEATURE_E2E").is_some() {
        format!("{version}-e2e")
    } else {
        version.clone()
    };
    // VS_FF_DEBUG in a debug build
    let file_flags = if env::var("PROFILE").as_deref() == Ok("debug") {
        "0x1L"
    } else {
        "0x0L"
    };

    let rc_path = out_dir.join("W10Wheel.rc");
    let rc = read_template(&assets_dir.join("W10Wheel.rc"))
        .replace("@APP_ICON@", &rc_path_literal(&assets_dir.join("AppIcon.ico")))
        .replace("@TRAY_RUN_ICON@", &rc_path_literal(&assets_dir.join("TrayIcon-Run.ico")))
        .replace("@TRAY_STOP_ICON@", &rc_path_literal(&assets_dir.join("TrayIcon-Stop.ico")))
        .replace("@VERSION_COMMAS@", &version_commas)
        .replace("@VERSION4@", &version4)
        .replace("@VERSION@", &product_version)
        .replace("@FILE_FLAGS@", file_flags);
    // UTF-16LE with a BOM: the paths may have any characters
    let mut rc_bytes = vec![0xFF, 0xFE];
    for unit in rc.encode_utf16() {
        rc_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(&rc_path, rc_bytes).expect("failed to write the resource script");

    embed_resource::compile_for(&rc_path, ["W10Wheel"], embed_resource::NONE)
        .manifest_required()
        .expect("failed to compile the resources with rc.exe");
}

/// major.minor.patch of a Cargo version, then 0: the four numbers of a Windows version (a
/// pre-release or build part, e.g. "-beta.1", is not in them)
fn version_numbers(version: &str) -> [u16; 4] {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut numbers = [0u16; 4];
    for (slot, part) in numbers.iter_mut().zip(core.split('.')) {
        *slot = part
            .parse()
            .unwrap_or_else(|_| panic!("version {version}: {part} is not a number up to 65535"));
    }
    numbers
}

fn read_template(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// A path as a string of an .rc file (its backslashes escaped)
fn rc_path_literal(path: &Path) -> String {
    path.display().to_string().replace('\\', "\\\\")
}

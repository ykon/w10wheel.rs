# Development

How to build, test and release W10Wheel.rs. For using it, see the [README](README.md).

## Requirements

- Windows 10 / 11 (x64)
- [Rust](https://rustup.rs/) (stable, the MSVC toolchain)
- The Windows SDK, for `rc.exe`
- PowerShell 7 (`pwsh`), for the scripts
- For packaging only:
  - [cargo-about](https://github.com/EmbarkStudios/cargo-about) (`cargo install cargo-about --locked --features cli`)
  - [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`), for the installer
- For the [E2E tests](#e2e-tests) only:
  - [.NET 11 SDK](https://dotnet.microsoft.com/download/dotnet/11.0), to build the test agent
  - Windows Sandbox with `wsb.exe` (Windows 11 24H2 or later)

## Source

W10Wheel.rs is written in Rust with GPUI ([GPUI Kit](https://github.com/longbridge/gpui-kit) for the dialogs, [gpui-tray](https://github.com/domenkozar/gpui-tray) for the tray icon) and calls Windows through [windows-rs](https://github.com/microsoft/windows-rs).

| Folder | |
|---|---|
| `src/` | The program, with its unit tests |
| `src/gui/` | The dialogs |
| `tests/settings-samples/` | The samples of the settings file for the tests, shared with the Java and .NET versions |
| `assets/` | The icons and the resource script |
| `build/` | The packaging script, the installer (Inno Setup) and the template of `Library.txt` |
| `dist/release-notes/` | The release notes of each version |
| `target/` | The output of cargo (not in Git) |
| `artifacts/` | The output of the packaging script (not in Git) |

W10Wheel also has a [Java version](https://github.com/ykon/w10wheel) and a [.NET version](https://github.com/ykon/w10wheel.net). They share the settings file (`.W10Wheel.json`; its samples in `tests/settings-samples/` are the same in the three repositories), the commands (`--sendPause` and so on), the lock file that prevents a second instance, and the name of the auto start task, so changes to any of these must be made in all three.

How the code is organized:

- `src/lib.rs` is the library: the hooks, the triggers, the scrolling and the settings file (`src/settings.rs`). `src/main.rs` is the executable built on it, with the tray icon (`src/app.rs`) and the dialogs (`src/gui/`).
- The main thread manages the tray icon and the dialogs. The hook thread (`src/lib.rs`) owns the hooks and updates the state of the triggers. The sender thread (`src/sender.rs`) sends the simulated input.
- The triggers call Windows through `TriggerHost` (`src/trigger.rs`), which the tests replace.

## Build

```powershell
cargo build --release --locked
```

This writes `target/release/W10Wheel.exe`. The C runtime is statically linked and the icons are embedded, so it runs on its own.

Only one W10Wheel can run at a time, so exit the running one before starting the new build.

## Test

```powershell
cargo test --locked
```

The tests send no input and do not move the cursor. Any files they write go into folders of their own in the temp folder.

### E2E tests

The E2E tests are in the repository of the .NET version, which must be next to this one (`../w10wheel.net`). They run W10Wheel in Windows Sandbox, where a test agent moves the mouse and clicks:

```powershell
pwsh ../w10wheel.net/E2E/Run-E2E.ps1 -Versions rust
```

See its [DEVELOPMENT.md](https://github.com/ykon/w10wheel.net/blob/master/DEVELOPMENT.md#e2e-tests) for the details. CI does not run these tests: run them before a release.

## Package

```powershell
pwsh build/package.ps1
```

This writes the distribution files to `artifacts/`:

- `W10Wheel.rs-<version>.zip`
- `W10Wheel.rs-<version>-setup.exe`

Without Inno Setup 6, only the zip is made. cargo-about writes `Library.txt`, the licenses of the crates in `W10Wheel.exe`. It fails if a crate has a license that is not in `about.toml`: check the license, then add it there.

## Icons

The icons are those of the .NET version, drawn by its [build/IconGen](https://github.com/ykon/w10wheel.net/tree/master/build/IconGen).

## Documents

- `README.md` is the documentation for users. It describes the latest release: how to get W10Wheel, and what differs from the .NET version.
- `README.ja.md` is its translation, with the same sections in the same order. Update both together.
- How to use W10Wheel is only in the [README of the .NET version](https://github.com/ykon/w10wheel.net/blob/master/README.md). If this version works differently from what is described there, list it under "Differences from the .NET version", and remove it once they work the same.
- W10Wheel opens these two files on GitHub from its About page (`locale::readme_url`), so do not rename them.
- The master branch is what users read, so push documentation of new features together with their release.

## Release

1. Update the version in `Cargo.toml`, and build once without `--locked` to update `Cargo.lock`.
2. Write the release notes in `dist/release-notes/vX.Y.Z.md` (the build of a tag fails without them), and update `README.md` and `README.ja.md` if needed.
3. Run the [E2E tests](#e2e-tests).
4. Commit to `master` and push it: `git push origin master`.
5. Push a tag that matches the version: `git tag vX.Y.Z` and `git push origin vX.Y.Z`.
6. GitHub Actions runs the tests, builds the zip and the installer, and creates a draft release with them and the release notes. Review the draft on GitHub and publish it.

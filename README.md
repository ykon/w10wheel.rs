# W10Wheel.rs

W10Wheel.rs is the Mouse Wheel Simulator for Windows 10 / 11, the Rust version of W10Wheel ([Java](https://github.com/ykon/w10wheel) and [.NET](https://github.com/ykon/w10wheel.net) versions): the same features as their 2.10.0 and the button remapping of the .NET version 2.11.0, sharing their settings files.

## Supported

Windows 10 / Windows 11 (x64). A single `W10Wheel.exe`: no runtime to install.

### Scroll inactive windows

Enable the Windows option to scroll inactive windows when hovering over them.
- Windows 11: Settings > Bluetooth & devices > Mouse > "Scroll inactive windows when hovering over them"
- Windows 10: Settings > Devices > Mouse > "Scroll inactive windows when I hover over them"

## Download

Download one of these from [Releases](https://github.com/ykon/w10wheel.rs/releases):
- `W10Wheel.rs-<version>-setup.exe`: the installer
- `W10Wheel.rs-<version>.zip`: the zip

### Installer

Run `setup.exe`: W10Wheel.rs is installed in Program Files and added to the Start menu (administrator rights required).
To update, run the new `setup.exe` (a running W10Wheel, the zip too, is closed).
If you registered the auto start from the zip, run the installed W10Wheel as administrator and turn the auto start on in the General page of the settings (the old registration is replaced).
Uninstall it from Settings > Apps; the auto start registered by W10Wheel is removed too.
Your settings files (`.W10Wheel.properties` etc.) stay in your user folder. To remove them, open `%USERPROFILE%` in File Explorer after uninstalling and delete the `.W10Wheel.*` files.

### Zip

Extract it to any folder and run `W10Wheel.exe`.

### SmartScreen

`W10Wheel.exe` and `setup.exe` are not code-signed, so Windows SmartScreen may show "Windows protected your PC" when you run it for the first time.
If you downloaded it from the Releases page above, click "More info" and then "Run anyway".
In Microsoft Edge, the download of `setup.exe` may be blocked as "not commonly downloaded": click it in the downloads list, then the arrow next to "Delete", and choose "Keep anyway" (the zip is not blocked this way).

## Usage

Right-click the tray icon and choose Settings... to open the settings dialog: a change is applied and saved at once. Double-click the tray icon (or choose Pause) to pause W10Wheel.

Choose Remap Settings... to replace mouse buttons with other buttons (as administrator only): the changes are saved and applied when you click Apply.

The settings files (`.W10Wheel*.properties`, `.W10Wheel*.exclusions` and `.W10Wheel*.hscroll` in your user folder) are shared with the Java and .NET versions, and `.W10Wheel.remap` with the .NET version. Only one W10Wheel runs at a time: exit the running one first.

Commands for the running W10Wheel (also of the Java and .NET versions): `W10Wheel.exe --sendExit`, `--sendPause [true | false]` (formerly `--sendPassMode`), `--sendReloadProp` and `--sendInitState`.
See `Readme.ja.txt` (in the zip and the installed folder) for the details (in Japanese).
The [Wiki of the .NET version](https://github.com/ykon/w10wheel.net/wiki) may also help: it describes the .NET version, which works the same in most ways, though not every detail may match.

## Build

Requires Rust (stable, the MSVC toolchain) and the Windows SDK (`rc.exe`).
```
cargo build --release --locked
```
`target\release\W10Wheel.exe` is built. To build the distribution zip and the installer (`artifacts\W10Wheel.rs-<version>.zip`, `-setup.exe`), with PowerShell 7:
```
pwsh build/package.ps1
```
The installer needs [Inno Setup 6](https://jrsoftware.org/isinfo.php) (e.g. `winget install JRSoftware.InnoSetup`); without it, only the zip is built.

## License

The MIT License

---

以下は日本語の開発者向けの説明です。利用者向けの説明は zip とインストール先にある `Readme.ja.txt`（`dist/Readme.ja.txt`）にあります。

## ビルド

Rust（stable、MSVC ツールチェーン）と Windows SDK（`rc.exe`）が必要です。

```powershell
cargo build --release --locked
```

クレートを取得済みの環境では `--offline` を付けてもビルドできます。

単一の GUI バイナリ `.\target\release\W10Wheel.exe` が生成されます。C ランタイムは静的リンク、アイコン（`AppIcon.ico` / `TrayIcon-Run.ico` / `TrayIcon-Stop.ico`）とマニフェスト・バージョン情報は exe に埋め込まれるため、この exe だけで動作します（依存は Windows 標準の DLL のみ）。

バージョンは `Cargo.toml` の `version` が唯一の定義元で、`build.rs` が exe のバージョン情報とマニフェストに、バージョン情報画面が `CARGO_PKG_VERSION` から反映します。変更後は `Cargo.lock` の更新のため一度 `--locked` なしでビルドしてください。

Java 版・.NET 版とは `%TEMP%\W10Wheel.lock` で多重起動を排他するため、既存の W10Wheel が起動している場合は終了してから実行してください。

## テスト

```powershell
cargo test --locked
```

## 配布用 zip・インストーラー

```powershell
pwsh build/package.ps1 -Offline
```

`artifacts\W10Wheel.rs-<バージョン>.zip`（`W10Wheel.exe` と `Readme.ja.txt` / `License.txt` / `Library.txt` / `AccelTable.txt`）と、同じファイルをインストールする `artifacts\W10Wheel.rs-<バージョン>-setup.exe`（`build/W10Wheel.iss`）が生成されます。`Library.txt` は [cargo-about](https://github.com/EmbarkStudios/cargo-about) が `about.toml` と `build/about.hbs` から生成します（`cargo install cargo-about --locked --features cli`）。インストーラーには [Inno Setup 6](https://jrsoftware.org/isinfo.php) が必要で（例: `winget install JRSoftware.InnoSetup`）、無い場合は zip だけを作ります。バージョンは `Cargo.toml` から読み、`dist/Readme.ja.txt` のバージョンと履歴の行が一致しない場合はエラーになります。`-Offline` は取得済みのクレートでビルドします（GitHub Actions では付けません）。PowerShell 7（`pwsh`）が必要です。

## リリース

1. `Cargo.toml` の `version` と `dist/Readme.ja.txt`（バージョンと履歴の行）を更新し、`dist/release-notes/v<バージョン>.md` にリリースノートを書きます。
2. コミットし、バージョンと同じタグを push します（例: `git tag v2.10.0` → `git push origin v2.10.0`）。
3. GitHub Actions（`.github/workflows/build.yml`）がテスト・ビルドを行い、zip とインストーラーを添付した下書きのリリースを作成します。GitHub で内容を確認して公開してください。

push と pull request でも同じテスト・ビルドが行われ、zip とインストーラーがワークフローの成果物としてアップロードされます。

## 実装の概要

Java 版・.NET 版 2.10.0 と同じ機能・設定ファイル・コマンドと、.NET 版 2.11.0 のボタンのリマップ、2.12.0 の UWP アプリの除外、2.13.0 の一時停止（Pause）とコマンドの変更、2.14.0 の横スクロール互換、2.15.0 のノッチ音、2.16.0 の自動起動とインストーラー、2.17.0 のドラッグ閾値、2.18.0 の Drag のトリガーを無効にする修飾キーとフックの再登録の設定、2.19.0 の設定画面の刷新とカスタムテーブルの編集、2.20.0 の左右ボタンと X ボタンの同時押しトリガーを実装しています。画面とトレイは [GPUI Kit](https://github.com/longbridge/gpui-kit) と [gpui-tray](https://github.com/domenkozar/gpui-tray) で作っています。

- **設定ファイル（Java / .NET 版と共通）**: `%USERPROFILE%\.W10Wheel.properties`（および `.W10Wheel.<名前>.properties`）を同じ形式で読み書きします。変更されたキーの行だけを更新し、コメント・空行・`customAccelThreshold` / `customAccelMultiplier`・文字コード（UTF-8 / BOM 付き UTF-16 / UTF-32）・改行コードを保持します。保存は一時ファイルを `ReplaceFileW` で置き換えるため、書きかけのファイルは残らず、隠し属性なども保たれます。
- **設定画面・トレイ**:
  - **9 ページの設定画面**: `General` / `Trigger` / `Scroll` / `Accel Table` / `Real Wheel Mode` / `VH Adjuster` / `Excluded Programs` / `H-Scroll Compatibility` / `About` に加え、設定の検索、プロファイルの切り替え・追加・削除・フォルダを開く・再読み込み、既定値に戻す。各設定に説明と、設定キー名のツールチップを表示し、現在の設定では使われない項目は非表示にします（検索ではグレーアウトして表示）。数値は範囲を表示して、入力するとすぐに範囲内の値で保存します。
  - **カスタムテーブルの編集**: `Accel Table` の「編集...」で閾値と倍率の表を別のウィンドウで編集します（ほかのテーブルからのコピー、入力中の検査）。OK で選択・保存します。
  - **日英切り替え**: `uiLanguage`（`en` / `ja`）に応じて設定画面・確認ダイアログ・トレイメニューを即時に切り替えます。日本語の文言は Java 版・.NET 版と同じです。
  - **ライト / ダークモード**: Windows の色の切り替えに実行中も追従します。配色は WinUI に合わせ、Windows のアクセントカラーを使います（`src/gui/theme.rs`）。
  - **トレイ常駐**: 起動時は設定画面を開かずタスクトレイに常駐します（設定画面から管理者として再起動したときは開きます）。左ダブルクリックで一時停止の切り替え、右クリックメニュー（**設定...** / リマップ設定... / 一時停止 / バージョン情報 / 終了）。
  - **プログラムの一覧の選択**（除外リストと横スクロール互換で共通）: 「ウィンドウから追加...」は開いているウィンドウ（タスクバーと同じ条件で `EnumWindows`）の一覧から選び、そのプログラムを追加します（一覧とアイコンは別スレッドで取得。上の欄に入力した文字でタイトル・プログラム・登録先を絞り込み、選んだウィンドウの登録先を一覧の下に表示）。「参照...」はファイルダイアログ（`.exe` のみ表示、複数選択可）で、ショートカット（`.lnk`）が選ばれた場合は `IShellLinkW` でリンク先の実行ファイルを追加します。一覧ではアプリを名前（`shell:AppsFolder`）で表示し、見つからない項目には警告アイコンを付けます（別スレッドで最大 4 件ずつ確認）。
- **IPC・OS 統合**:
  - **W10Message**: メッセージ専用ウィンドウ（クラス名 `W10Wheel.Command`）に `RegisterWindowMessage("W10Wheel.Command")` のメッセージ（`wParam=W10_MESSAGE_*`）を送り、Java 版・.NET 版・Rust 版の間で `--sendExit` / `--sendPause [true|false]` / `--sendReloadProp` / `--sendInitState` を送受信します（プロトコルは `src/ipc.rs` の先頭）。届かなければ終了コード 1、`--sendExit` は終了を待ちます。
  - **管理者として再起動**: `TokenElevation` で判定し、`adminCheck=true` の起動時確認と設定画面の「管理者として再起動」（`ShellExecuteExW` + `"runas"` + `--restartAdmin`）に対応します。
  - **セッション終了（`WM_ENDSESSION`）**: フック側の隠しウィンドウ（`W10Wheel_WM`）と GUI の両方で検知し、フック解除とカーソル復元を行います（設定は変更のたびに保存済みです）。
  - **トレイの復帰**: `ChangeWindowMessageFilter(TaskbarCreated, MSGFLT_ADD)` で、管理者として実行中も Explorer 再起動後にトレイアイコンを復帰します。
  - **フックの再登録**: スリープからの復帰（`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`。モダンスタンバイでも届くよう `RegisterSuspendResumeNotification` で登録）とロック解除（`WTS_SESSION_UNLOCK`）の 2 秒後と 10 秒後（一時停止中を除く）、また一時停止していないときの解除操作で、マウスとキーボードのフックを登録し直してフックチェーンの先頭に戻ります。X-Mouse Button Control などが復帰時にフックを登録し直すと、そちらが先に呼ばれます。割り当て直したボタンは注入された入力として届き、W10Wheel は無視するので、マウスのトリガーが効かなくなるためです。マウスもキーボードも新しいフックを登録してから古いフックを外すので、スクロール中でもそのまま続きます（登録に失敗したら古いフックを残します）。古いフックがタイムアウトなどで Windows に外されていた場合だけ、離した通知を取り逃した可能性があるので、そのフックのトリガーの状態を初期化します。`reinstallHooks=false` では復帰時に登録し直さず、W10Wheel より後に登録されたフック（PowerToys の「つかんで移動」など）が先のままになります（一時停止の解除では登録し直します）。
  - **ロック・スリープ中の入力**: ロック中（セキュアデスクトップ）とスリープ中の入力はフックに届かないため、ロック・ロック解除（`WTS_SESSION_LOCK` / `WTS_SESSION_UNLOCK`）とスリープ・復帰の時点で、スクロールを終え、すべてのキーとボタンの記録を初期化します（その間に離したキーやボタンの記録が残らないように）。復帰は `PBT_APMRESUMEAUTOMATIC` の後、ユーザーの操作で `PBT_APMRESUMESUSPEND` も届くことがあるため、初期化は最初の通知でだけ行います（その間に押したキーの記録が消えないように）。初期化より前に押され、すでに押されているキーは、リピートも離したときもそのまま通します。`WTSRegisterSessionNotification` は起動直後に依存サービスの準備前だと失敗することがあるため、10 秒ごとに 3 回まで再試行します。
  - **一時停止中のフック**: 一時停止に入るときは終了時と同じく状態を初期化し（リマップ中のボタンを離す、スクロールを終えるなど）、マウスとキーボードのフックを外して、すべての入力をそのまま通します。解除時に登録し直します（マウスのフックは 3 回まで試し、登録できなければ一時停止のままエラーを表示）。
- **除外プログラム**:
  - **共通ファイル**: `%USERPROFILE%\.W10Wheel.exclusions`（および `.W10Wheel.<名前>.exclusions`）をプロファイルの読み込み・追加・削除・初期化・保存と連動して管理します（空の場合は削除、シンボリックリンクはリンクを保ったまま空にします）。
  - **判定**: `WindowFromPoint` と `GetAncestor(GA_ROOT)` でカーソル下と親のトップレベルウィンドウのプロセスの実行ファイル（`QueryFullProcessImageNameW`）を取得し、`RtlUpcaseUnicodeChar` で大文字小文字を区別せずに比較します（WebView2 など別プロセスの子ウィンドウにも対応、除外リストが空なら判定しません）。
  - **アプリ（AUMID）**: `aumid:<AUMID>` の行は UWP アプリやパッケージ版のアプリを AUMID で除外します（更新でパスが変わっても有効）。プロセスの AUMID（`GetApplicationUserModelId`）と、`ApplicationFrameHost.exe` のフレーム（`ApplicationFrameWindow`）に設定された AUMID（`SHGetPropertyStoreForWindow` の `PKEY_AppUserModel_ID`、なければ `CoreWindow` のプロセスの AUMID）で判定します。パスはパスの項目があるとき、AUMID はアプリの項目があるときだけ取得します。
- **横スクロール互換**（.NET 版・Java 版と共通）:
  - **共通ファイル**: `%USERPROFILE%\.W10Wheel.hscroll`（および `.W10Wheel.<名前>.hscroll`）を除外リストと同じ形式・判定で管理します。ファイルがなければエクスプローラー（`GetSystemWindowsDirectoryW` の `explorer.exe`）が登録された状態で、空にすると空のファイル、既定に戻ると削除します。
  - **スクロールバーの検索**: スクロール開始時に一度だけ、カーソル下のウィンドウが一覧のプログラムなら、ウィンドウ自身の横スクロールバー（`WS_HSCROLL`）、ウィンドウ自体が横の `ScrollBar`（`RealGetWindowClassW`）ならそれ、それ以外は子と孫（`FindWindowExW`）の中で、表示されていて親と祖先（トップレベルまで）のクライアント領域（`GetWindowInfo`）内にある横の `ScrollBar` が 1 つだけならそれを使います（メッセージは送らず、スタイルと矩形だけを読みます）。
  - **送信**: 横ホイールの値を `SPI_GETWHEELSCROLLCHARS`（100 まで、`WHEEL_PAGESCROLL` ならページ単位）で行数にし、`WM_HSCROLL`（`SB_LINE*` / `SB_PAGE*`、1 回の移動で 100 行まで、最後に `SB_ENDSCROLL`）をフックのスレッドから `PostMessageW` します。リアルホイールモードの 1 回の移動のノッチはまとめて送ります。送れなかったときやスクロールバーが破棄されたときは、行を 1 つも送れなかったノッチを横ホイールとして送り直し、以降のスクロールも横ホイールにします。
- **トリガー・入力**:
  - **マウスのトリガー（16 種類）**: `LR` / `Left` / `Right` / `LX1` / `LX2` / `RX1` / `RX2`（`pollTimeout` の同時押し判定）、`Middle` / `X1` / `X2`（`scrollLocktime` による固定、`sendMiddleClick`）、`LeftDrag` / `RightDrag` / `MiddleDrag` / `X1Drag` / `X2Drag`（`draggedLock`、`dragThreshold`、動かさずに離したらクリックを再送、`ignoreDragWithShift` / `Ctrl` / `Alt` / `Win` で選んだ修飾キーが押下時に押されていれば、除外ウィンドウと同じく押下も離したときもそのまま通す）、`None`。
  - **キーボードトリガー**: `WH_KEYBOARD_LL` による 23 キーから選択（押し続けた時のリピートは抑止。`VK_PAUSE` も他のキーと同じ）、マウスとキーボードのトリガーの相互キャンセル。他のソフトが送ったキーは扱いません。
  - **ボタンのリマップ**: `%USERPROFILE%\.W10Wheel.remap`（.NET 版と共通、すべてのプロファイルで共通、起動時だけ読み込み）の設定で、トリガーを通ったボタンを別のボタン（または無効）として送ります。トリガーは物理的なボタンで判定し、LR トリガーなどが再送するボタンやクリックも置き換えます（`sendMiddleClick` の中クリックは除く）。送ったボタンは `dwExtraInfo` のタグに元の物理ボタンを持ち、押下をそのボタンで追跡します。管理者として実行しているときだけ有効で、設定は専用のダイアログの「適用」で保存・反映します。設定の適用やトリガーによる停止、Esc や `--sendInitState` による初期化、入力の喪失、終了のときは、押したままの置き換え先を離します。
  - **入力の送信**: `dwExtraInfo` にタグを付けた送信（クリックの間隔、送れなかった Up の再送、重複や単独の Up の抑止）。同時押しにならず Down を単独で再送したボタンは、その Down がフックを通過していれば物理的な Up をそのまま通し、まだなら抑止して Up も再送します（リマップ中は置き換え先の Up を送信）。Escape を押しながらのクリックで状態を初期化。
- **スクロール**:
  - **通常のモードとアクセルテーブル**: `accelTable`, `accelMultiplier`（`M5`〜`M9`）, `customAccelTable` / `customAccelThreshold` / `customAccelMultiplier`, `verticalThreshold`, `horizontalThreshold`
  - **リアルホイールモード**: `realWheelMode`, `wheelDelta`, `vWheelMove`, `hWheelMove`, `quickFirst`, `quickTurn`、ノッチ音（`notchSound`, `notchSoundType`（`Ratchet` / `Click` / `Plastic`）, `notchSoundVolume`。縦ホイールのノッチごとに合成したクリック音を `PlaySound` で専用のスレッドから鳴らします。.NET 版・Java 版と同じ波形）
  - **方向・カーソル**: `horizontalScroll`, `reverseScroll`, `swapScroll`, `cursorChange`, `vhAdjusterMode`, `vhAdjusterMethod`（`Fixed` / `Switching`）, `firstPreferVertical`, `firstMinThreshold`, `switchingThreshold`
  - **カーソルの変更と復元**: スクロールモードの間は、システムカーソルの通常の選択・テキスト選択・リンクの選択を上下（左右）の矢印に差し替えます。終了時は `SPI_SETCURSORS` で Windows に設定されているカーソル（ユーザーのポインターの設定）を読み込み直して戻します。戻せなかった場合は、戻せるまで 150ms ごとにタイマーで再試行します（差し替えていなければ何もしません）。

## ライセンス

The MIT License（`License.txt`）。使用しているライブラリとそのライセンスは、配布物の `Library.txt` を参照してください。

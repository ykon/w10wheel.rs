use crate::config::{CustomTableError, CustomTableState, UiLanguage, multiplier_text};
use crate::program_list::ListKind;
use crate::properties::{ProfileNameError, StoreStatus};
use crate::remap::{RemapError, RemapTarget};
use crate::sender::MouseButton;
use crate::update_check::UpdateState;

pub const PROJECT_URL: &str = "https://github.com/ykon/w10wheel.rs";
/// Redirected by GitHub to the page of the latest release (update_check)
pub const LATEST_RELEASE_URL: &str = "https://github.com/ykon/w10wheel.rs/releases/latest";

/// The documentation in the language
pub fn readme_url(lang: UiLanguage) -> &'static str {
    match lang {
        UiLanguage::En => "https://github.com/ykon/w10wheel.rs/blob/master/README.md",
        UiLanguage::Ja => "https://github.com/ykon/w10wheel.rs/blob/master/README.ja.md",
    }
}

pub fn tr(lang: UiLanguage, key: &'static str) -> &'static str {
    if lang == UiLanguage::En {
        return key;
    }
    match key {
        // General / Tray / App
        "Runnable" => "実行中",
        "Stopped" => "停止中",
        "Settings..." => "設定...",
        "Settings" => "設定",
        "Pause" => "一時停止",
        "About" => "バージョン情報",
        "Exit" => "終了",
        "OK" => "OK",
        "Cancel" => "キャンセル",
        "Yes" => "はい",
        "No" => "いいえ",
        "Error" => "エラー",
        "Command Error" => "コマンドのエラー",
        "Default" => "デフォルト",
        "Switch" => "切り替える",
        "Delete" => "削除",

        // Startup & Dialog Errors
        "W10Wheel is already running. This instance will exit." => "二重起動を検出したため終了します。",
        "The lock file could not be opened" => "ロックファイルを開けませんでした",
        "Failed to create system tray icon" => "タスクトレイのアイコンを作成できませんでした",
        "The settings folder is not available" => "設定フォルダーを利用できません",
        "Default properties cannot be deleted" => "既定の設定ファイルは削除できません",
        "W10Wheel is not running as administrator" => "W10Wheel は管理者として実行されていません",
        "So it won't work in the windows of some programs (those running as administrator). It's highly recommended to run it as administrator." => {
            "そのため、一部のプログラム (管理者として実行されているもの) のウィンドウでは機能しません。管理者として実行することを推奨します。"
        }
        "Restart as administrator" => "管理者として再起動",
        "Windows asks for permission (User Account Control)" => "UAC の確認が表示されます",
        "Continue anyway" => "このまま実行",
        "Do not ask again" => "次回から表示しない",
        "Ask to restart as administrator at startup" => "起動時に管理者として再起動するか確認する",
        "Asked when W10Wheel is not running as administrator" => {
            "W10Wheel が管理者として実行されていない場合に確認します"
        }
        "Install the hooks again after a resume or an unlock" => "スリープ復帰とロック解除の後にフックを登録し直す",
        "Helps prevent the triggers from stopping working after them" => "復帰後にトリガーが効かなくなる問題を防ぎます",
        "Auto start" => "自動起動",
        "Registered for another W10Wheel.exe (turned on, it is replaced)" => {
            "別の W10Wheel.exe で登録済みです (オンにすると置き換え)"
        }
        "Disabled in Task Scheduler (turned on, it is enabled)" => {
            "タスクスケジューラーで無効になっています (オンにすると有効化)"
        }
        "Changed in Task Scheduler (turned on, it is repaired)" => {
            "タスクスケジューラーで変更されています (オンにすると修復)"
        }
        "The task could not be read" => "タスクを読み取れません",
        "Register" => "登録",
        "Unregister" => "解除",
        "W10Wheel starts as administrator when you sign in, without the confirmation of User Account Control\nRegistered as a task of Task Scheduler" => {
            "サインイン時に W10Wheel を管理者として起動します (UAC の確認なし)\nタスクスケジューラーのタスクとして登録します"
        }
        "Available when W10Wheel is running as administrator" => "管理者として実行中のみ登録・解除できます",
        "Register the auto start?" => "自動起動を登録しますか？",
        "W10Wheel starts as administrator when this user signs in (a task of Task Scheduler)." => {
            "このユーザーがサインインしたときに、W10Wheel を管理者として起動します (タスクスケジューラーのタスク)。"
        }
        "User" => "ユーザー",
        "Registered now" => "現在の登録",
        "Replace the auto start?" => "自動起動を置き換えますか？",
        "The auto start registered for another W10Wheel.exe is replaced with this program." => {
            "別の W10Wheel.exe で登録済みの自動起動を、このプログラムに置き換えます。"
        }
        "Replace" => "置き換え",
        "It starts without the confirmation of User Account Control: a folder that only administrators can change, such as Program Files, is recommended." => {
            "UAC の確認なしで起動するため、Program Files など管理者のみ変更できるフォルダーへの配置を推奨します。"
        }
        "Existing auto starts were found" => "既存の自動起動が見つかりました",
        "W10Wheel cannot run twice: the existing ones are deleted." => {
            "W10Wheel は二重起動できないため、既存の登録は削除します。"
        }
        "Task Scheduler" => "タスクスケジューラー",
        "Startup folder" => "スタートアップフォルダー",
        "Registry (Run)" => "レジストリ (Run)",
        "Task Scheduler (all users)" => "タスクスケジューラー (全ユーザー)",
        "Startup folder (all users)" => "スタートアップフォルダー (全ユーザー)",
        "Registry (Run, all users)" => "レジストリ (Run・全ユーザー)",
        "The auto start could not be registered" => "自動起動を登録できませんでした",
        "Some auto starts could not be deleted" => "削除できなかった自動起動があります",
        "Unregister the auto start?" => "自動起動を解除しますか？",
        "The task of W10Wheel is deleted from Task Scheduler: W10Wheel is no longer started at sign-in." => {
            "タスクスケジューラーから W10Wheel のタスクを削除します。サインイン時に起動しなくなります。"
        }
        "The auto start could not be unregistered" => "自動起動を解除できませんでした",
        "Restarting loses the changes that could not be saved." => {
            "再起動すると、保存できなかった変更は失われます。"
        }
        "Running as administrator" => "管理者として実行",
        "Version" => "バージョン",
        "Architecture" => "アーキテクチャ",
        "License" => "ライセンス",
        "Libraries" => "ライブラリ",
        "Check for updates" => "更新を確認",
        "Asks GitHub for the latest version" => "GitHub で新しいバージョンを確認します",
        "Checking for updates..." => "更新を確認しています...",
        "W10Wheel is up to date" => "最新バージョンです",
        "Version {0} is available" => "新しいバージョン {0} があります",
        "Could not check for updates" => "更新を確認できませんでした",
        "Release page" => "リリースのページ",
        "The license texts are in Library.txt" => "ライセンスの全文は Library.txt にあります",
        "Failed mouse hook install" => "マウスフックのインストールに失敗しました",
        "Failed keyboard hook install" => "キーボードフックのインストールに失敗しました",
        "Failed to restart as administrator" => "管理者として再起動できませんでした",
        "Properties does not exist" => "設定ファイルが存在しません",
        "Unknown Command" => "不明なコマンド",
        "Specify the name of the properties" => "設定ファイル名を指定してください",
        "Invalid Command Argument" => "コマンド引数が不正です",

        // Profile Bar & Bottom Bar
        "Properties" => "設定ファイル",
        "Add" => "追加",
        "Open Dir" => "フォルダを開く",
        "Reload" => "再読み込み",
        "Reset to defaults" => "既定値に戻す",
        "Close" => "閉じる",
        "Changes are applied and saved at once" => "変更はすぐに反映・保存されます",
        "The properties file could not be read: changes are not saved" => {
            "設定ファイルを読み込めませんでした (変更は保存されません)"
        }
        "The changes could not be saved to the properties file" => {
            "設定ファイルに保存できませんでした"
        }
        "The changes could not be saved" => "変更を保存できませんでした",
        "The exclusions file could not be read: changes are not saved" => {
            "除外リストのファイルを読み込めませんでした (変更は保存されません)"
        }
        "The changes could not be saved to the exclusions file" => {
            "除外リストのファイルに保存できませんでした"
        }
        "The properties file could not be read" => "設定ファイルを読み込めませんでした",
        "The exclusions file could not be read" => "除外設定ファイルを読み込めませんでした",
        "Switching loses the changes that could not be saved." => {
            "切り替えると、保存できなかった変更は失われます。"
        }
        "Properties Name" => "設定ファイル名",
        "Add Properties" => "設定ファイル追加",
        "Delete Properties" => "設定ファイル削除",
        "Delete these properties?" => "この設定ファイルを削除しますか？",
        "Contains characters not allowed in file names" => {
            "ファイル名に使えない文字が含まれています"
        }
        "Spaces at either end cannot be used" => "前後に空白は使えません",
        "Cannot start with --" => "先頭に -- は使えません",
        "Default cannot be used" => "Default は使えません",
        "Properties of this name already exist" => "この名前の設定ファイルは既に存在します",

        // 8 Pages
        "General" => "全般",
        "Trigger" => "トリガー",
        "Scroll" => "スクロール",
        "Accel Table" => "アクセルテーブル",
        "Real Wheel Mode" => "リアルホイールモード",
        "VH Adjuster" => "縦/横スクロール調整",
        "Excluded Programs" => "除外リスト",
        "H-Scroll Compatibility" => "横スクロール互換",

        // General Page
        "Language" => "言語",
        // The mouse triggers with how their buttons are pressed (as the .NET version)
        "LR (Left <<-->> Right)" => "LR (左 <<-->> 右)",
        "Left (Left -->> Right)" => "Left (左 -->> 右)",
        "Right (Right -->> Left)" => "Right (右 -->> 左)",
        "LX1 (Left <<-->> X1)" => "LX1 (左 <<-->> X1)",
        "LX2 (Left <<-->> X2)" => "LX2 (左 <<-->> X2)",
        "RX1 (Right <<-->> X1)" => "RX1 (右 <<-->> X1)",
        "RX2 (Right <<-->> X2)" => "RX2 (右 <<-->> X2)",
        "X1" => "X1 (拡張1)",
        "X2" => "X2 (拡張2)",
        // The trigger keys whose name is translated (as the .NET version)
        "VK_CONVERT (Henkan)" => "VK_CONVERT (変換)",
        "VK_NONCONVERT (Muhenkan)" => "VK_NONCONVERT (無変換)",
        "VK_LWIN (Left Windows)" => "VK_LWIN (左 Windows)",
        "VK_RWIN (Right Windows)" => "VK_RWIN (右 Windows)",
        "VK_LSHIFT (Left Shift)" => "VK_LSHIFT (左 Shift)",
        "VK_RSHIFT (Right Shift)" => "VK_RSHIFT (右 Shift)",
        "VK_LCONTROL (Left Ctrl)" => "VK_LCONTROL (左 Ctrl)",
        "VK_RCONTROL (Right Ctrl)" => "VK_RCONTROL (右 Ctrl)",
        "VK_LMENU (Left Alt)" => "VK_LMENU (左 Alt)",
        "VK_RMENU (Right Alt)" => "VK_RMENU (右 Alt)",
        // The file dialog of the excluded programs: "Programs (*.exe)"
        "Programs" => "プログラム",
        // Reset to defaults (its confirmation, as the .NET version)
        "Reset all the settings to their defaults?" => "すべての設定を既定値に戻しますか？",
        "The language and the custom table are kept." => "言語とカスタムテーブルの内容は変わりません。",
        "Priority" => "プロセス優先度",
        "High" => "高",
        "Above Normal" => "通常以上",
        "Normal" => "通常",
        "The language of the menu and the dialogs" => "メニューとダイアログの言語です",
        "The priority of the process of W10Wheel" => "W10Wheel のプロセスの優先度です",

        // Trigger Page
        "Mouse" => "マウス",
        "Keyboard" => "キーボード",
        "Send MiddleClick" => "中クリック送信",
        "Dragged Lock" => "ドラッグ後固定",
        "Not with" => "無効にするキー",
        // The titles of the lists of the triggers and the sounds (beside their check boxes before)
        "A warning icon: not found (e.g. uninstalled, or updated to another folder)" => {
            "警告アイコン: 見つからないもの (アンインストール済み、更新で別のフォルダーに移ったものなど)"
        }
        "Mouse trigger" => "マウスのトリガー",
        "Trigger key" => "トリガーのキー",
        "Sound" => "音",
        "Simultaneous press time" => "同時押し判定時間",
        "Scroll mode lock time" => "スクロールモード固定判定時間",
        "Drag threshold" => "ドラッグ閾値",
        "Scrolling is disabled" => "スクロール機能が無効になっています",
        "The mouse buttons that start scroll mode\nOff: no mouse trigger (the keyboard trigger only)" => {
            "スクロールモードを始めるマウスのボタンです\nオフにするとマウスのトリガーを使いません (キーボードトリガーのみの場合)"
        }
        "The trigger pressed with Shift, Ctrl or Alt sends a middle click (Middle, X1, X2 only)" => {
            "Shift、Ctrl、Alt キーを押しながらトリガーを押すと中クリックを送ります (Middle、X1、X2 のみ)"
        }
        "After a drag with a Drag trigger, scroll mode stays locked" => {
            "Drag のトリガーでドラッグした後、スクロールモードに固定します"
        }
        "A Drag trigger pressed with a key checked is not a trigger: the button works as it is\n(e.g. Alt + right drag of another tool)" => {
            "チェックしたキーを押しながら Drag のトリガーを押すと、ボタンをそのまま使います\n(他のツールの Alt + 右ドラッグなど)"
        }
        "The key that starts scroll mode\nThe keys sent by other software (autofill, macros, key remapping tools) are not triggers" => {
            "スクロールモードを始めるキーです\n他のソフトが送ったキー (自動入力、マクロ、キー割り当てツールなど) はトリガーになりません"
        }
        "How long the two-button triggers wait for the other button" => {
            "同時押しのトリガーで、もう一方のボタンを待つ時間です"
        }
        "A trigger released within this time locks scroll mode" => {
            "この時間内にトリガーを離すと、スクロールモードに固定します"
        }
        "A move of a Drag trigger up to this is not a drag: it does not scroll, and its release sends a click" => {
            "Drag のトリガーでこの値以下の移動ではスクロールせず、ボタンを離すとクリックを送ります"
        }

        // Scroll Page
        "Cursor Change" => "カーソル変更",
        "Horizontal Scroll" => "横スクロール",
        "Reverse Vertical Scroll" => "縦スクロール反転",
        "Reverse Horizontal Scroll" => "横スクロール反転",
        "Swap Scroll (V.H)" => "縦/横スクロール入れ替え",
        "Vertical scroll speed" => "縦スクロール速度",
        "Horizontal scroll speed" => "横スクロール速度",
        "Vertical scroll threshold" => "縦スクロール閾値",
        "Horizontal scroll threshold" => "横スクロール閾値",
        "The thresholds are not used while VH Adjuster is enabled" => {
            "縦/横スクロール調整が有効な場合、閾値は使われません"
        }
        "Inertial Scroll" => "慣性スクロール",
        "Strength" => "強さ",
        "Keeps scrolling after a flick of the ball" => "ボールをはじくとスクロールが続きます",
        "The scroll speed and Inertial Scroll are not used while Real Wheel Mode is enabled" => {
            "リアルホイールモードが有効な場合はスクロール速度と慣性スクロールは使われません"
        }
        "Changes the cursor in scroll mode" => "スクロールモードのカーソルを変更します",
        "Scrolls horizontally too (disable it if you do not use it)" => {
            "横にもスクロールします (使わない場合は無効にしてください)"
        }
        "Reverses the direction of the vertical scroll" => "縦スクロールの方向を逆にします",
        "Reverses the direction of the horizontal scroll" => "横スクロールの方向を逆にします",
        "Swaps the vertical and the horizontal scroll" => "縦スクロールと横スクロールを入れ替えます",
        "Changes the speed of the vertical scroll" => "縦スクロールの速さを変えます",
        "Changes the speed of the horizontal scroll" => "横スクロールの速さを変えます",
        "A vertical move up to this does not scroll" => "この値以下の縦の移動ではスクロールしません",
        "A horizontal move up to this does not scroll\nToo small, the vertical scroll becomes hard to use" => {
            "この値以下の横の移動ではスクロールしません\n小さすぎると縦スクロールが使いづらくなります"
        }

        // Accel Table Page
        "Enabled" => "有効",
        "Custom Table" => "カスタムテーブル",
        "Not used while Real Wheel Mode is enabled" => {
            "リアルホイールモードが有効な場合は使われません"
        }
        "Accelerates the scroll by the speed of the move, with the multipliers of the table" => {
            "移動の速さに応じて、テーブルの倍率でスクロールを加速します"
        }
        "The multipliers of the table" => "テーブルの倍率です",
        "Not made yet" => "まだ作成されていません",
        "Edit..." => "編集...",
        "Makes the custom table: the multiplier of each threshold of the move" => {
            "カスタムテーブルを作成します (移動量の閾値ごとの倍率)"
        }
        "A move is multiplied by the multiplier of the nearest threshold" => {
            "移動量に最も近い閾値の倍率を、移動量に掛けます"
        }
        "Threshold" => "閾値",
        "Multiplier" => "倍率",
        "Insert Row" => "行を挿入",
        "Delete Row" => "行を削除",
        "Copy from:" => "コピー元:",
        "Copy" => "コピー",
        "The thresholds must be whole numbers" => "閾値は整数にしてください",
        "The multipliers must be numbers" => "倍率は数値にしてください",
        "Enter at least one row" => "1 行以上入力してください",
        "The thresholds must be ascending numbers of 0 or more" => "閾値は 0 以上の昇順にしてください",
        "The multipliers must be numbers of 0 or more" => "倍率は 0 以上の数にしてください",
        "Not used: the numbers of thresholds and multipliers differ" => {
            "使われていません: 閾値と倍率の個数が違います"
        }
        "Not used: the thresholds must be ascending numbers of 0 or more" => {
            "使われていません: 閾値は 0 以上の昇順にしてください"
        }
        "Not used: the multipliers must be numbers of 0 or more" => {
            "使われていません: 倍率は 0 以上の数にしてください"
        }
        "Not used: customAccelThreshold and customAccelMultiplier are both needed" => {
            "使われていません: customAccelThreshold と customAccelMultiplier の両方が必要です"
        }
        "Not used: a value is not a number" => "使われていません: 数値でない値があります",

        // Real Wheel Mode Page
        "Wheel delta" => "ホイール回転値",
        "Vertical move per notch" => "縦ホイール移動値",
        "Horizontal move per notch" => "横ホイール移動値",
        "Quick first response" => "初回の反応を速くする",
        "Quick turn response" => "折り返しの反応を速くする",
        "Scrolls as a real wheel does, a notch at a time\nThe accel table, the scroll speed and Inertial Scroll are not used" => {
            "実際のホイールのように一回分ずつスクロールします\nアクセルテーブル、スクロール速度、慣性スクロールは使われません"
        }
        "The wheel value of a notch (a usual mouse sends 120)" => {
            "一回分のホイール値です (通常のマウスは 120)"
        }
        "The vertical move made into a notch" => "一回分の縦スクロールに変換する移動量です",
        "The horizontal move made into a notch\nUsed when Horizontal Scroll is enabled" => {
            "一回分の横スクロールに変換する移動量です\n横スクロールが有効な場合に使われます"
        }
        "Sends the first notch whatever the move (else after half of the move)" => {
            "移動量に関係なく最初の一回分を送ります (無効の場合は半分の移動量)"
        }
        "Sends a notch at once when the move turns back, whatever the move" => {
            "折り返した場合、移動量に関係なく一回分を送ります"
        }
        "Notch Sound" => "ノッチ音",
        "Ratchet" => "ラチェット",
        "Click" => "クリック",
        "Plastic" => "プラスチック",
        "Notch sound volume" => "ノッチ音の音量",
        "Plays a click for each notch of the vertical wheel" => {
            "縦ホイールの一回分ごとにクリック音を鳴らします"
        }
        "The volume of the notch sound (the volume mixer of Windows also sets it)" => {
            "ノッチ音の音量です (Windows の音量ミキサーでも調整できます)"
        }

        // VH Adjuster Page
        "Fixed" => "固定",
        "Switching" => "切り替え",
        "Prefer vertical first" => "初回縦スクロール優先",
        "First direction threshold" => "初回判定閾値",
        "Switching threshold" => "切り替え閾値",
        "Used when Horizontal Scroll is enabled" => "横スクロールが有効な場合に使われます",
        "Scrolls in one direction at a time, vertical or horizontal" => {
            "縦か横の一方向だけにスクロールします"
        }
        "Fixed: the direction of the larger first move\nSwitching: also switched by a move above the switching threshold" => {
            "固定: 初回の移動量が多い方向に固定します\n切り替え: さらに切り替え閾値を超える移動で方向を切り替えます"
        }
        "The first direction prefers vertical" => "初回の方向の判定で縦を優先します",
        "The first direction is decided by a move above this (smaller moves are ignored)" => {
            "この値を超える移動で初回の方向を判定します (それ以下は無視)"
        }
        "A move above this switches the direction (Switching)" => {
            "この値を超える移動で方向を切り替えます (切り替え)"
        }

        // Excluded Programs Page
        "Add from Window..." => "ウィンドウから追加...",
        "Browse..." => "参照...",
        "Remove" => "削除",
        // The dialog of Add from Window...
        "Select windows to exclude" => "除外するウィンドウの選択",
        "Filter:" => "絞り込み:",
        "Window" => "ウィンドウ",
        "Program" => "プログラム",
        "A program not listed: open its window, then Refresh" => {
            "一覧にないプログラムは、そのウィンドウを開いてから「更新」を押してください"
        }
        "Refresh" => "更新",
        "Select programs to exclude" => "除外するプログラムの選択",
        "These files are not programs (.exe): they were not added" => {
            "次のファイルはプログラム (.exe) ではないため追加されませんでした"
        }
        // Device Settings (as .NET LocaleData; the targets Left, Right and Middle in
        // remap_target_label: here they would also translate the Middle trigger)
        "Device Settings..." => "デバイス設定...",
        "Device Settings" => "デバイス設定",
        "Target Devices" => "対象のデバイス",
        "Devices Used for Scrolling" => "スクロールに使うデバイス",
        "Mice, trackballs and other pointing devices\nThe buttons of a device turned off are not triggers" => {
            "マウスやトラックボールなどのデバイスです\nオフのデバイスのボタンはトリガーになりません"
        }
        "In use" => "使用中",
        "Not connected" => "未接続",
        "Delete the settings of this device?" => "このデバイスの設定を削除しますか？",
        "Devices of the same model are shown as one" => "同じ機種のデバイスは1つにまとめて表示されます",
        "The devices file could not be read: the devices cannot be changed" => {
            "デバイスの設定のファイルを読み込めませんでした (変更できません)"
        }
        "The changes could not be saved to the devices file" => "デバイスの設定のファイルに保存できませんでした",
        "Remapping" => "リマップ",
        "Device" => "デバイス",
        "Common mapping" => "共通のリマップ",
        "Own mapping" => "専用のリマップ",
        "No remapping" => "リマップしない",
        "Last used device: {0}" => "最後に使ったデバイス: {0}",
        "The devices file contains invalid settings: this device is not remapped" => {
            "デバイスの設定のファイルに不正な値があります (このデバイスはリマップされません)"
        }
        "The devices file could not be read: only the common mapping can be changed" => {
            "デバイスの設定のファイルを読み込めませんでした (変更できるのは共通のリマップだけです)"
        }
        "Nothing was applied." => "変更は何も反映されていません。",
        "The mappings of the devices were saved and applied, but not the common mapping nor whether remapping is enabled." => {
            "デバイス別のリマップは保存して反映しました。共通のリマップと「リマップを有効にする」の変更は反映されていません。"
        }
        "Available only as administrator" => "管理者として実行時のみ有効です",
        "Enable button remapping" => "リマップを有効にする",
        "Left Button" => "左ボタン",
        "Right Button" => "右ボタン",
        "Middle Button" => "中ボタン",
        "X1 Button" => "X1 ボタン",
        "X2 Button" => "X2 ボタン",
        "X1 (Back)" => "X1 (戻る)",
        "X2 (Forward)" => "X2 (進む)",
        "Disable" => "無効",
        "Clear" => "クリア",
        "Apply" => "適用",
        "Apply and Close" => "適用して閉じる",
        "Discard and Close" => "破棄して閉じる",
        "Click Apply to save and activate changes" => "「適用」を押すと設定を保存して反映します",
        "The changes could not be saved to the remap file" => "リマップ設定ファイルに保存できませんでした",
        "The remap file could not be read: remapping is disabled" => {
            "リマップ設定ファイルを読み込めませんでした (リマップは無効です)"
        }
        "The remap file contains invalid settings: remapping is disabled" => {
            "リマップ設定ファイルに不正な値があります (リマップは無効です)"
        }
        "Do you want to save your changes?" => "設定した内容を保存しますか？",
        "Discard changes and close?" => "変更を破棄して閉じますか？",
        "This configuration cannot be saved. Your changes will be lost." => {
            "この設定は保存できないため、変更内容は失われます。"
        }

        // The pages of the lists of programs, headed by what they are for
        "Scrolling Disabled" => "スクロール無効",
        "Horizontal Scroll by Scroll Bar" => "スクロールバーで横スクロール",
        "The programs whose windows have scrolling disabled\nJudged by the window under the cursor when a trigger is pressed" => {
            "スクロールを無効にするプログラムです\nトリガーを押したときにカーソル下にあるウィンドウで判定します"
        }
        "Select windows for H-Scroll Compatibility" => "横スクロール互換にするウィンドウの選択",
        "Select programs for H-Scroll Compatibility" => "横スクロール互換にするプログラムの選択",
        "The programs that do not scroll horizontally with the horizontal wheel (e.g. Explorer)\nThe horizontal scroll is sent to their scroll bars (WM_HSCROLL)" => {
            "横ホイールで横スクロールしないプログラムです (エクスプローラーなど)\n横スクロールをスクロールバーの操作 (WM_HSCROLL) として送ります"
        }
        "The H-Scroll Compatibility file could not be read: changes are not saved" => {
            "横スクロール互換のファイルを読み込めませんでした (変更は保存されません)"
        }
        "The changes could not be saved to the H-Scroll Compatibility file" => {
            "横スクロール互換のファイルに保存できませんでした"
        }

        // The page of the settings by program
        "Program Settings" => "プログラムごとの設定",
        "Settings by Program" => "プログラムごとのスクロール設定",
        "The programs that scroll with settings of their own\nJudged by the window under the cursor when the scroll starts" => {
            "登録したプログラムだけスクロールの設定を変えます\nスクロールを始めたときにカーソル下にあるウィンドウで判定します"
        }
        "Select windows to add" => "追加するウィンドウの選択",
        "Select programs to add" => "追加するプログラムの選択",
        "Settings of {0}" => "{0} の設定",
        "Select one program to change its settings" => "設定するプログラムを1つ選んでください",
        "Global setting ({0})" => "通常の設定 ({0})",
        "On" => "オン",
        "Off" => "オフ",
        "Custom" => "指定する",
        "Speed" => "速度",
        "The program settings file could not be read: changes are not saved" => {
            "プログラムごとの設定のファイルを読み込めませんでした (変更は保存されません)"
        }
        "The changes could not be saved to the program settings file" => {
            "プログラムごとの設定のファイルに保存できませんでした"
        }

        _ => key,
    }
}

/// The name of a physical button in the remap dialog
pub fn remap_button_label(lang: UiLanguage, button: MouseButton) -> &'static str {
    tr(
        lang,
        match button {
            MouseButton::Left => "Left Button",
            MouseButton::Right => "Right Button",
            MouseButton::Middle => "Middle Button",
            MouseButton::X1 => "X1 Button",
            MouseButton::X2 => "X2 Button",
        },
    )
}

/// A choice of the remap dialog, as .NET (Remap.targetLabel, Locale.convRemapTarget): NoChange
/// empty, and the targets Left, Right and Middle in words of their own (the Middle trigger's name
/// stays English)
pub fn remap_target_label(lang: UiLanguage, target: RemapTarget) -> &'static str {
    let ja = lang != UiLanguage::En;
    match target {
        RemapTarget::NoChange => "",
        RemapTarget::Button(MouseButton::Left) => if ja { "左" } else { "Left" },
        RemapTarget::Button(MouseButton::Right) => if ja { "右" } else { "Right" },
        RemapTarget::Button(MouseButton::Middle) => if ja { "中" } else { "Middle" },
        RemapTarget::Button(MouseButton::X1) => tr(lang, "X1 (Back)"),
        RemapTarget::Button(MouseButton::X2) => tr(lang, "X2 (Forward)"),
        RemapTarget::Disabled => tr(lang, "Disable"),
    }
}

/// Why the remap settings cannot be applied (the remap dialog). Short: a conflict says the same
/// cannot be set, a button that does not exist says that Left and Right are needed.
pub fn remap_error_text(lang: UiLanguage, err: RemapError) -> String {
    let ja = lang != UiLanguage::En;
    match err {
        RemapError::LeftAndRightNotAssigned => if ja { "左/右ボタンが存在しません" } else { "No Left/Right button" }.to_owned(),
        RemapError::LeftNotAssigned => if ja { "左ボタンが存在しません" } else { "No Left button" }.to_owned(),
        RemapError::RightNotAssigned => if ja { "右ボタンが存在しません" } else { "No Right button" }.to_owned(),
        RemapError::ConflictsWithTrigger(button) => {
            let name = remap_conflict_button(lang, button);
            if ja {
                format!("{name}はトリガーと競合しています")
            } else {
                format!("{name} conflicts with the trigger")
            }
        }
    }
}

/// The remapping paused by the trigger, whose button is the only one assigned to Left or Right
/// (the remap dialog, the Trigger page)
pub fn remap_paused_text(lang: UiLanguage, button: MouseButton) -> String {
    let name = remap_conflict_button(lang, button);
    if lang == UiLanguage::En {
        format!("Remapping paused: {name} conflicts with the trigger")
    } else {
        format!("リマップ停止中: {name}はトリガーと競合しています")
    }
}

/// As remap_paused_text, of the own mapping of a device
pub fn device_remap_paused_text(lang: UiLanguage, button: MouseButton) -> String {
    let name = remap_conflict_button(lang, button);
    if lang == UiLanguage::En {
        format!("The mapping of a device is paused: {name} conflicts with the trigger")
    } else {
        format!("専用のリマップを停止中: {name}はトリガーと競合しています")
    }
}

/// The button of a trigger in the texts of the remap errors
fn remap_conflict_button(lang: UiLanguage, button: MouseButton) -> &'static str {
    let ja = lang != UiLanguage::En;
    match button {
        MouseButton::Left => if ja { "左ボタン" } else { "Left button" },
        MouseButton::Right => if ja { "右ボタン" } else { "Right button" },
        MouseButton::Middle => if ja { "中ボタン" } else { "Middle button" },
        MouseButton::X1 => if ja { "X1 ボタン" } else { "X1 button" },
        MouseButton::X2 => if ja { "X2 ボタン" } else { "X2 button" },
    }
}

pub fn store_status_key(status: StoreStatus) -> &'static str {
    match status {
        StoreStatus::PropertiesUnreadableNotSaved => {
            "The properties file could not be read: changes are not saved"
        }
        StoreStatus::PropertiesSaveFailed => "The changes could not be saved to the properties file",
        StoreStatus::ListUnreadableNotSaved(ListKind::Exclusions) => {
            "The exclusions file could not be read: changes are not saved"
        }
        StoreStatus::ListSaveFailed(ListKind::Exclusions) => {
            "The changes could not be saved to the exclusions file"
        }
        StoreStatus::ListUnreadableNotSaved(ListKind::HScroll) => {
            "The H-Scroll Compatibility file could not be read: changes are not saved"
        }
        StoreStatus::ListSaveFailed(ListKind::HScroll) => {
            "The changes could not be saved to the H-Scroll Compatibility file"
        }
        StoreStatus::ListUnreadableNotSaved(ListKind::Programs) => {
            "The program settings file could not be read: changes are not saved"
        }
        StoreStatus::ListSaveFailed(ListKind::Programs) => {
            "The changes could not be saved to the program settings file"
        }
        StoreStatus::PropertiesReadFailed => "The properties file could not be read",
    }
}

pub fn profile_name_error_key(err: ProfileNameError) -> &'static str {
    match err {
        ProfileNameError::LeadingOrTrailingSpaces => "Spaces at either end cannot be used",
        ProfileNameError::StartsWithDoubleDash => "Cannot start with --",
        ProfileNameError::ReservedDefault => "Default cannot be used",
        ProfileNameError::InvalidChars => "Contains characters not allowed in file names",
        ProfileNameError::AlreadyExists => "Properties of this name already exist",
    }
}

pub fn format_tooltip(lang: UiLanguage, tip_key: &'static str, prop_key: Option<&str>) -> String {
    let body = tr(lang, tip_key).replace('\n', "\r\n");
    match prop_key {
        Some(key) => format!("{body}\r\n({key})"),
        None => body,
    }
}

pub fn format_tray_tooltip(lang: UiLanguage, paused: bool, profile: &str) -> String {
    let state = tr(lang, if paused { "Stopped" } else { "Runnable" });
    let mut full = if profile == "Default" {
        format!("W10Wheel - {state}")
    } else {
        format!("W10Wheel - {state} ({profile})")
    };
    if full.encode_utf16().count() > 127 {
        let mut units = 0usize;
        let mut cut = 0usize;
        for (idx, ch) in full.char_indices() {
            let len = ch.len_utf16();
            if units + len > 124 {
                break;
            }
            units += len;
            cut = idx + ch.len_utf8();
        }
        full.truncate(cut);
        full.push_str("...");
    }
    full
}

pub fn format_custom_table_status(lang: UiLanguage, state: &CustomTableState) -> (bool, String) {
    match state {
        CustomTableState::NotWritten => (false, tr(lang, "Not made yet").to_owned()),
        CustomTableState::Invalid(err) => {
            let key = match err {
                CustomTableError::MissingPair => {
                    "Not used: customAccelThreshold and customAccelMultiplier are both needed"
                }
                CustomTableError::ParseError => "Not used: a value is not a number",
                CustomTableError::LengthMismatch => {
                    "Not used: the numbers of thresholds and multipliers differ"
                }
                CustomTableError::InvalidThresholds => {
                    "Not used: the thresholds must be ascending numbers of 0 or more"
                }
                CustomTableError::InvalidMultipliers => {
                    "Not used: the multipliers must be numbers of 0 or more"
                }
            };
            (true, tr(lang, key).to_owned())
        }
        CustomTableState::Loaded {
            thresholds,
            multipliers,
        } => {
            let count = thresholds.len();
            let t_first = thresholds.first().copied().unwrap_or(0);
            let t_last = thresholds.last().copied().unwrap_or(0);
            // As the tables show them (1.0)
            let m_first = multiplier_text(multipliers.first().copied().unwrap_or(0.0));
            let m_last = multiplier_text(multipliers.last().copied().unwrap_or(0.0));
            let text = match lang {
                UiLanguage::En => format!(
                    "Loaded: {count} steps (thresholds {t_first} ... {t_last}, multipliers {m_first} ... {m_last})"
                ),
                UiLanguage::Ja => format!(
                    "読み込み済み: {count} 段階 (閾値 {t_first} ... {t_last}、倍率 {m_first} ... {m_last})"
                ),
            };
            (false, text)
        }
    }
}

pub fn format_non_exe_warning(lang: UiLanguage, rejected: &[String]) -> String {
    let header = tr(lang, "These files are not programs (.exe): they were not added");
    let shown = 10usize;
    let mut lines: Vec<String> = rejected.iter().take(shown).cloned().collect();
    if rejected.len() > shown {
        let more = rejected.len() - shown;
        lines.push(match lang {
            UiLanguage::En => format!("... and {more} more"),
            UiLanguage::Ja => format!("... 他 {more} 件"),
        });
    }
    format!("{header}\n\n{}", lines.join("\n"))
}

/// What the check for updates has come to (None: not checked)
pub fn update_state_text(lang: UiLanguage, state: UpdateState) -> Option<String> {
    let text = match state {
        UpdateState::NotChecked => return None,
        UpdateState::Checking => tr(lang, "Checking for updates..."),
        UpdateState::NoNewer => tr(lang, "W10Wheel is up to date"),
        UpdateState::Newer(version) => {
            return Some(tr(lang, "Version {0} is available").replace("{0}", &version.to_string()));
        }
        UpdateState::Failed => tr(lang, "Could not check for updates"),
    };
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_check::Version;

    #[test]
    fn tray_tooltip_formats_profile_and_respects_utf16_limit() {
        assert_eq!(
            format_tray_tooltip(UiLanguage::En, false, "Default"),
            "W10Wheel - Runnable"
        );
        assert_eq!(
            format_tray_tooltip(UiLanguage::Ja, true, "Gaming"),
            "W10Wheel - 停止中 (Gaming)"
        );

        let long_profile = "あ".repeat(130);
        let clamped = format_tray_tooltip(UiLanguage::Ja, false, &long_profile);
        assert!(clamped.ends_with("..."));
        assert!(clamped.encode_utf16().count() <= 127);
    }

    #[test]
    fn custom_table_status_formats_all_states_with_the_multipliers_as_the_tables() {
        assert_eq!(
            format_custom_table_status(UiLanguage::En, &CustomTableState::NotWritten),
            (false, "Not made yet".to_owned())
        );
        assert_eq!(
            format_custom_table_status(
                UiLanguage::Ja,
                &CustomTableState::Invalid(CustomTableError::LengthMismatch)
            ),
            (
                true,
                "使われていません: 閾値と倍率の個数が違います".to_owned()
            )
        );
        assert_eq!(
            format_custom_table_status(
                UiLanguage::En,
                &CustomTableState::Loaded {
                    thresholds: vec![1, 5, 20],
                    multipliers: vec![1.0, 2.5, 4.0],
                }
            ),
            (
                false,
                "Loaded: 3 steps (thresholds 1 ... 20, multipliers 1.0 ... 4.0)".to_owned()
            )
        );
    }

    #[test]
    fn readme_is_the_file_of_the_repository_in_the_language() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for (lang, file) in [(UiLanguage::En, "README.md"), (UiLanguage::Ja, "README.ja.md")] {
            assert_eq!(readme_url(lang), format!("{PROJECT_URL}/blob/master/{file}"));
            assert!(root.join(file).is_file(), "{file}");
        }
    }

    #[test]
    fn the_result_of_the_check_for_updates_is_in_the_language() {
        let newer = UpdateState::of(Version::parse("2.23.0"), Version::parse("2.24.0"));
        let texts = [
            (UpdateState::NotChecked, None),
            (UpdateState::Checking, Some(("Checking for updates...", "更新を確認しています..."))),
            (UpdateState::NoNewer, Some(("W10Wheel is up to date", "最新バージョンです"))),
            (newer, Some(("Version 2.24.0 is available", "新しいバージョン 2.24.0 があります"))),
            (UpdateState::Failed, Some(("Could not check for updates", "更新を確認できませんでした"))),
        ];
        for (state, text) in texts {
            let shown = |lang| update_state_text(lang, state);
            assert_eq!(shown(UiLanguage::En).as_deref(), text.map(|(en, _)| en));
            assert_eq!(shown(UiLanguage::Ja).as_deref(), text.map(|(_, ja)| ja));
        }
    }

    #[test]
    fn remap_labels_keep_the_trigger_names_english() {
        assert_eq!(remap_target_label(UiLanguage::Ja, RemapTarget::Button(MouseButton::Middle)), "中");
        assert_eq!(remap_target_label(UiLanguage::En, RemapTarget::Button(MouseButton::Middle)), "Middle");
        assert_eq!(remap_target_label(UiLanguage::Ja, RemapTarget::Button(MouseButton::X1)), "X1 (戻る)");
        assert_eq!(remap_target_label(UiLanguage::Ja, RemapTarget::NoChange), "");
        assert_eq!(remap_target_label(UiLanguage::Ja, RemapTarget::Disabled), "無効");
        assert_eq!(remap_button_label(UiLanguage::Ja, MouseButton::X2), "X2 ボタン");
        // The trigger is not translated as the target is
        assert_eq!(tr(UiLanguage::Ja, "Middle"), "Middle");
        assert_eq!(remap_error_text(UiLanguage::Ja, RemapError::LeftNotAssigned), "左ボタンが存在しません");
        assert_eq!(remap_error_text(UiLanguage::Ja, RemapError::LeftAndRightNotAssigned), "左/右ボタンが存在しません");
        assert_eq!(
            remap_error_text(UiLanguage::Ja, RemapError::ConflictsWithTrigger(MouseButton::X1)),
            "X1 ボタンはトリガーと競合しています"
        );
        assert_eq!(
            remap_error_text(UiLanguage::En, RemapError::ConflictsWithTrigger(MouseButton::Middle)),
            "Middle button conflicts with the trigger"
        );
        assert_eq!(remap_paused_text(UiLanguage::Ja, MouseButton::X2), "リマップ停止中: X2 ボタンはトリガーと競合しています");
        assert_eq!(remap_paused_text(UiLanguage::En, MouseButton::X1), "Remapping paused: X1 button conflicts with the trigger");
        assert_eq!(
            device_remap_paused_text(UiLanguage::Ja, MouseButton::Middle),
            "専用のリマップを停止中: 中ボタンはトリガーと競合しています"
        );
    }

    #[test]
    fn tooltip_and_non_exe_warning_preserve_keys_and_limit_rows() {
        let tip = format_tooltip(
            UiLanguage::Ja,
            "The priority of the process of W10Wheel",
            Some("processPriority"),
        );
        assert_eq!(tip, "W10Wheel のプロセスの優先度です\r\n(processPriority)");

        let files: Vec<String> = (0..12).map(|i| format!("C:\\doc{i}.txt")).collect();
        let warn = format_non_exe_warning(UiLanguage::En, &files);
        assert!(warn.contains("doc9.txt"));
        assert!(!warn.contains("doc10.txt"));
        assert!(warn.contains("... and 2 more"));
    }
}

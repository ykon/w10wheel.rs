//! The remap settings dialog, as .NET (RemapForm.fs): a dialog of its own, apart from the settings
//! dialog. Unlike the other settings, the changes are saved and applied only by Apply. Laid out at
//! 96 DPI and scaled (as the settings dialog), dark or light as it is.

use std::cell::RefCell;
use std::ptr::null_mut;
use std::rc::Rc;

use w10wheel::cli::OpenDialog;
use w10wheel::config::UiLanguage;
use w10wheel::locale::{remap_button_label, remap_error_text, remap_paused_text, remap_target_label, tr};
use w10wheel::remap::{RemapApplyError, RemapConfig, RemapError, RemapLoadError, RemapState, RemapTarget};
use w10wheel::wm_app::DIALOG_STATE_MESSAGE;
use w10wheel::{MouseButton, is_process_elevated};

use crate::dialogs::{ask_choice, show_error_dialog};
use crate::icons::{IconHandle, StockIcon, cached_stock_icon, create_app_icon, system_icon_size};
use crate::settings_ui::{ADMIN_RESTART_FAILED, AppShared, start_admin_restart};
use crate::theme::{
    ControlTheme, MeasureItemStruct, ThemePalette, apply_control_theme, apply_window_dark_mode,
    draw_icon, handle_dark_button_custom_draw, handle_owner_draw_combobox,
};
use crate::ui_win32::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON, BST_CHECKED,
    BST_UNCHECKED, CB_ADDSTRING, CB_GETCURSEL, CB_RESETCONTENT, CB_SETCURSEL, CB_SETDROPPEDWIDTH,
    CB_SETITEMHEIGHT, CBN_SELCHANGE, CBS_DROPDOWNLIST, CBS_HASSTRINGS, CBS_OWNERDRAWFIXED,
    CW_USEDEFAULT, FontHandle, Handle, Rect, SS_LEFT, TooltipManager, UiFontKind, WM_CLOSE,
    WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DPICHANGED, WM_DRAWITEM, WM_ERASEBKGND, WM_MEASUREITEM, WM_NCDESTROY, WM_NOTIFY, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL, adjust_window_size, center_window, create_ui_font, create_window,
    def_window_proc, destroy_window, dpi_for_window, enable_window, is_window, measure_text_width,
    move_window, redraw_window_all, register_window_class, scale, send_msg, set_button_shield,
    set_font, set_foreground, set_user_data, set_window_icon, set_window_text, show_window,
    user_data,
};

const REMAP_CLASS: &str = "W10WheelRemapWindow";
const IDC_ARROW: usize = 32512;
const SW_HIDE: i32 = 0;
const SW_SHOW: i32 = 5;
const IDCANCEL: u16 = 2;

const ID_ENABLED_CHK: u16 = 300;
/// The combo boxes of the buttons, by button index
const ID_TARGET_COMBO: u16 = 310;
const ID_CLEAR_BTN: u16 = 320;
const ID_APPLY_BTN: u16 = 321;
const ID_CLOSE_BTN: u16 = 322;
const ID_RESTART_BTN: u16 = 323;

const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_CONTROLPARENT;

// The layout, at 96 DPI
const MARGIN: i32 = 12;
const MIN_CONTENT_W: i32 = 360;
const CARD_PAD_X: i32 = 16;
const CARD_PAD_Y: i32 = 12;
const ROW_H: i32 = 28;
const ROW_GAP: i32 = 6;
const LABEL_H: i32 = 20;
const LABEL_GAP: i32 = 16;
const COMBO_MIN_W: i32 = 160;
const COMBO_ITEM_H: i32 = 24;
const COMBO_FACE_H: i32 = 22;
const COMBO_DROP_H: i32 = 200;
const BTN_MIN_W: i32 = 80;
const BTN_H: i32 = 28;
const BTN_GAP: i32 = 6;
const NOTE_ICON: i32 = 16;
const NOTE_ICON_GAP: i32 = 6;

/// The fixed texts the status line may show (see status_texts)
const STATUS_KEYS: [&str; 4] = [
    "Click Apply to save and activate changes",
    "The changes could not be saved to the remap file",
    "The remap file could not be read: remapping is disabled",
    "The remap file contains invalid settings: remapping is disabled",
];

/// The buttons of the Middle, X1 and X2 triggers, which the remap errors may name
const TRIGGER_BUTTONS: [MouseButton; 3] = [MouseButton::Middle, MouseButton::X1, MouseButton::X2];

/// All the texts the status line may show (and the note for the administrator): the dialog is as
/// wide as the widest, so that it does not widen when one is shown (as .NET, fitDialogWidth)
fn status_texts(lang: UiLanguage) -> Vec<String> {
    let mut texts: Vec<String> = STATUS_KEYS
        .iter()
        .chain(std::iter::once(&"Available only as administrator"))
        .map(|&key| tr(lang, key).to_owned())
        .collect();
    for err in [RemapError::LeftAndRightNotAssigned, RemapError::LeftNotAssigned, RemapError::RightNotAssigned] {
        texts.push(remap_error_text(lang, err));
    }
    for button in TRIGGER_BUTTONS {
        texts.push(remap_error_text(lang, RemapError::ConflictsWithTrigger(button)));
        texts.push(remap_paused_text(lang, button));
    }
    texts
}

/// The choices of a button: as it is (empty), the other buttons, and Disable
fn choices_of(physical: MouseButton) -> Vec<RemapTarget> {
    let mut choices = vec![RemapTarget::NoChange];
    choices.extend(
        MouseButton::ALL
            .into_iter()
            .filter(|&b| b != physical)
            .map(RemapTarget::Button),
    );
    choices.push(RemapTarget::Disabled);
    choices
}

fn window_title(lang: UiLanguage) -> String {
    format!("W10Wheel - {}", tr(lang, "Remap Settings"))
}

pub(crate) struct RemapWindow {
    hwnd: Handle,
    state: Box<RemapDialog>,
}

struct RemapDialog {
    hwnd: Handle,
    dpi: u32,
    palette: ThemePalette,
    font: Option<FontHandle>,
    _icon_sm: Option<IconHandle>,
    _icon_lg: Option<IconHandle>,
    tips: TooltipManager,
    shared: Rc<RefCell<AppShared>>,
    /// As administrator when started (it does not change while running)
    admin: bool,
    refreshing: bool,
    /// The last Apply could not save the file (until one does)
    save_failed: bool,
    /// Its status is a warning (its icon is drawn)
    status_warn: bool,
    /// The controls with their themes (set again when the theme changes)
    controls: Vec<(Handle, ControlTheme)>,
    // The card of the buttons, in pixels of the client area
    card: Rect,
    // The status line, its icon included (its text after the icon if it has one)
    status_row: Rect,
    /// The language of the texts shown
    lang_shown: UiLanguage,

    admin_note: Handle,
    restart_btn: Handle,
    enabled_chk: Handle,
    labels: [Handle; MouseButton::COUNT],
    combos: [Handle; MouseButton::COUNT],
    choices: [Vec<RemapTarget>; MouseButton::COUNT],
    status_lbl: Handle,
    clear_btn: Handle,
    apply_btn: Handle,
    close_btn: Handle,
}

impl RemapWindow {
    pub fn create(shared: Rc<RefCell<AppShared>>) -> Option<Self> {
        let (dark, lang) = {
            let s = shared.borrow();
            (s.dark, s.store.config().ui_language)
        };
        let class_icon = create_app_icon(system_icon_size(96, true));
        let class_icon_raw = class_icon.as_ref().map_or(null_mut(), |i| i.raw());
        register_window_class(REMAP_CLASS, remap_wnd_proc, IDC_ARROW, class_icon_raw);

        let (win_w, win_h) = adjust_window_size(STYLE, EX_STYLE, 96, 400, 300);
        let hwnd = create_window(
            EX_STYLE,
            REMAP_CLASS,
            &window_title(lang),
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            win_w,
            win_h,
            null_mut(),
            0,
            null_mut(),
        );
        if hwnd.is_null() {
            return None;
        }
        let dpi = dpi_for_window(hwnd);
        let icon_sm = create_app_icon(system_icon_size(dpi, true)).or(class_icon);
        let icon_lg = create_app_icon(system_icon_size(dpi, false));
        if let Some(i) = &icon_sm {
            set_window_icon(hwnd, true, i.raw());
        }
        if let Some(i) = &icon_lg {
            set_window_icon(hwnd, false, i.raw());
        }
        apply_window_dark_mode(hwnd, dark);

        let mut state = Box::new(RemapDialog {
            hwnd,
            dpi,
            palette: ThemePalette::new(dark),
            font: create_ui_font(dpi, UiFontKind::Normal),
            _icon_sm: icon_sm,
            _icon_lg: icon_lg,
            tips: TooltipManager::new(hwnd, dpi, dark),
            shared,
            admin: is_process_elevated(),
            refreshing: false,
            save_failed: false,
            status_warn: false,
            controls: Vec::new(),
            card: Rect::default(),
            status_row: Rect::default(),
            lang_shown: lang,
            admin_note: null_mut(),
            restart_btn: null_mut(),
            enabled_chk: null_mut(),
            labels: [null_mut(); MouseButton::COUNT],
            combos: [null_mut(); MouseButton::COUNT],
            choices: MouseButton::ALL.map(choices_of),
            status_lbl: null_mut(),
            clear_btn: null_mut(),
            apply_btn: null_mut(),
            close_btn: null_mut(),
        });
        state.build_controls();
        set_user_data(hwnd, (&raw mut *state).cast::<RemapDialog>());
        state.retext();
        state.load_from_applied();
        center_window(hwnd, null_mut());
        Some(Self { hwnd, state })
    }

    pub fn hwnd(&self) -> Handle {
        self.hwnd
    }

    pub fn is_visible(&self) -> bool {
        is_window_visible(self.hwnd)
    }

    /// Shown with the settings applied (the changes not applied when it was closed are gone)
    pub fn show(&mut self) {
        if !self.is_visible() {
            self.state.retext();
            self.state.load_from_applied();
            center_window(self.hwnd, null_mut());
        }
        show_window(self.hwnd, SW_SHOW);
        set_foreground(self.hwnd);
    }

    /// The settings changed (e.g. the language or the trigger): shown again as they are, the
    /// changes being made kept. Its texts set again only if the language changed.
    pub fn refresh(&mut self) {
        if !self.is_visible() {
            return;
        }
        if self.state.lang() == self.state.lang_shown {
            self.state.update_state();
        } else {
            self.state.retext();
        }
    }

    /// What it shows of the state (the remap settings applied, a restart as administrator going
    /// on), its texts as they are
    pub fn refresh_state(&mut self) {
        self.state.update_state();
    }

    pub fn apply_theme(&mut self, dark: bool) {
        self.state.apply_theme(dark);
    }

    /// The restart as administrator did not start: the button enabled again, and why it failed
    /// said if it was started here (`origin`)
    pub fn on_admin_restart_result(&mut self, wparam: usize, origin: OpenDialog) {
        self.state.update_state();
        if wparam == ADMIN_RESTART_FAILED && origin == OpenDialog::Remap {
            let (lang, dark, err) = {
                let s = self.state.shared.borrow();
                (s.store.config().ui_language, s.dark, s.admin_error.lock().unwrap().take())
            };
            if let Some(err) = err {
                show_error_dialog(
                    self.hwnd,
                    lang,
                    dark,
                    "W10Wheel",
                    tr(lang, "Failed to restart as administrator"),
                    &err,
                );
            }
        }
    }

    pub fn destroy(&mut self) {
        if is_window(self.hwnd) {
            destroy_window(self.hwnd);
        }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn IsWindowVisible(hwnd: Handle) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn GetWindowRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn MapWindowPoints(from: Handle, to: Handle, points: *mut Rect, count: u32) -> i32;
}

fn is_window_visible(hwnd: Handle) -> bool {
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) != 0 }
}

fn is_target_combo(id: u32) -> bool {
    (u32::from(ID_TARGET_COMBO)..u32::from(ID_TARGET_COMBO) + MouseButton::COUNT as u32).contains(&id)
}

unsafe extern "system" fn remap_wnd_proc(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> isize {
    // Also while the combo boxes are created (before the state is set)
    if msg == WM_MEASUREITEM && lparam != 0 {
        let mis = unsafe { &mut *(lparam as *mut MeasureItemStruct) };
        if is_target_combo(mis.ctl_id) {
            mis.item_height = scale(COMBO_ITEM_H, dpi_for_window(hwnd)).max(16) as u32;
            return 1;
        }
    }

    let ptr = unsafe { user_data::<RemapDialog>(hwnd) };
    if ptr.is_null() {
        return def_window_proc(hwnd, msg, wparam, lparam);
    }
    let state = unsafe { &mut *ptr };

    match msg {
        WM_ERASEBKGND => {
            state.paint_background(wparam as Handle);
            return 1;
        }
        WM_DRAWITEM => {
            if is_target_combo(wparam as u32)
                && handle_owner_draw_combobox(hwnd, lparam, state.dpi, &state.palette)
            {
                return 1;
            }
        }
        WM_NOTIFY => {
            if let Some(res) = handle_dark_button_custom_draw(hwnd, lparam, state.dpi, &state.palette, false) {
                return res;
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wparam as Handle;
            if msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORLISTBOX {
                return state.palette.handle_ctlcolor(hdc, msg, false, false, false);
            }
            return state.ctlcolor_label(hdc, lparam as Handle);
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam & 0xFFFF) as u32;
            if new_dpi >= 96 && lparam != 0 {
                let suggested = unsafe { &*(lparam as *const Rect) };
                state.on_dpi_changed(new_dpi, suggested);
            }
            return 0;
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as u16;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            if !state.refreshing {
                state.handle_command(id, code);
            }
            return 0;
        }
        WM_CLOSE => {
            state.close();
            return 0;
        }
        WM_NCDESTROY => {
            set_user_data::<RemapDialog>(hwnd, null_mut());
            return 0;
        }
        _ => {}
    }
    def_window_proc(hwnd, msg, wparam, lparam)
}

impl RemapDialog {
    fn lang(&self) -> UiLanguage {
        self.shared.borrow().store.config().ui_language
    }

    fn add(&mut self, class: &str, style: u32, id: u16, theme: ControlTheme) -> Handle {
        let hwnd = create_window(0, class, "", style, 0, 0, 0, 0, self.hwnd, usize::from(id), null_mut());
        if let Some(f) = &self.font {
            set_font(hwnd, f.raw());
        }
        apply_control_theme(hwnd, self.palette.dark, theme);
        self.controls.push((hwnd, theme));
        hwnd
    }

    fn add_label(&mut self) -> Handle {
        self.add("STATIC", WS_CHILD | WS_VISIBLE | SS_LEFT, 0, ControlTheme::Plain)
    }

    fn add_button(&mut self, id: u16) -> Handle {
        self.add("BUTTON", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON, id, ControlTheme::Explorer)
    }

    /// In the order of the tab key
    fn build_controls(&mut self) {
        if !self.admin {
            self.admin_note = self.add_label();
            self.restart_btn = self.add_button(ID_RESTART_BTN);
            set_button_shield(self.restart_btn, true);
        }
        self.enabled_chk = self.add(
            "BUTTON",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
            ID_ENABLED_CHK,
            ControlTheme::ButtonCheckRadio,
        );
        for (i, _) in MouseButton::ALL.iter().enumerate() {
            self.labels[i] = self.add_label();
            let combo = self.add(
                "COMBOBOX",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS,
                ID_TARGET_COMBO + i as u16,
                ControlTheme::ComboBox,
            );
            self.combos[i] = combo;
        }
        self.set_combo_heights();
        self.status_lbl = self.add_label();
        self.clear_btn = self.add_button(ID_CLEAR_BTN);
        self.apply_btn = self.add_button(ID_APPLY_BTN);
        self.close_btn = self.add_button(ID_CLOSE_BTN);
    }

    fn set_combo_heights(&self) {
        for &cb in &self.combos {
            send_msg(cb, CB_SETITEMHEIGHT, usize::MAX, scale(COMBO_FACE_H, self.dpi) as isize);
            send_msg(cb, CB_SETITEMHEIGHT, 0, scale(COMBO_ITEM_H, self.dpi) as isize);
        }
    }

    /// The texts in the language, then laid out to fit them. The choices made are kept.
    fn retext(&mut self) {
        let lang = self.lang();
        self.lang_shown = lang;
        self.refreshing = true;
        set_window_text(self.hwnd, &window_title(lang));
        if !self.admin {
            set_window_text(self.admin_note, tr(lang, "Available only as administrator"));
            set_window_text(self.restart_btn, tr(lang, "Restart as administrator"));
            self.tips
                .set_tip(self.restart_btn, tr(lang, "Windows asks for permission (User Account Control)"));
        }
        set_window_text(self.enabled_chk, tr(lang, "Enable button remapping"));
        for (i, &button) in MouseButton::ALL.iter().enumerate() {
            set_window_text(self.labels[i], remap_button_label(lang, button));
            let combo = self.combos[i];
            let selected = send_msg(combo, CB_GETCURSEL, 0, 0);
            send_msg(combo, CB_RESETCONTENT, 0, 0);
            for &target in &self.choices[i] {
                let text = crate::ui_win32::to_wide(remap_target_label(lang, target));
                send_msg(combo, CB_ADDSTRING, 0, text.as_ptr() as isize);
            }
            send_msg(combo, CB_SETCURSEL, selected as usize, 0);
        }
        set_window_text(self.clear_btn, tr(lang, "Clear"));
        set_window_text(self.apply_btn, tr(lang, "Apply"));
        set_window_text(self.close_btn, tr(lang, "Close"));
        self.refreshing = false;
        self.layout();
        self.update_state();
    }

    /// The status text after its icon, or where the icon is when it has none
    fn place_status(&self) {
        let r = &self.status_row;
        let shift = if self.status_warn {
            scale(NOTE_ICON + NOTE_ICON_GAP, self.dpi)
        } else {
            0
        };
        move_window(self.status_lbl, r.left + shift, r.top, r.right - r.left - shift, r.bottom - r.top);
    }

    fn text_width(&self, text: &str) -> i32 {
        let font = self.font.as_ref().map_or(null_mut(), |f| f.raw());
        measure_text_width(self.hwnd, font, text)
    }

    /// Lays the controls out for the texts and the DPI, and sizes the window to them (where it is)
    fn layout(&mut self) {
        let lang = self.lang();
        let s = |v: i32| scale(v, self.dpi);
        let m = s(MARGIN);
        let icon_shift = s(NOTE_ICON + NOTE_ICON_GAP);

        let label_w = MouseButton::ALL
            .iter()
            .map(|&b| self.text_width(remap_button_label(lang, b)))
            .max()
            .unwrap_or(0);
        let combo_w = self
            .choices
            .iter()
            .flatten()
            .map(|&t| self.text_width(remap_target_label(lang, t)) + s(40))
            .fold(s(COMBO_MIN_W), i32::max);
        let note_w = status_texts(lang)
            .iter()
            .map(|t| self.text_width(t) + icon_shift + s(4))
            .max()
            .unwrap_or(0);
        let btn_w = [self.clear_btn, self.apply_btn, self.close_btn]
            .iter()
            .map(|&b| self.text_width(&crate::ui_win32::get_window_text(b)) + s(24))
            .fold(s(BTN_MIN_W), i32::max);
        // Its shield before the text
        let restart_w = if self.admin {
            0
        } else {
            self.text_width(&crate::ui_win32::get_window_text(self.restart_btn)) + s(48)
        };
        // Its box before the text
        let check_w = self.text_width(&crate::ui_win32::get_window_text(self.enabled_chk)) + s(24);
        let content_w = s(MIN_CONTENT_W)
            .max(label_w + s(LABEL_GAP) + combo_w + 2 * s(CARD_PAD_X))
            .max(note_w)
            .max(restart_w)
            .max(check_w)
            .max(3 * btn_w + s(12) + s(BTN_GAP));

        let mut y = m;
        if !self.admin {
            move_window(self.admin_note, m + icon_shift, y, content_w - icon_shift, s(LABEL_H));
            y += s(24);
            move_window(self.restart_btn, m, y, restart_w, s(BTN_H));
            y += s(BTN_H) + s(10);
        }
        move_window(self.enabled_chk, m, y, content_w, s(22));
        y += s(30);

        let card_h = 2 * s(CARD_PAD_Y) + MouseButton::COUNT as i32 * s(ROW_H) + (MouseButton::COUNT as i32 - 1) * s(ROW_GAP);
        self.card = Rect {
            left: m,
            top: y,
            right: m + content_w,
            bottom: y + card_h,
        };
        for i in 0..MouseButton::COUNT {
            let row_y = y + s(CARD_PAD_Y) + i as i32 * (s(ROW_H) + s(ROW_GAP));
            move_window(
                self.labels[i],
                m + s(CARD_PAD_X),
                row_y + (s(ROW_H) - s(LABEL_H)) / 2,
                label_w + s(4),
                s(LABEL_H),
            );
            move_window(
                self.combos[i],
                self.card.right - s(CARD_PAD_X) - combo_w,
                row_y + 1,
                combo_w,
                s(COMBO_DROP_H),
            );
            send_msg(self.combos[i], CB_SETDROPPEDWIDTH, combo_w as usize, 0);
        }
        y = self.card.bottom + s(10);

        self.status_row = Rect {
            left: m,
            top: y,
            right: m + content_w,
            bottom: y + s(LABEL_H),
        };
        self.place_status();
        y += s(LABEL_H) + s(10);

        move_window(self.clear_btn, m, y, btn_w, s(BTN_H));
        let close_x = m + content_w - btn_w;
        move_window(self.close_btn, close_x, y, btn_w, s(BTN_H));
        move_window(self.apply_btn, close_x - s(BTN_GAP) - btn_w, y, btn_w, s(BTN_H));
        y += s(BTN_H) + m;

        // Where it is: only the size changes
        let mut rc = Rect::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut rc);
        }
        let (w, h) = adjust_window_size(STYLE, EX_STYLE, self.dpi, m + content_w + m, y);
        move_window(self.hwnd, rc.left, rc.top, w, h);
        redraw_window_all(self.hwnd, false);
    }

    /// The settings as chosen in the dialog
    fn draft(&self) -> RemapConfig {
        let enabled = send_msg(self.enabled_chk, BM_GETCHECK, 0, 0) as usize == BST_CHECKED;
        let mut targets = [RemapTarget::NoChange; MouseButton::COUNT];
        for (i, target) in targets.iter_mut().enumerate() {
            let selected = send_msg(self.combos[i], CB_GETCURSEL, 0, 0);
            if let Some(&choice) = usize::try_from(selected).ok().and_then(|idx| self.choices[i].get(idx)) {
                *target = choice;
            }
        }
        RemapConfig::new(enabled, targets)
    }

    fn applied(&self) -> RemapConfig {
        self.shared.borrow().remap.config()
    }

    fn is_dirty(&self) -> bool {
        self.draft() != self.applied()
    }

    /// The settings applied shown (the changes made are gone)
    fn load_from_applied(&mut self) {
        let applied = self.applied();
        self.refreshing = true;
        send_msg(
            self.enabled_chk,
            BM_SETCHECK,
            if applied.enabled { BST_CHECKED } else { BST_UNCHECKED },
            0,
        );
        for (i, &button) in MouseButton::ALL.iter().enumerate() {
            let target = applied.target(button);
            let idx = self.choices[i].iter().position(|&t| t == target).unwrap_or(0);
            send_msg(self.combos[i], CB_SETCURSEL, idx, 0);
        }
        self.refreshing = false;
        self.update_state();
    }

    /// The controls enabled as they can be used, and the status line (as .NET, updateState)
    fn update_state(&mut self) {
        let lang = self.lang();
        let (trigger, restarting, load_error) = {
            let s = self.shared.borrow();
            (s.store.config().first_trigger, s.restarting_admin, s.remap.load_error().cloned())
        };
        let draft = self.draft();
        let dirty = draft != self.applied();
        let editable = self.admin && draft.enabled;
        enable_window(self.enabled_chk, self.admin);
        for &cb in &self.combos {
            enable_window(cb, editable);
        }
        enable_window(self.clear_btn, editable);
        let invalid = draft.validate(trigger).err();
        enable_window(self.apply_btn, self.admin && dirty && invalid.is_none());
        if !self.restart_btn.is_null() {
            enable_window(self.restart_btn, !restarting);
        }

        let (warn, text) = if !dirty && let RemapState::Paused(button) = self.applied().state(trigger) {
            (true, remap_paused_text(lang, button))
        } else if let Some(err) = invalid {
            (true, remap_error_text(lang, err))
        } else {
            let (warn, key) = if self.save_failed {
                (true, "The changes could not be saved to the remap file")
            } else {
                match load_error {
                    Some(RemapLoadError::Read(_)) => (true, "The remap file could not be read: remapping is disabled"),
                    Some(RemapLoadError::Invalid(_)) => {
                        (true, "The remap file contains invalid settings: remapping is disabled")
                    }
                    None => (false, "Click Apply to save and activate changes"),
                }
            };
            (warn, tr(lang, key).to_owned())
        };
        self.status_warn = warn;
        self.place_status();
        set_window_text(self.status_lbl, &text);
        redraw_window_all(self.hwnd, false);
    }

    fn handle_command(&mut self, id: u16, code: u16) {
        match id {
            ID_ENABLED_CHK if code == BN_CLICKED => self.update_state(),
            id if is_target_combo(u32::from(id)) && code == CBN_SELCHANGE => self.update_state(),
            ID_CLEAR_BTN if code == BN_CLICKED => {
                for &cb in &self.combos {
                    send_msg(cb, CB_SETCURSEL, usize::MAX, 0);
                }
                self.update_state();
            }
            ID_APPLY_BTN if code == BN_CLICKED => {
                let _ = self.try_apply();
            }
            ID_CLOSE_BTN | IDCANCEL if code == BN_CLICKED => self.close(),
            ID_RESTART_BTN if code == BN_CLICKED => {
                // Its button grayed until the answer, if it started
                start_admin_restart(&self.shared, self.hwnd, OpenDialog::Remap);
                self.update_state();
            }
            _ => {}
        }
    }

    /// Saves and applies the settings chosen: true if they were (as .NET, tryApply)
    fn try_apply(&mut self) -> bool {
        let draft = self.draft();
        let (result, tray_host) = {
            let mut s = self.shared.borrow_mut();
            let trigger = s.store.config().first_trigger;
            (s.remap.apply(draft, trigger), s.tray_host)
        };
        match result {
            Ok(()) => {
                self.save_failed = false;
                self.shared.borrow().push_remap();
                self.load_from_applied();
                let _ = w10wheel::post_window_message(tray_host as usize, DIALOG_STATE_MESSAGE, 0, 0);
                true
            }
            // Apply is disabled then
            Err(RemapApplyError::Invalid(_)) => {
                self.update_state();
                false
            }
            Err(RemapApplyError::Store(err)) => {
                self.save_failed = true;
                self.update_state();
                let (lang, dark) = {
                    let s = self.shared.borrow();
                    (s.store.config().ui_language, s.dark)
                };
                show_error_dialog(
                    self.hwnd,
                    lang,
                    dark,
                    "W10Wheel",
                    tr(lang, "The changes could not be saved to the remap file"),
                    &err.to_string(),
                );
                false
            }
        }
    }

    /// Hidden, asked first what to do with the changes not applied (as .NET, confirmAndClose)
    fn close(&mut self) {
        if !self.admin || !self.is_dirty() {
            show_window(self.hwnd, SW_HIDE);
            return;
        }
        let (lang, dark, trigger) = {
            let s = self.shared.borrow();
            (s.store.config().ui_language, s.dark, s.store.config().first_trigger)
        };
        match self.draft().validate(trigger) {
            Ok(()) => {
                let buttons = [tr(lang, "Apply and Close"), tr(lang, "Discard and Close"), tr(lang, "Cancel")];
                let choice = ask_choice(
                    self.hwnd,
                    lang,
                    dark,
                    "W10Wheel",
                    tr(lang, "Do you want to save your changes?"),
                    "",
                    StockIcon::Warning,
                    &buttons,
                    0,
                );
                match choice {
                    Some(0) => {
                        if self.try_apply() {
                            show_window(self.hwnd, SW_HIDE);
                        }
                    }
                    Some(1) => {
                        self.load_from_applied();
                        show_window(self.hwnd, SW_HIDE);
                    }
                    _ => {}
                }
            }
            // Why: on the status line, under it
            Err(_) => {
                let buttons = [tr(lang, "Discard and Close"), tr(lang, "Cancel")];
                let choice = ask_choice(
                    self.hwnd,
                    lang,
                    dark,
                    "W10Wheel",
                    tr(lang, "Discard changes and close?"),
                    tr(lang, "This configuration cannot be saved. Your changes will be lost."),
                    StockIcon::Warning,
                    &buttons,
                    1,
                );
                if choice == Some(0) {
                    self.load_from_applied();
                    show_window(self.hwnd, SW_HIDE);
                }
            }
        }
    }

    fn ctlcolor_label(&self, hdc: Handle, ctrl: Handle) -> isize {
        let p = &self.palette;
        let fg = if ctrl == self.status_lbl && !self.status_warn {
            p.muted_color
        } else {
            p.text_color
        };
        p.ctlcolor_label(hdc, fg, self.labels.contains(&ctrl))
    }

    /// The window, the card of the buttons, and the icons of the notes
    fn paint_background(&self, hdc: Handle) {
        if hdc.is_null() {
            return;
        }
        let dpi = self.dpi;
        let p = &self.palette;
        let mut rc = Rect::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rc);
        }
        p.fill_rect(hdc, rc.left, rc.top, rc.right, rc.bottom, p.bg_color);
        let border = if p.dark { p.panel_color } else { p.divider_color };
        let c = &self.card;
        p.fill_round_rect(hdc, (c.left, c.top, c.right, c.bottom), scale(8, dpi), p.panel_color, border);

        let icon_sz = scale(NOTE_ICON, dpi);
        let draw_note_icon = |label: Handle, icon: StockIcon| {
            if label.is_null() {
                return;
            }
            let mut r = Rect::default();
            unsafe {
                GetWindowRect(label, &mut r);
                MapWindowPoints(null_mut(), self.hwnd, &mut r, 2);
            }
            let x = r.left - scale(NOTE_ICON_GAP, dpi) - icon_sz;
            let y = r.top + ((r.bottom - r.top) - icon_sz) / 2;
            draw_icon(hdc, cached_stock_icon(icon, icon_sz), x, y, icon_sz);
        };
        draw_note_icon(self.admin_note, StockIcon::Warning);
        if self.status_warn {
            draw_note_icon(self.status_lbl, StockIcon::Warning);
        }
    }

    fn on_dpi_changed(&mut self, new_dpi: u32, suggested: &Rect) {
        self.dpi = new_dpi;
        self.font = create_ui_font(new_dpi, UiFontKind::Normal);
        self._icon_sm = create_app_icon(system_icon_size(new_dpi, true));
        self._icon_lg = create_app_icon(system_icon_size(new_dpi, false));
        if let Some(i) = &self._icon_sm {
            set_window_icon(self.hwnd, true, i.raw());
        }
        if let Some(i) = &self._icon_lg {
            set_window_icon(self.hwnd, false, i.raw());
        }
        self.tips.update_dpi(new_dpi);
        let font = self.font.as_ref().map_or(null_mut(), |f| f.raw());
        for &(hwnd, _) in &self.controls {
            set_font(hwnd, font);
        }
        self.set_combo_heights();
        move_window(
            self.hwnd,
            suggested.left,
            suggested.top,
            suggested.right - suggested.left,
            suggested.bottom - suggested.top,
        );
        self.layout();
    }

    fn apply_theme(&mut self, dark: bool) {
        self.palette = ThemePalette::new(dark);
        apply_window_dark_mode(self.hwnd, dark);
        for &(hwnd, theme) in &self.controls {
            apply_control_theme(hwnd, dark, theme);
        }
        self.tips.apply_theme(dark);
        redraw_window_all(self.hwnd, true);
    }
}

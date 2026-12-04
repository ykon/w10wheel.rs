//! The programs to exclude chosen among the open windows (Add from Window...), as the .NET version
//! (SettingsForm.askWindows) and the Java version (OpenWindowsDialog): a window by the icon of its
//! program, its title and its program (an app's name, or the file name of the .exe); several can be
//! chosen. The windows and the icons are looked up on a thread of their own (COM, STA, for the
//! shell), not to stop the dialog: listed once found (Refresh disabled meanwhile), and again by
//! Refresh, e.g. after the window of a program not listed is opened.
//!
//! As in .NET and Java, the windows are filtered by a text typed above the list (their title,
//! program or entry), and the entry of the window chosen (the full path, or the AUMID) is shown
//! under it: two windows of the same title and program name can be told apart.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};

use w10wheel::config::UiLanguage;
use w10wheel::locale::tr;
use w10wheel::wm_app::{DEFAULT_BUTTON_MESSAGE, WINDOWS_LISTED_MESSAGE};

use crate::apps::{OpenWindow, entry_icon, open_windows};
use crate::icons::{IconHandle, create_app_icon, system_icon_size};
use crate::theme::{
    ControlTheme, ThemePalette, apply_control_theme, apply_window_dark_mode,
    handle_dark_button_custom_draw, handle_owner_draw_window_item,
};
use crate::ui_win32::{
    BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CW_USEDEFAULT, ComApartment, EN_CHANGE,
    ES_AUTOHSCROLL, FontHandle, Handle, LB_ADDSTRING, LB_GETCARETINDEX, LB_GETSELCOUNT,
    LB_GETSELITEMS, LB_RESETCONTENT, LB_SETITEMHEIGHT, LB_SETSEL, LBN_SELCHANGE, LBS_EXTENDEDSEL,
    LBS_HASSTRINGS, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LBS_OWNERDRAWFIXED, SS_LEFT, UiFontKind,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DRAWITEM, WM_ERASEBKGND, WM_NCDESTROY, WM_NOTIFY, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_DISABLED, WS_EX_CONTROLPARENT, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    adjust_window_size, center_window, create_ui_font, create_window, def_window_proc,
    dialog_ids, dpi_for_window, enable_window, get_window_text, invalidate, measure_text_width,
    move_window, register_window_class, run_modal_loop, scale, send_msg, set_focus, set_font,
    set_user_data, set_window_icon, set_window_text, to_wide, user_data,
};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::System::SystemServices::{SS_NOPREFIX, SS_PATHELLIPSIS};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    self, BM_SETSTYLE, DM_GETDEFID, GetClientRect, GetDlgItem, IDC_ARROW, PostMessageW,
};

const CLASS: &str = "W10WheelWindowsDialog";
const ID_LIST: u16 = 101;
const ID_REFRESH: u16 = 102;
const ID_FILTER: u16 = 103;
const LBN_DBLCLK: u16 = WindowsAndMessaging::LBN_DBLCLK as u16;
const LBN_SETFOCUS: u16 = WindowsAndMessaging::LBN_SETFOCUS as u16;
const LBN_KILLFOCUS: u16 = WindowsAndMessaging::LBN_KILLFOCUS as u16;
const EN_SETFOCUS: u16 = WindowsAndMessaging::EN_SETFOCUS as u16;
const EN_KILLFOCUS: u16 = WindowsAndMessaging::EN_KILLFOCUS as u16;
const DC_HASDEFID: isize = WindowsAndMessaging::DC_HASDEFID as isize;
const BS_NOTIFY: u32 = WindowsAndMessaging::BS_NOTIFY as u32;
const BN_SETFOCUS: u16 = WindowsAndMessaging::BN_SETFOCUS as u16;

// The layout at 96 DPI: the filter (in its box), the headers of the columns, the list (in its box),
// the entry of the window chosen and the note under it, and Refresh on the left of the buttons, OK
// and Cancel on the right
const CLIENT_W: i32 = 600;
const CLIENT_H: i32 = 452;
const MARGIN: i32 = 12;
const FILTER_Y: i32 = 12;
const FILTER_H: i32 = 28;
const HEADER_Y: i32 = 48;
const LIST_Y: i32 = 72;
const LIST_H: i32 = 276;
const ENTRY_Y: i32 = 356;
const NOTE_Y: i32 = 380;
const BUTTON_Y: i32 = 412;
const BUTTON_H: i32 = 28;
const LINE_H: i32 = 20;
const ITEM_H: i32 = 24;
const ICON: i32 = 16;
// The padding in an item: before the icon, between it and the title, after the texts
const PAD: i32 = 6;

/// The windows found by a listing, and the icons of the programs that had none
struct Listed {
    id: u32,
    windows: Vec<OpenWindow>,
    icons: Vec<(String, IconHandle)>,
}

struct WindowsDialog {
    hwnd: Handle,
    dpi: u32,
    palette: ThemePalette,
    lang: UiLanguage,
    _font: Option<FontHandle>,
    filter_edit: Handle,
    list: Handle,
    program_lbl: Handle,
    entry_lbl: Handle,
    /// Drawn in gray: the headers of the columns, the note
    muted_lbls: Vec<Handle>,
    refresh_btn: Handle,
    ok_btn: Handle,
    /// The windows listed, those shown (their indices, as the filter keeps them), the icons of
    /// their programs (by entry, kept across Refresh), the width of their widest program, and where
    /// the program's column starts in an item
    windows: Vec<OpenWindow>,
    shown: Vec<usize>,
    icons: HashMap<String, IconHandle>,
    program_width: i32,
    program_left: i32,
    /// The last listing started (an earlier one is dropped), and the listings done (taken here)
    listing: u32,
    results: Arc<Mutex<Vec<Listed>>>,
    done: Cell<bool>,
    chosen: Vec<String>,
}

/// The programs of open windows chosen in a dialog titled `title`, modal to `owner` (the settings):
/// their entries (an app by its AUMID), none if canceled
pub(crate) fn ask_windows(owner: Handle, lang: UiLanguage, dark: bool, title: &str) -> Vec<String> {
    // No icon of the class: one made here would be destroyed with this call, the class kept for
    // the next dialogs. The window has its own icons, kept until it is destroyed.
    register_window_class(CLASS, windows_dialog_proc, IDC_ARROW, null_mut());
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let ex_style = WS_EX_CONTROLPARENT;
    let size_at = |dpi: u32| {
        adjust_window_size(style, ex_style, dpi, scale(CLIENT_W, dpi), scale(CLIENT_H, dpi))
    };
    let owner_dpi = if owner.is_null() { 96 } else { dpi_for_window(owner) };
    let (w, h) = size_at(owner_dpi);
    let hwnd = create_window(
        ex_style,
        CLASS,
        title,
        style,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        w,
        h,
        owner,
        0,
        null_mut(),
    );
    if hwnd.is_null() {
        return Vec::new();
    }
    // Made on the main display: moved onto the owner's first, laid out at the DPI of the display
    // it is on then (another than the owner's if it is across two displays)
    center_window(hwnd, owner);
    let dpi = dpi_for_window(hwnd);
    if dpi != owner_dpi {
        let (w, h) = size_at(dpi);
        move_window(hwnd, 0, 0, w, h);
        center_window(hwnd, owner);
    }
    let window_icons = [true, false].map(|small| {
        let icon = create_app_icon(system_icon_size(dpi, small));
        if let Some(icon) = &icon {
            set_window_icon(hwnd, small, icon.raw());
        }
        icon
    });
    apply_window_dark_mode(hwnd, dark);

    let mut dialog = Box::new(WindowsDialog {
        hwnd,
        dpi,
        palette: ThemePalette::new(dark),
        lang,
        _font: create_ui_font(dpi, UiFontKind::Normal),
        filter_edit: null_mut(),
        list: null_mut(),
        program_lbl: null_mut(),
        entry_lbl: null_mut(),
        muted_lbls: Vec::new(),
        refresh_btn: null_mut(),
        ok_btn: null_mut(),
        windows: Vec::new(),
        shown: Vec::new(),
        icons: HashMap::new(),
        program_width: 0,
        program_left: 0,
        listing: 0,
        results: Arc::new(Mutex::new(Vec::new())),
        done: Cell::new(false),
        chosen: Vec::new(),
    });
    set_user_data(hwnd, (&raw mut *dialog).cast::<WindowsDialog>());
    dialog.build();
    dialog.start_listing();
    set_focus(dialog.filter_edit);
    run_modal_loop(hwnd, owner, &dialog.done);
    drop(window_icons);
    std::mem::take(&mut dialog.chosen)
}

unsafe extern "system" fn windows_dialog_proc(
    hwnd: Handle,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let ptr = unsafe { user_data::<WindowsDialog>(hwnd) };
    if ptr.is_null() {
        return def_window_proc(hwnd, msg, wparam, lparam);
    }
    let d = unsafe { &mut *ptr };
    match msg {
        WM_ERASEBKGND => {
            d.paint_background(wparam as Handle);
            return 1;
        }
        WM_NOTIFY => {
            if let Some(res) = handle_dark_button_custom_draw(hwnd, lparam, d.dpi, &d.palette, true) {
                return res;
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let muted = d.muted_lbls.contains(&(lparam as Handle));
            return d.palette.handle_ctlcolor(wparam as Handle, msg, muted, false, false);
        }
        WM_DRAWITEM if wparam as u16 == ID_LIST => {
            let items: Vec<(Handle, &str, &str)> = d
                .shown
                .iter()
                .map(|&i| {
                    let w = &d.windows[i];
                    let icon = d.icons.get(&w.entry).map_or(null_mut(), |i| i.raw());
                    (icon, w.title.as_str(), w.program.as_str())
                })
                .collect();
            if handle_owner_draw_window_item(
                hwnd,
                lparam,
                d.dpi,
                &d.palette,
                &items,
                d.program_left,
                scale(ICON, d.dpi),
            ) {
                return 1;
            }
        }
        WINDOWS_LISTED_MESSAGE => {
            d.on_listed();
            return 0;
        }
        DEFAULT_BUTTON_MESSAGE => {
            d.update_default_button();
            return 0;
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as u16;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            d.on_command(id, code);
            return 0;
        }
        // The default button (OK), which IsDialogMessage makes the default again when the focus
        // leaves another button (Tab): without it, the last button with the focus stays drawn so
        DM_GETDEFID => {
            let (idok, _) = dialog_ids();
            return (DC_HASDEFID << 16) | idok as isize;
        }
        WM_CLOSE => {
            d.done.set(true);
            return 0;
        }
        WM_NCDESTROY => {
            set_user_data::<WindowsDialog>(hwnd, null_mut());
            return 0;
        }
        _ => {}
    }
    def_window_proc(hwnd, msg, wparam, lparam)
}

/// Whether a window is kept by the filter (lowercase): its title, program or entry has it, in any
/// case (str::to_lowercase, the comparison of Rust)
fn is_kept(window: &OpenWindow, filter: &str) -> bool {
    filter.is_empty()
        || [&window.title, &window.program, &window.entry]
            .iter()
            .any(|text| text.to_lowercase().contains(filter))
}

impl WindowsDialog {
    fn font(&self) -> Handle {
        self._font.as_ref().map_or(null_mut(), |f| f.raw())
    }

    fn label(&self, text: &str, x: i32, y: i32, w: i32, style: u32) -> Handle {
        let hwnd = create_window(
            0,
            "STATIC",
            text,
            WS_CHILD | WS_VISIBLE | SS_LEFT | style,
            x,
            y,
            w,
            scale(LINE_H, self.dpi),
            self.hwnd,
            0,
            null_mut(),
        );
        set_font(hwnd, self.font());
        hwnd
    }

    fn button(&self, text: &str, x: i32, w: i32, id: usize, style: u32) -> Handle {
        let hwnd = create_window(
            0,
            "BUTTON",
            text,
            // BS_NOTIFY: BN_SETFOCUS (update_default_button)
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_NOTIFY | style,
            x,
            scale(BUTTON_Y, self.dpi),
            w,
            scale(BUTTON_H, self.dpi),
            self.hwnd,
            id,
            null_mut(),
        );
        set_font(hwnd, self.font());
        apply_control_theme(hwnd, self.palette.dark, ControlTheme::Explorer);
        hwnd
    }

    /// The boxes drawn around the filter and the list: their rectangles in the client area
    fn filter_box(&self) -> (i32, i32, i32, i32) {
        let dpi = self.dpi;
        let left = scale(MARGIN, dpi)
            + measure_text_width(self.hwnd, self.font(), tr(self.lang, "Filter:"))
            + scale(8, dpi);
        (left, scale(FILTER_Y, dpi), scale(CLIENT_W - MARGIN, dpi), scale(FILTER_Y + FILTER_H, dpi))
    }

    fn list_box(&self) -> (i32, i32, i32, i32) {
        let dpi = self.dpi;
        (
            scale(MARGIN, dpi),
            scale(LIST_Y, dpi) - scale(2, dpi),
            scale(CLIENT_W - MARGIN, dpi),
            scale(LIST_Y + LIST_H, dpi) + scale(2, dpi),
        )
    }

    fn build(&mut self) {
        let dpi = self.dpi;
        let lang = self.lang;
        // The label first: it names the box after it (a screen reader)
        let (fl, ft, fr, fb) = self.filter_box();
        let line_y = ft + (fb - ft - scale(LINE_H, dpi)) / 2;
        self.label(tr(lang, "Filter:"), scale(MARGIN, dpi), line_y, fl - scale(MARGIN, dpi), 0);
        let inset = scale(6, dpi);
        self.filter_edit = create_window(
            0,
            "EDIT",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            fl + inset,
            line_y,
            fr - fl - 2 * inset,
            scale(LINE_H, dpi),
            self.hwnd,
            ID_FILTER as usize,
            null_mut(),
        );
        set_font(self.filter_edit, self.font());
        apply_control_theme(self.filter_edit, self.palette.dark, ControlTheme::Explorer);

        let (l, t, r, b) = self.list_box();
        let border = scale(2, dpi);
        // The title after the icon, as in the items
        let title_x = l + border + scale(PAD + ICON + PAD, dpi);
        let window_lbl = self.label(tr(lang, "Window"), title_x, scale(HEADER_Y, dpi), scale(200, dpi), 0);
        self.program_lbl = self.label(tr(lang, "Program"), r - scale(200, dpi), scale(HEADER_Y, dpi), scale(200, dpi), 0);

        self.list = create_window(
            0,
            "LISTBOX",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_TABSTOP
                | WS_VSCROLL
                | LBS_NOTIFY
                | LBS_EXTENDEDSEL
                | LBS_OWNERDRAWFIXED
                | LBS_HASSTRINGS
                | LBS_NOINTEGRALHEIGHT,
            l + border,
            t + border,
            r - l - 2 * border,
            b - t - 2 * border,
            self.hwnd,
            ID_LIST as usize,
            null_mut(),
        );
        set_font(self.list, self.font());
        apply_control_theme(self.list, self.palette.dark, ControlTheme::Explorer);
        send_msg(self.list, LB_SETITEMHEIGHT, 0, scale(ITEM_H, dpi) as isize);

        let width = scale(CLIENT_W - 2 * MARGIN, dpi);
        self.entry_lbl = self.label("", scale(MARGIN, dpi), scale(ENTRY_Y, dpi), width, SS_NOPREFIX | SS_PATHELLIPSIS);
        let note_lbl = self.label(
            tr(lang, "A program not listed: open its window, then Refresh"),
            scale(MARGIN, dpi),
            scale(NOTE_Y, dpi),
            width,
            0,
        );
        self.muted_lbls = vec![window_lbl, self.program_lbl, note_lbl];

        let measure = |key: &'static str| {
            (measure_text_width(self.hwnd, self.font(), tr(lang, key)) + scale(32, dpi)).max(scale(88, dpi))
        };
        let (idok, idcancel) = dialog_ids();
        let refresh_w = measure("Refresh");
        let ok_w = measure("OK");
        let cancel_w = measure("Cancel");
        let right = scale(CLIENT_W - MARGIN, dpi);
        let gap = scale(8, dpi);
        self.refresh_btn =
            self.button(tr(lang, "Refresh"), scale(MARGIN, dpi), refresh_w, ID_REFRESH as usize, BS_PUSHBUTTON);
        self.ok_btn = self.button(
            tr(lang, "OK"),
            right - cancel_w - gap - ok_w,
            ok_w,
            idok as usize,
            BS_DEFPUSHBUTTON | WS_DISABLED,
        );
        self.button(tr(lang, "Cancel"), right - cancel_w, cancel_w, idcancel as usize, BS_PUSHBUTTON);
        // As wide as its header until the windows are listed (e.g. a filter typed meanwhile), and
        // placed so from the first
        self.measure_programs();
        self.fit_columns();
    }

    fn paint_background(&self, hdc: Handle) {
        let p = &self.palette;
        p.erase_background(self.hwnd, hdc);
        let focus = unsafe { GetFocus() };
        for ((l, t, r, b), control) in [(self.filter_box(), self.filter_edit), (self.list_box(), self.list)] {
            p.fill_round_rect(hdc, (l, t, r, b), scale(6, self.dpi), p.surface_color, p.frame_border(true, focus == control));
        }
    }

    /// The windows listed (and the icons of their programs) on a thread of its own, posting
    /// WINDOWS_LISTED_MESSAGE once found
    fn start_listing(&mut self) {
        self.listing += 1;
        let id = self.listing;
        enable_window(self.refresh_btn, false);
        let known: HashSet<String> = self.icons.keys().cloned().collect();
        let results = Arc::clone(&self.results);
        let hwnd = self.hwnd as usize;
        let started = std::thread::Builder::new()
            .name("List windows".into())
            .spawn(move || {
                let _com = ComApartment::init();
                let windows = std::panic::catch_unwind(open_windows).unwrap_or_default();
                let mut seen = HashSet::new();
                let icons = windows
                    .iter()
                    .filter(|w| !known.contains(&w.entry) && seen.insert(w.entry.as_str()))
                    .filter_map(|w| {
                        let icon = std::panic::catch_unwind(|| entry_icon(&w.entry)).ok().flatten()?;
                        Some((w.entry.clone(), icon))
                    })
                    .collect();
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(Listed { id, windows, icons });
                unsafe { PostMessageW(hwnd as Handle, WINDOWS_LISTED_MESSAGE, 0, 0) };
            });
        if started.is_err() {
            enable_window(self.refresh_btn, true);
        }
    }

    /// A listing done: shown if it is the last one started (its icons kept anyway), none selected
    fn on_listed(&mut self) {
        let listed = std::mem::take(&mut *self.results.lock().unwrap_or_else(|e| e.into_inner()));
        for done in listed {
            for (entry, icon) in done.icons {
                self.icons.entry(entry).or_insert(icon);
            }
            if done.id == self.listing {
                self.windows = done.windows;
                self.measure_programs();
                self.show(&HashSet::new());
                enable_window(self.refresh_btn, true);
            }
        }
    }

    /// The windows kept by the filter shown, those of `selected` (their indices in `windows`) still
    /// selected. The strings of the items: their title and program, read by a screen reader and
    /// searched by the keys typed in the list.
    fn show(&mut self, selected: &HashSet<usize>) {
        let filter = get_window_text(self.filter_edit).trim().to_lowercase();
        self.shown = (0..self.windows.len())
            .filter(|&i| is_kept(&self.windows[i], &filter))
            .collect();
        send_msg(self.list, LB_RESETCONTENT, 0, 0);
        for (row, &i) in self.shown.iter().enumerate() {
            let w = &self.windows[i];
            let text = to_wide(&format!("{} - {}", w.title, w.program));
            send_msg(self.list, LB_ADDSTRING, 0, text.as_ptr() as isize);
            if selected.contains(&i) {
                send_msg(self.list, LB_SETSEL, 1, row as isize);
            }
        }
        self.fit_columns();
        self.update_choice();
    }

    /// The program's column as wide as the programs of all the windows listed and its header:
    /// measured once a listing is done (the filter does not change it), and before the first (the
    /// header alone)
    fn measure_programs(&mut self) {
        let font = self.font();
        self.program_width = self
            .windows
            .iter()
            .map(|w| measure_text_width(self.hwnd, font, &w.program))
            .chain(std::iter::once(measure_text_width(self.hwnd, font, tr(self.lang, "Program"))))
            .max()
            .unwrap_or(0);
    }

    /// The program's column placed at the right of the list as it is now, the title the rest (at
    /// least half): again whenever the windows shown change, the vertical scroll bar shown or
    /// hidden by them
    fn fit_columns(&mut self) {
        let pad = scale(PAD, self.dpi);
        let mut client = RECT::default();
        unsafe { GetClientRect(self.list, &mut client) };
        let width = client.right - client.left;
        self.program_left = (width - self.program_width - 2 * pad).max(width / 2);
        let (l, _, r, _) = self.list_box();
        let x = l + scale(2, self.dpi) + self.program_left;
        move_window(self.program_lbl, x, scale(HEADER_Y, self.dpi), (r - x).max(0), scale(LINE_H, self.dpi));
        invalidate(self.list);
    }

    /// The windows selected: their indices in `windows`
    fn selected(&self) -> Vec<usize> {
        let count = send_msg(self.list, LB_GETSELCOUNT, 0, 0);
        if count <= 0 {
            return Vec::new();
        }
        let mut rows = vec![0i32; count as usize];
        let got = send_msg(self.list, LB_GETSELITEMS, rows.len(), rows.as_mut_ptr() as isize);
        rows.truncate(got.max(0) as usize);
        rows.into_iter().filter_map(|row| self.shown.get(row as usize).copied()).collect()
    }

    /// OK enabled with a window selected, and the entry it adds shown: of the one with the caret
    /// (the last clicked), else of the first selected
    fn update_choice(&self) {
        let selected = self.selected();
        enable_window(self.ok_btn, !selected.is_empty());
        // Enabled: the default button again (the dialog does not make a disabled one so)
        self.update_default_button();
        let caret = send_msg(self.list, LB_GETCARETINDEX, 0, 0);
        let at_caret = usize::try_from(caret).ok().and_then(|row| self.shown.get(row)).copied();
        let window = at_caret
            .filter(|i| selected.contains(i))
            .or_else(|| selected.first().copied());
        let entry = window.map_or("", |i| self.windows[i].entry.as_str());
        set_window_text(self.entry_lbl, entry);
    }

    fn buttons(&self) -> [Handle; 3] {
        let (_, idcancel) = dialog_ids();
        [self.refresh_btn, self.ok_btn, unsafe { GetDlgItem(self.hwnd, idcancel) }]
    }

    /// The default button set once the focus has moved (posted: after the keys of the dialog,
    /// IsDialogMessage, have set theirs, which this one replaces)
    fn update_default_button_later(&self) {
        unsafe { PostMessageW(self.hwnd, DEFAULT_BUTTON_MESSAGE, 0, 0) };
    }

    /// The button drawn as the default, as Enter chooses it: the one with the focus, else OK (as
    /// DM_GETDEFID gives it). Set at each move of the focus: the keys of the dialog set it so, not
    /// a click (on the filter, the list or a button), which moves the focus by itself.
    fn update_default_button(&self) {
        let focus = unsafe { GetFocus() };
        let buttons = self.buttons();
        let default = if buttons.contains(&focus) { focus } else { self.ok_btn };
        for button in buttons {
            let style = if button == default { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON };
            send_msg(button, BM_SETSTYLE, style as usize, 1);
        }
    }

    fn on_command(&mut self, id: u16, code: u16) {
        let (idok, idcancel) = dialog_ids();
        match id {
            ID_FILTER if code == EN_CHANGE => {
                let selected: HashSet<usize> = self.selected().into_iter().collect();
                self.show(&selected);
            }
            ID_LIST if code == LBN_SELCHANGE => self.update_choice(),
            ID_LIST if code == LBN_DBLCLK => self.choose(),
            // The boxes show the focus, the selected items are tinted more with it
            ID_LIST if code == LBN_SETFOCUS || code == LBN_KILLFOCUS => {
                invalidate(self.hwnd);
                invalidate(self.list);
                if code == LBN_SETFOCUS {
                    self.update_default_button_later();
                }
            }
            ID_FILTER if code == EN_SETFOCUS || code == EN_KILLFOCUS => {
                invalidate(self.hwnd);
                if code == EN_SETFOCUS {
                    self.update_default_button_later();
                }
            }
            // A button with the focus (BS_NOTIFY)
            _ if code == BN_SETFOCUS => self.update_default_button_later(),
            // Refresh is disabled while the windows are listed: the focus goes to the list
            ID_REFRESH if code == BN_CLICKED => {
                self.start_listing();
                set_focus(self.list);
            }
            x if x == idok as u16 && code == BN_CLICKED => self.choose(),
            x if x == idcancel as u16 && code == BN_CLICKED => self.done.set(true),
            _ => {}
        }
    }

    /// The entries of the windows selected (each once): none selected (e.g. Enter with the OK
    /// button disabled), nothing is done
    fn choose(&mut self) {
        let mut seen = HashSet::new();
        let chosen: Vec<String> = self
            .selected()
            .into_iter()
            .map(|i| &self.windows[i])
            .filter(|w| seen.insert(w.entry.as_str()))
            .map(|w| w.entry.clone())
            .collect();
        if !chosen.is_empty() {
            self.chosen = chosen;
            self.done.set(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filter_keeps_a_window_by_its_title_program_or_entry() {
        let w = OpenWindow {
            title: "タイトルなし - メモ帳".into(),
            entry: "aumid:Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
            program: "メモ帳".into(),
        };
        assert!(is_kept(&w, ""));
        assert!(is_kept(&w, "メモ"));
        assert!(is_kept(&w, "notepad"));
        assert!(!is_kept(&w, "calc"));
        let w = OpenWindow {
            title: "Readme.ja.txt - Visual Studio Code".into(),
            entry: "C:\\Users\\a\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe".into(),
            program: "Code.exe".into(),
        };
        assert!(is_kept(&w, "readme"));
        assert!(is_kept(&w, "code.exe"));
        assert!(is_kept(&w, "appdata"));
    }
}

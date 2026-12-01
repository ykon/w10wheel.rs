//! The programs to exclude chosen among the open windows (Add from Window...), as the .NET version
//! (SettingsForm.askWindows) and the Java version (OpenWindowsDialog): a window by the icon of its
//! program, its title and its program (an app's name, or the file name of the .exe); several can be
//! chosen. The windows and the icons are looked up on a thread of their own (COM, STA, for the
//! shell), not to stop the dialog: listed once found (Refresh disabled meanwhile), and again by
//! Refresh, e.g. after the window of a program not listed is opened.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use w10wheel::config::UiLanguage;
use w10wheel::locale::tr;
use w10wheel::wm_app::WINDOWS_LISTED_MESSAGE;

use crate::apps::{OpenWindow, entry_icon, open_windows};
use crate::icons::{IconHandle, create_app_icon, system_icon_size};
use crate::list_search::ListSearch;
use crate::theme::{
    ControlTheme, ThemePalette, apply_control_theme, apply_window_dark_mode,
    handle_dark_button_custom_draw, handle_owner_draw_window_item,
};
use crate::ui_win32::{
    BN_CLICKED, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CW_USEDEFAULT, ComApartment, FontHandle, Handle,
    LB_ADDSTRING, LB_GETCARETINDEX, LB_GETSEL, LB_GETSELCOUNT, LB_GETSELITEMS,
    LB_RESETCONTENT, LB_SETANCHORINDEX, LB_SETCARETINDEX, LB_SETITEMHEIGHT, LB_SETSEL,
    LBN_SELCHANGE, LBS_EXTENDEDSEL, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LBS_OWNERDRAWFIXED,
    LBS_WANTKEYBOARDINPUT, Rect, SS_LEFT, UiFontKind, WM_CHARTOITEM, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DRAWITEM,
    WM_ERASEBKGND, WM_NCDESTROY, WM_NOTIFY, WM_VKEYTOITEM, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN,
    WS_DISABLED, WS_EX_CONTROLPARENT, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
    adjust_window_size, center_window, create_ui_font, create_window, def_window_proc,
    dialog_ids, dpi_for_window, enable_window, invalidate, measure_text_width, move_window,
    register_window_class, run_modal_loop, scale, send_msg, set_focus, set_font, set_user_data,
    set_window_icon, user_data,
};

const CLASS: &str = "W10WheelWindowsDialog";
const IDC_ARROW: usize = 32512;
const ID_LIST: u16 = 101;
const ID_REFRESH: u16 = 102;
const LBN_DBLCLK: u16 = 2;
const LBN_SETFOCUS: u16 = 4;
const LBN_KILLFOCUS: u16 = 5;

// The layout at 96 DPI: the headers of the columns, the list (in its box), the note under it, and
// Refresh on the left of the buttons, OK and Cancel on the right
const CLIENT_W: i32 = 600;
const CLIENT_H: i32 = 416;
const MARGIN: i32 = 12;
const HEADER_Y: i32 = 12;
const LIST_Y: i32 = 36;
const LIST_H: i32 = 300;
const NOTE_Y: i32 = 344;
const BUTTON_Y: i32 = 376;
const BUTTON_H: i32 = 28;
const ITEM_H: i32 = 24;
const ICON: i32 = 16;
// The padding in an item: before the icon, between it and the title, after the texts
const PAD: i32 = 6;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn GetFocus() -> Handle;
    fn PostMessageW(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> i32;
}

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
    list: Handle,
    program_lbl: Handle,
    note_lbl: Handle,
    header_lbls: Vec<Handle>,
    refresh_btn: Handle,
    ok_btn: Handle,
    /// The windows listed, the icons of their programs (by entry, kept across Refresh), and where
    /// the program's column starts in an item
    windows: Vec<OpenWindow>,
    icons: HashMap<String, IconHandle>,
    program_left: i32,
    /// The last listing started (an earlier one is dropped), and the listings done (taken here)
    listing: u32,
    results: Arc<Mutex<Vec<Listed>>>,
    search: ListSearch,
    done: Cell<bool>,
    chosen: Vec<String>,
}

/// The programs of open windows chosen in a dialog modal to `owner` (the settings): their entries
/// (an app by its AUMID), none if canceled
pub(crate) fn ask_windows(owner: Handle, lang: UiLanguage, dark: bool) -> Vec<String> {
    let class_icon = create_app_icon(system_icon_size(96, true));
    register_window_class(
        CLASS,
        windows_dialog_proc,
        IDC_ARROW,
        class_icon.as_ref().map_or(null_mut(), |i| i.raw()),
    );
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
    let ex_style = WS_EX_CONTROLPARENT;
    let owner_dpi = if owner.is_null() { 96 } else { dpi_for_window(owner) };
    let (w, h) = adjust_window_size(
        style,
        ex_style,
        owner_dpi,
        scale(CLIENT_W, owner_dpi),
        scale(CLIENT_H, owner_dpi),
    );
    let hwnd = create_window(
        ex_style,
        CLASS,
        tr(lang, "Select windows to exclude"),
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
    // On a display of another DPI than the owner's: its size there
    let dpi = dpi_for_window(hwnd);
    if dpi != owner_dpi {
        let (w, h) = adjust_window_size(style, ex_style, dpi, scale(CLIENT_W, dpi), scale(CLIENT_H, dpi));
        move_window(hwnd, 0, 0, w, h);
    }
    let window_icon = create_app_icon(system_icon_size(dpi, true));
    if let Some(icon) = &window_icon {
        set_window_icon(hwnd, true, icon.raw());
    }
    apply_window_dark_mode(hwnd, dark);
    center_window(hwnd, owner);

    let mut dialog = Box::new(WindowsDialog {
        hwnd,
        dpi,
        palette: ThemePalette::new(dark),
        lang,
        _font: create_ui_font(dpi, UiFontKind::Normal),
        list: null_mut(),
        program_lbl: null_mut(),
        note_lbl: null_mut(),
        header_lbls: Vec::new(),
        refresh_btn: null_mut(),
        ok_btn: null_mut(),
        windows: Vec::new(),
        icons: HashMap::new(),
        program_left: 0,
        listing: 0,
        results: Arc::new(Mutex::new(Vec::new())),
        search: ListSearch::default(),
        done: Cell::new(false),
        chosen: Vec::new(),
    });
    set_user_data(hwnd, (&raw mut *dialog).cast::<WindowsDialog>());
    dialog.build();
    dialog.start_listing();
    set_focus(dialog.list);
    run_modal_loop(hwnd, owner, &dialog.done);
    drop(window_icon);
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
            let ctrl = lparam as Handle;
            let muted = ctrl == d.note_lbl || d.header_lbls.contains(&ctrl);
            return d.palette.handle_ctlcolor(wparam as Handle, msg, muted, false, false);
        }
        WM_DRAWITEM if wparam as u16 == ID_LIST => {
            let items: Vec<(Handle, &str, &str)> = d
                .windows
                .iter()
                .map(|w| {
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
        // The keys typed search the titles (the list has no strings of its own)
        WM_VKEYTOITEM if lparam as Handle == d.list => {
            let vk = (wparam & 0xFFFF) as u32;
            if vk == 0x20 && d.search.is_searching(Instant::now()) {
                return -2;
            }
            if (0x21..=0x28).contains(&vk) {
                d.search.end();
            }
            return -1;
        }
        WM_CHARTOITEM if lparam as Handle == d.list => {
            if let Some(key) = char::from_u32((wparam & 0xFFFF) as u32) {
                d.on_char(key);
            }
            return -2;
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as u16;
            let code = ((wparam >> 16) & 0xFFFF) as u16;
            d.on_command(id, code);
            return 0;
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

impl WindowsDialog {
    fn font(&self) -> Handle {
        self._font.as_ref().map_or(null_mut(), |f| f.raw())
    }

    fn label(&self, text: &str, x: i32, y: i32, w: i32) -> Handle {
        let hwnd = create_window(
            0,
            "STATIC",
            text,
            WS_CHILD | WS_VISIBLE | SS_LEFT,
            x,
            y,
            w,
            scale(20, self.dpi),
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
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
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

    /// The list's rectangle in the client area (its box drawn around it)
    fn list_rect(&self) -> (i32, i32, i32, i32) {
        let dpi = self.dpi;
        (
            scale(MARGIN, dpi) + scale(2, dpi),
            scale(LIST_Y, dpi),
            scale(CLIENT_W - MARGIN, dpi) - scale(2, dpi),
            scale(LIST_Y + LIST_H, dpi),
        )
    }

    fn build(&mut self) {
        let dpi = self.dpi;
        let lang = self.lang;
        let (l, t, r, b) = self.list_rect();
        // The title after the icon, as in the items
        let title_x = l + scale(PAD + ICON + PAD, dpi);
        let window_lbl = self.label(tr(lang, "Window"), title_x, scale(HEADER_Y, dpi), scale(200, dpi));
        self.program_lbl = self.label(tr(lang, "Program"), r - scale(200, dpi), scale(HEADER_Y, dpi), scale(200, dpi));
        self.header_lbls = vec![window_lbl, self.program_lbl];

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
                | LBS_WANTKEYBOARDINPUT
                | LBS_NOINTEGRALHEIGHT,
            l,
            t,
            r - l,
            b - t,
            self.hwnd,
            ID_LIST as usize,
            null_mut(),
        );
        set_font(self.list, self.font());
        apply_control_theme(self.list, self.palette.dark, ControlTheme::Explorer);
        send_msg(self.list, LB_SETITEMHEIGHT, 0, scale(ITEM_H, dpi) as isize);

        self.note_lbl = self.label(
            tr(lang, "A program not listed: open its window, then Refresh"),
            scale(MARGIN, dpi),
            scale(NOTE_Y, dpi),
            scale(CLIENT_W - 2 * MARGIN, dpi),
        );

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
    }

    fn paint_background(&self, hdc: Handle) {
        let p = &self.palette;
        p.erase_background(self.hwnd, hdc);
        let (l, t, r, b) = self.list_rect();
        let border = scale(2, self.dpi);
        let focused = unsafe { GetFocus() } == self.list;
        p.fill_round_rect(
            hdc,
            (l - border, t - border, r + border, b + border),
            scale(6, self.dpi),
            p.surface_color,
            p.frame_border(true, focused),
        );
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

    /// A listing done: shown if it is the last one started (its icons kept anyway)
    fn on_listed(&mut self) {
        let listed = std::mem::take(&mut *self.results.lock().unwrap_or_else(|e| e.into_inner()));
        for done in listed {
            for (entry, icon) in done.icons {
                self.icons.entry(entry).or_insert(icon);
            }
            if done.id == self.listing {
                self.fill(done.windows);
                enable_window(self.refresh_btn, true);
            }
        }
    }

    fn fill(&mut self, windows: Vec<OpenWindow>) {
        self.windows = windows;
        self.search.end();
        send_msg(self.list, LB_RESETCONTENT, 0, 0);
        for i in 0..self.windows.len() {
            send_msg(self.list, LB_ADDSTRING, 0, i as isize);
        }
        // The program as wide as its texts and its header (the vertical scroll bar shown or
        // hidden by now), the title the rest, at least half
        let font = self.font();
        let pad = scale(PAD, self.dpi);
        let widest = self
            .windows
            .iter()
            .map(|w| measure_text_width(self.hwnd, font, &w.program))
            .chain(std::iter::once(measure_text_width(self.hwnd, font, tr(self.lang, "Program"))))
            .max()
            .unwrap_or(0);
        let mut client = Rect::default();
        unsafe { GetClientRect(self.list, &mut client) };
        let width = client.right - client.left;
        self.program_left = (width - widest - 2 * pad).max(width / 2);
        let (l, _, r, _) = self.list_rect();
        move_window(
            self.program_lbl,
            l + self.program_left,
            scale(HEADER_Y, self.dpi),
            (r - l - self.program_left).max(0),
            scale(20, self.dpi),
        );
        enable_window(self.ok_btn, false);
        invalidate(self.list);
    }

    fn selected(&self) -> Vec<usize> {
        let count = send_msg(self.list, LB_GETSELCOUNT, 0, 0);
        if count <= 0 {
            return Vec::new();
        }
        let mut indices = vec![0i32; count as usize];
        let got = send_msg(self.list, LB_GETSELITEMS, indices.len(), indices.as_mut_ptr() as isize);
        indices.truncate(got.max(0) as usize);
        indices.into_iter().map(|i| i as usize).collect()
    }

    fn on_command(&mut self, id: u16, code: u16) {
        let (idok, idcancel) = dialog_ids();
        match id {
            ID_LIST if code == LBN_SELCHANGE => {
                self.search.end();
                enable_window(self.ok_btn, !self.selected().is_empty());
            }
            ID_LIST if code == LBN_DBLCLK => self.choose(),
            ID_LIST if code == LBN_SETFOCUS || code == LBN_KILLFOCUS => {
                if code == LBN_KILLFOCUS {
                    self.search.end();
                }
                // The box shows the focus, the selected items are tinted more with it
                invalidate(self.hwnd);
                invalidate(self.list);
            }
            ID_REFRESH if code == BN_CLICKED => {
                self.start_listing();
                set_focus(self.list);
            }
            x if x == idok as u16 => self.choose(),
            x if x == idcancel as u16 => self.done.set(true),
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
            .filter_map(|i| self.windows.get(i))
            .filter(|w| seen.insert(w.entry.as_str()))
            .map(|w| w.entry.clone())
            .collect();
        if !chosen.is_empty() {
            self.chosen = chosen;
            self.done.set(true);
        }
    }

    /// A character typed in the list: the next window whose title starts with the keys typed,
    /// selected alone (as the list of the excluded programs)
    fn on_char(&mut self, key: char) {
        let now = Instant::now();
        if key.is_control() || (key == ' ' && !self.search.is_searching(now)) {
            return;
        }
        let titles: Vec<&str> = self.windows.iter().map(|w| w.title.as_str()).collect();
        let caret = send_msg(self.list, LB_GETCARETINDEX, 0, 0).max(0) as usize;
        let caret_selected = send_msg(self.list, LB_GETSEL, caret, 0) > 0;
        if let Some(i) = self.search.type_key(key, now, &titles, caret, caret_selected) {
            send_msg(self.list, LB_SETSEL, 0, -1);
            send_msg(self.list, LB_SETSEL, 1, i as isize);
            send_msg(self.list, LB_SETANCHORINDEX, i, 0);
            send_msg(self.list, LB_SETCARETINDEX, i, 0);
            enable_window(self.ok_btn, true);
        }
    }
}

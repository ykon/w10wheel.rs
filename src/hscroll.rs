//! H-Scroll Compatibility: the horizontal scroll of a program that ignores WM_MOUSEHWHEEL (e.g. the
//! file list of Explorer), in its list (`ListKind::HScroll`), is sent to a scroll bar as
//! WM_HSCROLL, as .NET (Windows.initHScroll) and Java do. The scroll bar is found when scroll mode
//! starts (`HScroll::find`), and the deltas of the horizontal wheel are then posted to it as lines
//! (`HScroll::send`), on the hook thread. Only the styles and the windows are read: no message is
//! sent (to a program that may not answer).

use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use crate::program_list::ProgramMatcher;
use crate::sender::Point;
use crate::win32::{self, Handle};

const GWL_STYLE: i32 = -16;
const GA_PARENT: u32 = 1;
const GA_ROOT: u32 = 2;
/// A scroll bar of the window (shown), disabled; of a ScrollBar control: vertical, a size box or
/// grip (at the corner of a window, no scroll bar), else horizontal
const WS_HSCROLL: isize = 0x0010_0000;
const WS_DISABLED: isize = 0x0800_0000;
const SBS_VERT: isize = 0x0001;
const SBS_SIZEBOX: isize = 0x0008;
const SBS_SIZEGRIP: isize = 0x0010;
const WM_HSCROLL: u32 = 0x0114;
const SB_LINELEFT: usize = 0;
const SB_LINERIGHT: usize = 1;
const SB_PAGELEFT: usize = 2;
const SB_PAGERIGHT: usize = 3;
const SB_ENDSCROLL: usize = 8;
/// The characters scrolled by a notch of the horizontal wheel (WHEEL_PAGESCROLL: a page)
const SPI_GETWHEELSCROLLCHARS: u32 = 0x006C;
const WHEEL_PAGESCROLL: u32 = u32::MAX;
const WHEEL_DELTA: i64 = 120;
/// No more characters a notch: more would post many messages by a move, on the hook thread
const CHARS_MAX: u32 = 100;
/// Its default, if Windows' setting cannot be read
const DEFAULT_CHARS: u32 = 3;
/// The lines (pages) posted for a move (Real Wheel Mode sends its notches together): no more, the
/// others dropped (a large delta, e.g. of a large multiplier of the custom table, would post
/// thousands, filling the queue of the window, SB_ENDSCROLL not posted, on the hook thread)
const LINES_MAX: i64 = 100;
const CLASS_NAME_LEN: usize = 64;

/// A rectangle of the screen: right and bottom out of it
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// The part of both, None if they do not overlap
    fn intersect(self, other: Rect) -> Option<Rect> {
        let r = Rect {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (r.left < r.right && r.top < r.bottom).then_some(r)
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    fn IsWindowVisible(hwnd: Handle) -> i32;
    fn RealGetWindowClassW(hwnd: Handle, class_name: *mut u16, max_count: u32) -> u32;
    fn GetAncestor(hwnd: Handle, flags: u32) -> Handle;
    fn FindWindowExW(
        parent: Handle,
        child_after: Handle,
        class: *const u16,
        window: *const u16,
    ) -> Handle;
    fn GetWindowRect(hwnd: Handle, rect: *mut Rect) -> i32;
    fn GetWindowInfo(hwnd: Handle, info: *mut WindowInfo) -> i32;
    fn PostMessageW(hwnd: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, pv_param: *mut c_void, win_ini: u32) -> i32;
}

/// A window's rectangles on the screen (GetWindowInfo): rc_client, its client area (where its
/// children are shown), its left the smaller for a right-to-left window too (ClientToScreen gives
/// the right edge of a mirrored window: WS_EX_LAYOUTRTL)
#[repr(C)]
#[derive(Default)]
struct WindowInfo {
    cb_size: u32,
    rc_window: Rect,
    rc_client: Rect,
    style: u32,
    ex_style: u32,
    window_status: u32,
    cx_window_borders: u32,
    cy_window_borders: u32,
    atom_window_type: u16,
    creator_version: u16,
}

/// The window posted WM_HSCROLL: the one with a scroll bar of its own (bar 0), or the parent of a
/// ScrollBar control (bar: that control)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub hwnd: usize,
    pub bar: usize,
}

/// What the scroll bar is looked for in: Windows, or a fake in the tests
pub(crate) trait BarWindows {
    /// Its style (GWL_STYLE)
    fn style(&self, hwnd: usize) -> isize;
    /// Shown, its parents too
    fn is_visible(&self, hwnd: usize) -> bool;
    /// Of the class ScrollBar: the real one (RealGetWindowClass), also for a superclass of it (e.g.
    /// the HScrollBar of WinForms)
    fn is_scroll_bar(&self, hwnd: usize) -> bool;
    /// Its parent (GA_PARENT: the desktop for a top-level window), 0 if none
    fn parent(&self, hwnd: usize) -> usize;
    /// Its top-level window (GA_ROOT)
    fn root(&self, hwnd: usize) -> usize;
    /// Its children (not theirs)
    fn children(&self, hwnd: usize) -> Vec<usize>;
    /// Its rectangle on the screen, None if it cannot be read
    fn rect(&self, hwnd: usize) -> Option<Rect>;
    /// The same of its client area (not its title bar and frame: its children are shown only in it)
    fn client_rect(&self, hwnd: usize) -> Option<Rect>;
}

/// A horizontal ScrollBar control (not a size box or grip), enabled and shown, of some size (not
/// folded to none, shown still)
fn is_hscroll_bar(windows: &impl BarWindows, hwnd: usize) -> bool {
    let style = windows.style(hwnd);
    windows.is_scroll_bar(hwnd)
        && style & (SBS_VERT | SBS_SIZEBOX | SBS_SIZEGRIP) == 0
        && style & WS_DISABLED == 0
        && windows.is_visible(hwnd)
        && windows
            .rect(hwnd)
            .is_some_and(|r| r.left < r.right && r.top < r.bottom)
}

/// The scroll bar that H-Scroll Compatibility scrolls for `hwnd` (the window under the cursor, that
/// WM_MOUSEHWHEEL would go to), None if none is certain: its own horizontal scroll bar (WS_HSCROLL,
/// e.g. a tree view), the window itself if it is a horizontal ScrollBar control (the cursor on
/// it), else the only horizontal ScrollBar control in its children and theirs, not out of them
/// (e.g. the file list of Explorer: DirectUIHWND > CtrlNotifySink > ScrollBar, besides a vertical
/// one). None if there are more (e.g. panes, each with its scroll bar: which one is the cursor's
/// is not looked for), nor deeper (a window around panes), nor around it.
pub(crate) fn target_of(windows: &impl BarWindows, hwnd: usize) -> Option<Target> {
    // Its parent gets the messages: none if it has none (e.g. destroyed: PostMessage to no window
    // posts to the thread itself, and succeeds), or if it is a top-level window
    let bar_control = |bar: usize| {
        let parent = windows.parent(bar);
        (parent != 0 && windows.root(bar) != bar).then_some(Target { hwnd: parent, bar })
    };
    // Not out of the windows it is in (`around`, up to the top-level window: hidden by them, shown
    // still to IsWindowVisible): its rectangle cut by their client areas (a child is shown only in its
    // parent's: not in its title bar or frame), something is left (not only overlapping each, e.g.
    // over a parent out of hwnd and hwnd, not where they overlap)
    let is_in = |around: &[usize], bar: usize| {
        let Some(rect) = windows.rect(bar) else {
            return false;
        };
        around
            .iter()
            .try_fold(rect, |r, &w| windows.client_rect(w).and_then(|wr| r.intersect(wr)))
            .is_some()
    };
    // In the children of hwnd, and in theirs if they are shown (in a child hidden, none is).
    // Hidden by the parents of hwnd too (e.g. a pane out of the client area of its parent).
    let only_bar_in = || {
        let children = windows.children(hwnd);
        // hwnd and its parents, up to a top-level window: not the desktop (its parent, of the
        // primary screen only)
        let mut up = vec![hwnd];
        let mut at = hwnd;
        while windows.root(at) != at {
            let parent = windows.parent(at);
            if parent == 0 {
                break;
            }
            up.push(parent);
            at = parent;
        }
        let mut bars: Vec<usize> = children
            .iter()
            .copied()
            .filter(|&b| is_hscroll_bar(windows, b) && is_in(&up, b))
            .collect();
        for &child in children.iter().filter(|&&c| windows.is_visible(c)) {
            let around: Vec<usize> = std::iter::once(child).chain(up.iter().copied()).collect();
            bars.extend(
                windows
                    .children(child)
                    .into_iter()
                    .filter(|&b| is_hscroll_bar(windows, b) && is_in(&around, b)),
            );
        }
        match bars.as_slice() {
            [bar] => bar_control(*bar),
            _ => None,
        }
    };

    if hwnd == 0 {
        None
    } else if windows.style(hwnd) & WS_HSCROLL != 0 {
        Some(Target { hwnd, bar: 0 })
    } else if is_hscroll_bar(windows, hwnd) {
        bar_control(hwnd)
    } else {
        only_bar_in()
    }
}

/// The characters (lines) scrolled by a notch (WHEEL_DELTA), as set in Windows, and the delta
/// times them not scrolled yet (less than a line): as a window scrolls for WM_MOUSEHWHEEL. A page
/// a notch instead if Windows is set so (WHEEL_PAGESCROLL), and no more than CHARS_MAX characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Lines {
    chars: i64,
    page: bool,
    /// In i64: a large delta (e.g. of a large multiplier of the custom table) times the
    /// characters is more than an i32 (its sign would turn)
    rest: i64,
}

impl Lines {
    pub(crate) fn new(setting: u32) -> Self {
        let page = setting == WHEEL_PAGESCROLL;
        Self {
            chars: if page { 1 } else { i64::from(setting.min(CHARS_MAX)) },
            page,
            rest: 0,
        }
    }

    /// The lines (pages) of `count` deltas of the horizontal wheel (as WM_MOUSEHWHEEL: positive to
    /// the right), the rest kept for the next ones, no more than LINES_MAX (the others dropped). The
    /// rest of the other direction is dropped.
    pub(crate) fn add(&mut self, delta: i32, count: u32) -> i64 {
        if (self.rest > 0 && delta < 0) || (self.rest < 0 && delta > 0) {
            self.rest = 0;
        }
        let units = i64::from(delta).saturating_mul(i64::from(count)).saturating_mul(self.chars);
        self.rest = self.rest.saturating_add(units);
        let lines = self.rest / WHEEL_DELTA;
        self.rest -= lines * WHEEL_DELTA;
        lines.clamp(-LINES_MAX, LINES_MAX)
    }

    /// The request of WM_HSCROLL for these lines
    fn code(&self, lines: i64) -> usize {
        match (lines > 0, self.page) {
            (true, false) => SB_LINERIGHT,
            (false, false) => SB_LINELEFT,
            (true, true) => SB_PAGERIGHT,
            (false, true) => SB_PAGELEFT,
        }
    }
}

/// What became of the deltas (`HScroll::send`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    /// Their lines posted (or none to post yet)
    Posted,
    /// Not all posted (or not the end of the scroll): the rest of the scroll goes as
    /// WM_MOUSEHWHEEL, and so do `unposted` of the deltas, those none of whose lines was posted
    /// (each an input). Not a delta some of whose lines were: the window would scroll twice (if it
    /// takes WM_MOUSEHWHEEL too), its lines not posted are dropped.
    Stopped { unposted: u32 },
}

/// The scroll bar of a scroll mode, and its lines
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HScroll {
    target: Target,
    lines: Lines,
}

impl HScroll {
    /// When scroll mode starts at `point`: the scroll bar of the window there if it is of a
    /// program in the list (found once: the window in the list is the one scrolled), else None
    /// (WM_MOUSEHWHEEL)
    pub(crate) fn find(point: Point, programs: &ProgramMatcher) -> Option<Self> {
        let hwnd = win32::listed_window_at(point, programs)?;
        let target = target_of(&Win32BarWindows, hwnd)?;
        Some(Self::new(target, wheel_scroll_chars()))
    }

    pub(crate) fn new(target: Target, chars_setting: u32) -> Self {
        Self {
            target,
            lines: Lines::new(chars_setting),
        }
    }

    /// `count` deltas of the horizontal wheel (more than one: the notches of a move in Real Wheel
    /// Mode) posted as the lines they make together, each SB_LINERIGHT or SB_LINELEFT (pages:
    /// SB_PAGERIGHT, SB_PAGELEFT), no more than LINES_MAX, then SB_ENDSCROLL. `post`: false if a
    /// message could not be posted (e.g. to a program of an administrator, W10Wheel not being
    /// one, or its queue full).
    pub(crate) fn send(
        &mut self,
        delta: i32,
        count: u32,
        mut post: impl FnMut(Target, usize) -> bool,
    ) -> Sent {
        let rest_before = if (self.lines.rest > 0) == (delta > 0) { self.lines.rest.abs() } else { 0 };
        let lines = self.lines.add(delta, count);
        if lines == 0 {
            return Sent::Posted;
        }
        let code = self.lines.code(lines);
        let all = lines.abs();
        let mut posted = 0;
        while posted < all && post(self.target, code) {
            posted += 1;
        }
        if posted == all {
            return if post(self.target, SB_ENDSCROLL) {
                Sent::Posted
            } else {
                Sent::Stopped { unposted: 0 }
            };
        }
        // The deltas some of whose lines were posted (each making its lines, in 120ths of a
        // line, after the rest before them), none if none was
        let of_delta = i64::from(delta).abs() * self.lines.chars;
        let started = if posted == 0 {
            0
        } else {
            (posted * WHEEL_DELTA - rest_before + of_delta - 1) / of_delta
        };
        Sent::Stopped {
            unposted: (i64::from(count) - started).clamp(0, i64::from(count)) as u32,
        }
    }

    /// The ScrollBar control destroyed (e.g. made again) or moved to another window: its parent
    /// still gets the messages (posted), and does nothing with them. Looked at for each move
    /// (GetAncestor: no message sent).
    pub(crate) fn is_gone(&self) -> bool {
        is_bar_gone(&Win32BarWindows, self.target)
    }
}

fn is_bar_gone(windows: &impl BarWindows, target: Target) -> bool {
    target.bar != 0 && windows.parent(target.bar) != target.hwnd
}

/// WM_HSCROLL posted to the window of a target
pub(crate) fn post(target: Target, code: usize) -> bool {
    unsafe { PostMessageW(target.hwnd as Handle, WM_HSCROLL, code, target.bar as isize) != 0 }
}

/// The characters scrolled by a notch of the horizontal wheel, as set in Windows
fn wheel_scroll_chars() -> u32 {
    let mut chars = 0u32;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLCHARS,
            0,
            (&mut chars as *mut u32).cast(),
            0,
        )
    };
    if ok != 0 { chars } else { DEFAULT_CHARS }
}

struct Win32BarWindows;

impl BarWindows for Win32BarWindows {
    fn style(&self, hwnd: usize) -> isize {
        unsafe { GetWindowLongPtrW(hwnd as Handle, GWL_STYLE) }
    }

    fn is_visible(&self, hwnd: usize) -> bool {
        unsafe { IsWindowVisible(hwnd as Handle) != 0 }
    }

    fn is_scroll_bar(&self, hwnd: usize) -> bool {
        let mut buf = [0u16; CLASS_NAME_LEN];
        let len = unsafe { RealGetWindowClassW(hwnd as Handle, buf.as_mut_ptr(), buf.len() as u32) };
        let name = &buf[..(len as usize).min(buf.len())];
        String::from_utf16_lossy(name).eq_ignore_ascii_case("ScrollBar")
    }

    fn parent(&self, hwnd: usize) -> usize {
        unsafe { GetAncestor(hwnd as Handle, GA_PARENT) as usize }
    }

    fn root(&self, hwnd: usize) -> usize {
        unsafe { GetAncestor(hwnd as Handle, GA_ROOT) as usize }
    }

    /// One after another by FindWindowEx (EnumChildWindows goes through all the windows in it),
    /// each once (the order may change meanwhile)
    fn children(&self, hwnd: usize) -> Vec<usize> {
        let mut children = Vec::new();
        if hwnd == 0 {
            return children;
        }
        let mut seen = HashSet::new();
        let mut after: Handle = null_mut();
        loop {
            let child = unsafe { FindWindowExW(hwnd as Handle, after, null(), null()) };
            if child.is_null() || !seen.insert(child as usize) {
                return children;
            }
            children.push(child as usize);
            after = child;
        }
    }

    fn rect(&self, hwnd: usize) -> Option<Rect> {
        let mut rect = Rect::default();
        (unsafe { GetWindowRect(hwnd as Handle, &mut rect) } != 0).then_some(rect)
    }

    /// By GetWindowInfo, not GetClientRect and ClientToScreen: of a right-to-left window
    /// (mirrored), that gives the right edge as its left
    fn client_rect(&self, hwnd: usize) -> Option<Rect> {
        let mut info = WindowInfo {
            cb_size: size_of::<WindowInfo>() as u32,
            ..Default::default()
        };
        (unsafe { GetWindowInfo(hwnd as Handle, &mut info) } != 0).then_some(info.rc_client)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const DESKTOP: usize = 1;
    const TOP: usize = 10;

    #[derive(Clone)]
    struct FakeWindow {
        parent: usize,
        style: isize,
        scroll_bar: bool,
        visible: bool,
        rect: Rect,
        /// Its client area: all of it unless set
        client: Option<Rect>,
    }

    /// Windows in a tree: their parent, style, class (ScrollBar or not), and rectangle
    #[derive(Default)]
    struct FakeWindows(HashMap<usize, FakeWindow>);

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    impl FakeWindows {
        /// A top-level window at 0, 0 - 1000, 1000
        fn new() -> Self {
            Self::default().window(TOP, DESKTOP, rect(0, 0, 1000, 1000))
        }

        fn window(mut self, hwnd: usize, parent: usize, rect: Rect) -> Self {
            self.0.insert(
                hwnd,
                FakeWindow { parent, style: 0, scroll_bar: false, visible: true, rect, client: None },
            );
            self
        }

        fn bar(mut self, hwnd: usize, parent: usize, style: isize, rect: Rect) -> Self {
            self = self.window(hwnd, parent, rect);
            let w = self.0.get_mut(&hwnd).unwrap();
            w.scroll_bar = true;
            w.style = style;
            self
        }

        fn styled(mut self, hwnd: usize, style: isize) -> Self {
            self.0.get_mut(&hwnd).unwrap().style = style;
            self
        }

        fn client(mut self, hwnd: usize, client: Rect) -> Self {
            self.0.get_mut(&hwnd).unwrap().client = Some(client);
            self
        }

        fn hidden(mut self, hwnd: usize) -> Self {
            self.0.get_mut(&hwnd).unwrap().visible = false;
            self
        }
    }

    impl BarWindows for FakeWindows {
        fn style(&self, hwnd: usize) -> isize {
            self.0.get(&hwnd).map_or(0, |w| w.style)
        }

        fn is_visible(&self, hwnd: usize) -> bool {
            let mut at = hwnd;
            while let Some(w) = self.0.get(&at) {
                if !w.visible {
                    return false;
                }
                at = w.parent;
            }
            true
        }

        fn is_scroll_bar(&self, hwnd: usize) -> bool {
            self.0.get(&hwnd).is_some_and(|w| w.scroll_bar)
        }

        fn parent(&self, hwnd: usize) -> usize {
            self.0.get(&hwnd).map_or(0, |w| w.parent)
        }

        fn root(&self, hwnd: usize) -> usize {
            let mut at = hwnd;
            while let Some(w) = self.0.get(&at) {
                if w.parent == DESKTOP || w.parent == 0 {
                    return at;
                }
                at = w.parent;
            }
            at
        }

        fn children(&self, hwnd: usize) -> Vec<usize> {
            let mut c: Vec<usize> =
                self.0.iter().filter(|(_, w)| w.parent == hwnd).map(|(&h, _)| h).collect();
            c.sort();
            c
        }

        fn rect(&self, hwnd: usize) -> Option<Rect> {
            self.0.get(&hwnd).map(|w| w.rect)
        }

        fn client_rect(&self, hwnd: usize) -> Option<Rect> {
            self.0.get(&hwnd).map(|w| w.client.unwrap_or(w.rect))
        }
    }

    // Explorer's file list: DirectUIHWND (20) > CtrlNotifySink (30, 31) > ScrollBar (40, 41)
    const LIST: usize = 20;
    const SINK_H: usize = 30;
    const SINK_V: usize = 31;
    const HBAR: usize = 40;
    const VBAR: usize = 41;

    fn explorer() -> FakeWindows {
        FakeWindows::new()
            .window(LIST, TOP, rect(0, 0, 800, 800))
            .window(SINK_H, LIST, rect(0, 780, 780, 800))
            .window(SINK_V, LIST, rect(780, 0, 800, 780))
            .bar(HBAR, SINK_H, 0, rect(0, 780, 780, 800))
            .bar(VBAR, SINK_V, SBS_VERT, rect(780, 0, 800, 780))
    }

    #[test]
    fn the_only_horizontal_scroll_bar_in_the_window_is_taken_its_parent_posted() {
        assert_eq!(target_of(&explorer(), LIST), Some(Target { hwnd: SINK_H, bar: HBAR }));
    }

    #[test]
    fn a_window_with_its_own_scroll_bar_gets_the_messages_itself() {
        let windows = explorer().styled(LIST, WS_HSCROLL);
        assert_eq!(target_of(&windows, LIST), Some(Target { hwnd: LIST, bar: 0 }));
    }

    #[test]
    fn the_cursor_on_a_horizontal_scroll_bar_posts_to_its_parent() {
        assert_eq!(target_of(&explorer(), HBAR), Some(Target { hwnd: SINK_H, bar: HBAR }));
        // A vertical one is not taken, nor is anything in it
        assert_eq!(target_of(&explorer(), VBAR), None);
    }

    #[test]
    fn more_than_one_horizontal_scroll_bar_is_not_certain() {
        // In the window itself and in a child
        let windows = explorer().bar(50, LIST, 0, rect(0, 0, 100, 20));
        assert_eq!(target_of(&windows, LIST), None);
    }

    #[test]
    fn a_scroll_bar_hidden_disabled_of_no_size_or_a_grip_is_not_taken() {
        let only = |windows: FakeWindows| target_of(&windows, LIST);
        assert_eq!(only(explorer().hidden(SINK_H)), None);
        assert_eq!(only(explorer().hidden(HBAR)), None);
        assert_eq!(only(explorer().styled(HBAR, WS_DISABLED)), None);
        assert_eq!(only(explorer().styled(HBAR, SBS_SIZEGRIP)), None);
        assert_eq!(only(explorer().styled(HBAR, SBS_SIZEBOX)), None);
        let folded = explorer().bar(HBAR, SINK_H, 0, rect(0, 780, 0, 800));
        assert_eq!(only(folded), None);
        // One of no size besides one shown: the one shown
        let both = explorer().bar(50, LIST, 0, rect(10, 10, 10, 30));
        assert_eq!(only(both), Some(Target { hwnd: SINK_H, bar: HBAR }));
    }

    #[test]
    fn a_scroll_bar_out_of_the_windows_it_is_in_is_not_taken() {
        // Out of its parent
        let out = explorer().bar(HBAR, SINK_H, 0, rect(0, 900, 780, 920));
        assert_eq!(target_of(&out, LIST), None);
        // Over both its parent and the window, not where they overlap
        let apart = explorer()
            .window(SINK_H, LIST, rect(700, 780, 900, 800))
            .bar(HBAR, SINK_H, 0, rect(600, 780, 800, 800))
            .window(LIST, TOP, rect(0, 0, 700, 800));
        assert_eq!(target_of(&apart, LIST), None);
    }

    #[test]
    fn a_scroll_bar_deeper_or_around_the_window_is_not_looked_for() {
        let deeper = explorer()
            .bar(HBAR, 60, 0, rect(0, 780, 780, 800))
            .window(60, SINK_H, rect(0, 780, 780, 800));
        assert_eq!(target_of(&deeper, LIST), None);
        // Beside it, in its parent
        let beside = FakeWindows::new()
            .window(LIST, TOP, rect(0, 0, 800, 780))
            .bar(HBAR, TOP, 0, rect(0, 780, 800, 800));
        assert_eq!(target_of(&beside, LIST), None);
    }

    #[test]
    fn a_top_level_scroll_bar_or_one_with_no_parent_gets_no_message() {
        let top = FakeWindows::default().bar(HBAR, DESKTOP, 0, rect(0, 0, 100, 20));
        assert_eq!(target_of(&top, HBAR), None);
        let orphan = FakeWindows::default().bar(HBAR, 0, 0, rect(0, 0, 100, 20));
        assert_eq!(target_of(&orphan, HBAR), None);
        assert_eq!(target_of(&explorer(), 0), None);
    }

    #[test]
    fn the_rest_of_a_line_is_kept_and_dropped_by_a_turn() {
        // 3 characters a notch (the default): 40 a line
        let mut lines = Lines::new(3);
        assert_eq!(lines.add(30, 1), 0);
        assert_eq!(lines.add(30, 1), 1);
        assert_eq!(lines.add(20, 1), 1);
        assert_eq!(lines.add(30, 1), 0);
        // A turn drops the rest of the other direction
        assert_eq!(lines.add(-30, 1), 0);
        assert_eq!(lines.add(-10, 1), -1);
        assert_eq!(lines.add(120, 1), 3);
    }

    #[test]
    fn a_page_a_notch_if_windows_is_set_so_and_no_more_than_100_characters() {
        let mut pages = Lines::new(WHEEL_PAGESCROLL);
        assert_eq!(pages.add(120, 1), 1);
        assert_eq!(pages.code(1), SB_PAGERIGHT);
        assert_eq!(pages.code(-1), SB_PAGELEFT);
        let mut many = Lines::new(1000);
        assert_eq!(many.add(120, 1), 100);
        assert_eq!(many.code(-1), SB_LINELEFT);
        let mut more = Lines::new(i32::MAX as u32 + 1);
        assert_eq!(more.add(-120, 1), -100);
        // A large delta keeps its direction, its lines no more than 100
        let mut large = Lines::new(2);
        assert_eq!(large.add(2_000_000_000, 1), 100);
        assert_eq!(large.add(-2_000_000_000, u32::MAX), -100);
        // The notches of a move together
        let mut notches = Lines::new(3);
        assert_eq!(notches.add(120, 40), 100);
        assert_eq!(notches.add(-120, 4), -12);
        let mut none = Lines::new(0);
        assert_eq!(none.add(120, 1), 0);
    }

    fn target() -> Target {
        Target { hwnd: SINK_H, bar: HBAR }
    }

    #[test]
    fn the_lines_are_posted_then_the_end_of_the_scroll() {
        let mut scroll = HScroll::new(target(), 3);
        let mut posts = Vec::new();
        let sent = scroll.send(120, 1, |t, code| {
            posts.push((t, code));
            true
        });
        assert_eq!(sent, Sent::Posted);
        let codes: Vec<usize> = posts.iter().map(|&(_, c)| c).collect();
        assert_eq!(codes, [SB_LINERIGHT, SB_LINERIGHT, SB_LINERIGHT, SB_ENDSCROLL]);
        assert!(posts.iter().all(|&(t, _)| t == target()));
        // Less than a line: nothing posted yet
        let sent = scroll.send(-20, 1, |_, _| panic!("posted"));
        assert_eq!(sent, Sent::Posted);
    }

    #[test]
    fn a_large_delta_or_the_notches_of_a_move_post_no_more_than_100_lines_and_one_end() {
        // 60000 times a notch (a multiplier of the custom table), 3 characters a notch
        let mut scroll = HScroll::new(target(), 3);
        let mut posts = Vec::new();
        assert_eq!(scroll.send(120 * 60000, 1, |_, code| { posts.push(code); true }), Sent::Posted);
        assert_eq!(posts.len(), 101);
        assert_eq!(posts.last(), Some(&SB_ENDSCROLL));
        // 40 notches of Real Wheel Mode: 120 lines, 100 posted
        posts.clear();
        assert_eq!(scroll.send(-120, 40, |_, code| { posts.push(code); true }), Sent::Posted);
        assert_eq!(posts.iter().filter(|&&c| c == SB_LINELEFT).count(), 100);
        assert_eq!(posts.iter().filter(|&&c| c == SB_ENDSCROLL).count(), 1);
    }

    #[test]
    fn the_deltas_none_of_whose_lines_were_posted_go_as_the_horizontal_wheel() {
        let mut scroll = HScroll::new(target(), 3);
        assert_eq!(scroll.send(120, 1, |_, _| false), Sent::Stopped { unposted: 1 });
        // Some posted: the delta not sent again
        let mut left = 2;
        let sent = scroll.send(120 * 10, 1, |_, _| {
            left -= 1;
            left >= 0
        });
        assert_eq!(sent, Sent::Stopped { unposted: 0 });
        // All the lines posted, not the end of the scroll
        let mut scroll = HScroll::new(target(), 3);
        let sent = scroll.send(120, 1, |_, code| code != SB_ENDSCROLL);
        assert_eq!(sent, Sent::Stopped { unposted: 0 });
        // 5 notches, 3 lines each: 4 lines posted, of the first 2 notches; the other 3 not
        let mut scroll = HScroll::new(target(), 3);
        let mut left = 4;
        let sent = scroll.send(120, 5, |_, _| {
            left -= 1;
            left >= 0
        });
        assert_eq!(sent, Sent::Stopped { unposted: 3 });
        // After a rest of 80 (2/3 of a line): 1 line posted, of it and the first notch; 3 lines
        // posted, of the first notch only (3 lines from 80: 120 * 3 - 80 = 280 of 360)
        for (lines, unposted) in [(1, 4), (3, 4), (4, 3)] {
            let mut scroll = HScroll::new(target(), 2);
            assert_eq!(scroll.send(40, 1, |_, _| panic!("posted")), Sent::Posted);
            let mut left = lines;
            let sent = scroll.send(180, 5, |_, _| {
                left -= 1;
                left >= 0
            });
            assert_eq!(sent, Sent::Stopped { unposted }, "{lines} lines posted");
        }
        // None posted: all of them
        let mut scroll = HScroll::new(target(), 3);
        assert_eq!(scroll.send(-120, 7, |_, _| false), Sent::Stopped { unposted: 7 });
    }

    #[test]
    fn a_scroll_bar_out_of_the_client_area_of_its_parent_is_hidden_and_not_counted() {
        // Another bar in the title bar of the window (out of its client area): only one shown
        let titled = explorer()
            .client(LIST, rect(0, 30, 800, 800))
            .bar(50, LIST, 0, rect(0, 0, 100, 20));
        assert_eq!(target_of(&titled, LIST), Some(Target { hwnd: SINK_H, bar: HBAR }));
        // In the client area of the window, out of that of its parent
        let framed = explorer().client(SINK_H, rect(0, 790, 780, 800));
        assert_eq!(target_of(&framed, LIST), Some(Target { hwnd: SINK_H, bar: HBAR }));
        let out = explorer().client(SINK_H, rect(0, 800, 780, 800));
        assert_eq!(target_of(&out, LIST), None);
    }

    #[test]
    fn a_scroll_bar_hidden_by_a_parent_of_the_window_is_not_counted() {
        // The window (a pane) out of the client area of its parent in part, another bar in that
        // part (hidden): the one shown, in part, is the only one
        let clipped = explorer()
            .client(TOP, rect(0, 0, 1000, 790))
            .bar(50, LIST, 0, rect(0, 792, 100, 800));
        assert_eq!(target_of(&clipped, LIST), Some(Target { hwnd: SINK_H, bar: HBAR }));
        // In a child of the window too
        let deeper = explorer()
            .client(TOP, rect(0, 0, 1000, 790))
            .window(60, LIST, rect(0, 790, 400, 800))
            .bar(61, 60, 0, rect(0, 792, 100, 800));
        assert_eq!(target_of(&deeper, LIST), Some(Target { hwnd: SINK_H, bar: HBAR }));
        // Not hidden by them: both counted
        let shown = explorer().bar(50, LIST, 0, rect(0, 792, 100, 800));
        assert_eq!(target_of(&shown, LIST), None);
    }

    #[test]
    fn a_scroll_bar_destroyed_or_moved_to_another_window_is_gone() {
        assert!(!is_bar_gone(&explorer(), target()));
        // Its own scroll bar: not a control
        assert!(!is_bar_gone(&explorer(), Target { hwnd: LIST, bar: 0 }));
        let destroyed = FakeWindows::new().window(LIST, TOP, rect(0, 0, 800, 800));
        assert!(is_bar_gone(&destroyed, target()));
        let moved = explorer().bar(HBAR, SINK_V, 0, rect(0, 780, 780, 800));
        assert!(is_bar_gone(&moved, target()));
    }
}

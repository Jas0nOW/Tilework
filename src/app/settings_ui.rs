//! The settings window: pages for general settings, programs that are not tiled and keyboard
//! shortcuts. Standard Windows controls (usable with the keyboard alone and by screen readers),
//! laid out for the DPI of its monitor. Every change applies and is saved at once. While it waits
//! for a new combination, the global shortcuts are released and a low-level keyboard hook reads
//! the keys, so combinations that Windows or other programs own reach Tilework and can be
//! reported instead of acting.

use super::ui::{self, checked, control, set_check, set_text, text_of, Builder, Fonts, Tone};
use super::{callback_guard, log, wide, About, App, APP};
use crate::config::Config;
use crate::hotkeys::{Action, Bindings, Capture, Outcome, Status, ACTIONS, COUNT};
use crate::platform::Win;
use crate::tree::Rect;
use std::cell::{Cell, RefCell};
use std::thread::LocalKey;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, NMHDR, TCIF_TEXT, TCITEMW, TCM_GETCURSEL, TCM_INSERTITEMW, TCM_SETCURSEL, TCN_SELCHANGE};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_NEXT, VK_PRIOR, VK_SHIFT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_CAPTURE: u32 = WM_APP + 20;
pub(super) const ID_ROW: usize = 1000; // + row * 3 + (0 keys, 1 clear, 2 default)
pub(super) const ID_LABEL: usize = 2000;
pub(super) const ID_STATUS: usize = 3000;
pub(super) const ID_RESET_KEYS: usize = 4000;
pub(super) const ID_INTRO: usize = 4001;
pub(super) const ID_TABS: usize = 4002;
pub(super) const ID_OK: usize = 1; // Enter
pub(super) const ID_CANCEL: usize = 2; // Esc and the Close button

pub(super) const ID_FOLLOW: usize = 5000;
pub(super) const ID_CHECK_UPDATES: usize = 5001;
pub(super) const ID_VERBOSE: usize = 5002;
pub(super) const ID_AUTOSTART: usize = 5003;
pub(super) const ID_AUTOSTART_NOTE: usize = 5004;
pub(super) const ID_RESET_ALL: usize = 5005;
pub(super) const ID_RESET_NOTE: usize = 5006;
pub(super) const ID_NUMBER: usize = 5100; // + field
pub(super) const ID_NUMBER_LABEL: usize = 5200;
pub(super) const ID_NUMBER_HINT: usize = 5300;
pub(super) const ID_EXCEPTIONS_INTRO: usize = 6000;
pub(super) const ID_EXCEPTIONS: usize = 6001;
pub(super) const ID_REMOVE: usize = 6002;
pub(super) const ID_ADD_LABEL: usize = 6003;
pub(super) const ID_ADD_NAME: usize = 6004;
pub(super) const ID_ADD: usize = 6005;
pub(super) const ID_ADD_HINT: usize = 6006;
pub(super) const ID_EXCLUDED_LABEL: usize = 6007;
pub(super) const ID_OPEN_LABEL: usize = 6008;
pub(super) const ID_OPEN: usize = 6009;
pub(super) const ID_ADD_OPEN: usize = 6010;

pub(super) const ID_ABOUT_TITLE: usize = 7000;
pub(super) const ID_ABOUT_TEXT: usize = 7001;
pub(super) const ID_ABOUT_UPDATE: usize = 7002;
pub(super) const ID_ABOUT_PROJECT: usize = 7003;
pub(super) const ID_ABOUT_RELEASES: usize = 7004;
pub(super) const ID_ABOUT_NOTE: usize = 7005;
pub(super) const ID_HELP_TITLE: usize = 7006;
pub(super) const ID_HELP_TEXT: usize = 7007;
pub(super) const ID_ABOUT_LOGS: usize = 7008;
pub(super) const ID_ABOUT_ISSUE: usize = 7009;
pub(super) const ID_ABOUT_PATH: usize = 7010;

pub(super) const ABOUT_PAGE: usize = 3;

pub(super) const PAGES: [&str; 4] = ["General", "Not tiled", "Shortcuts", "About"];

/// The number settings: config key, label, smallest and largest value.
pub(super) const NUMBERS: [(&str, &str, u64, u64); 4] = [
    ("focus_delay_ms", "Wait before focusing (milliseconds)", 50, 5000),
    ("border_width", "Frame around the focused window (pixels)", 1, 10),
    ("min_zone_width", "Smallest tile width (pixels)", 80, 1000),
    ("min_zone_height", "Smallest tile height (pixels)", 60, 1000),
];

const HELP_TEXT: &str = "Tilework writes what it does into a log. Window titles are left out unless you allow them on the General page. To report a problem, open the log folder and attach tilework.log. The command tilework.exe --dump lists the windows Tilework sees without moving them.";

const SHORTCUT_INTRO: &str = "Choose a shortcut, then press the new keys. Esc cancels, Delete removes the shortcut. Combinations with Ctrl, Alt or Win are possible.";

/// What one shortcut row shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) keys: String,
    pub(super) status: String,
    pub(super) problem: bool,
}

/// Everything the window shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct View {
    pub(super) follow_mouse: bool,
    pub(super) numbers: [String; 4],
    pub(super) check_updates: bool,
    pub(super) verbose_log: bool,
    /// `None` when this copy is not installed and cannot start with Windows.
    pub(super) autostart: Option<bool>,
    pub(super) excluded: Vec<String>,
    /// Programs that are open and tiled: (file name, what the list shows).
    pub(super) open: Vec<(String, String)>,
    pub(super) log_folder: String,
    pub(super) rows: Vec<Row>,
}

pub(super) fn rows(bindings: &Bindings, statuses: &[Status; COUNT]) -> Vec<Row> {
    (0..COUNT).map(|i| {
        let keys = bindings[i].map_or_else(|| "Not set".to_string(), |b| b.to_string());
        let status = match statuses[i] {
            Status::Off => String::new(),
            Status::Refused => "Not working: used by Windows or another app".to_string(),
            Status::SameAs(other) => format!("Not working: same keys as \"{}\"", other.label()),
            Status::Active => statuses.iter().position(|s| *s == Status::SameAs(ACTIONS[i]))
                .map_or_else(String::new, |j| format!("Also set for \"{}\"", ACTIONS[j].label())),
        };
        Row { keys, problem: statuses[i].is_problem(), status }
    }).collect()
}

fn number_hint(field: usize) -> String {
    let (key, _, min, max) = NUMBERS[field];
    format!("{min} to {max}, default {}", Config::default().value(key).unwrap_or_default())
}

/// A control as (id, place, page); controls without a page are always shown.
pub(super) type Item = (usize, Rect, Option<usize>);

/// Client size and every control of the window.
pub(super) fn layout(dpi: u32) -> ((i32, i32), Vec<Item>) {
    let r = |x, y, w, h| ui::at(dpi, x, y, w, h);
    let mut items = vec![(ID_TABS, r(8, 8, 880, 26), None), (ID_CANCEL, r(798, 464, 90, 28), None)];

    let general = Some(0);
    items.push((ID_FOLLOW, r(24, 50, 420, 24), general));
    for (i, y) in [82, 126, 158, 190].into_iter().enumerate() {
        items.push((ID_NUMBER_LABEL + i, r(if i == 0 { 44 } else { 24 }, y, if i == 0 { 260 } else { 280 }, 24), general));
        items.push((ID_NUMBER + i, r(312, y, 80, 24), general));
        items.push((ID_NUMBER_HINT + i, r(404, y, 300, 24), general));
    }
    items.push((ID_CHECK_UPDATES, r(24, 234, 420, 24), general));
    items.push((ID_VERBOSE, r(24, 266, 420, 24), general));
    items.push((ID_AUTOSTART, r(24, 298, 420, 24), general));
    items.push((ID_AUTOSTART_NOTE, r(44, 324, 600, 22), general));
    items.push((ID_RESET_ALL, r(24, 366, 260, 30), general));
    items.push((ID_RESET_NOTE, r(296, 370, 570, 22), general));

    let exceptions = Some(1);
    items.push((ID_EXCEPTIONS_INTRO, r(24, 46, 848, 24), exceptions));
    items.push((ID_EXCLUDED_LABEL, r(24, 76, 420, 22), exceptions));
    items.push((ID_EXCEPTIONS, r(24, 100, 420, 236), exceptions));
    items.push((ID_REMOVE, r(24, 344, 150, 28), exceptions));
    items.push((ID_OPEN_LABEL, r(456, 76, 416, 22), exceptions));
    items.push((ID_OPEN, r(456, 100, 416, 236), exceptions));
    items.push((ID_ADD_OPEN, r(456, 344, 150, 28), exceptions));
    items.push((ID_ADD_LABEL, r(24, 390, 170, 24), exceptions));
    items.push((ID_ADD_NAME, r(200, 390, 244, 24), exceptions));
    items.push((ID_ADD, r(456, 388, 150, 28), exceptions));
    items.push((ID_ADD_HINT, r(24, 424, 848, 22), exceptions));

    let about = Some(ABOUT_PAGE);
    items.push((ID_ABOUT_TITLE, r(24, 48, 500, 32), about));
    items.push((ID_ABOUT_TEXT, r(24, 84, 848, 24), about));
    items.push((ID_ABOUT_UPDATE, r(24, 118, 180, 30), about));
    items.push((ID_ABOUT_PROJECT, r(212, 118, 180, 30), about));
    items.push((ID_ABOUT_RELEASES, r(400, 118, 180, 30), about));
    items.push((ID_ABOUT_NOTE, r(24, 156, 848, 40), about));
    items.push((ID_HELP_TITLE, r(24, 206, 500, 32), about));
    items.push((ID_HELP_TEXT, r(24, 244, 640, 72), about));
    items.push((ID_ABOUT_LOGS, r(24, 328, 180, 30), about));
    items.push((ID_ABOUT_ISSUE, r(212, 328, 180, 30), about));
    items.push((ID_ABOUT_PATH, r(24, 366, 848, 24), about));

    let shortcuts = Some(2);
    items.push((ID_INTRO, r(24, 44, 848, 36), shortcuts));
    for i in 0..COUNT {
        let y = 84 + 30 * i as i32;
        items.push((ID_LABEL + i, r(24, y, 188, 26), shortcuts));
        items.push((ID_ROW + i * 3, r(216, y, 200, 26), shortcuts));
        items.push((ID_ROW + i * 3 + 1, r(422, y, 64, 26), shortcuts));
        items.push((ID_ROW + i * 3 + 2, r(492, y, 72, 26), shortcuts));
        items.push((ID_STATUS + i, r(572, y, 308, 26), shortcuts));
    }
    items.push((ID_RESET_KEYS, r(24, 418, 260, 28), shortcuts));
    ((crate::tree::scaled(896, dpi), crate::tree::scaled(500, dpi)), items)
}

/// Shrinks the scale when the window would not fit the work area.
pub(super) fn fitting_dpi(dpi: u32, work: Rect) -> u32 { ui::fitting_dpi(dpi, work, layout(96).0) }

struct Capturing {
    window: HWND,
    /// `None` once the decision is applied; the hook then only swallows the remaining releases.
    action: Option<Action>,
    capture: Capture,
    outcome: Option<Outcome>,
    hook: HHOOK,
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static FONT: Cell<Fonts> = const { Cell::new(Fonts::NONE) };
    /// File names behind the entries of the two program lists.
    static OPEN_SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static EXCLUDED_SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static LAST_FOCUS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static PROBLEMS: Cell<u32> = const { Cell::new(0) };
    static CAPTURE: RefCell<Option<Capturing>> = const { RefCell::new(None) };
    static PENDING_REGISTER: Cell<bool> = const { Cell::new(false) };
}

impl<P: Win> App<P> {
    pub(super) fn settings_view(&self) -> View {
        View {
            follow_mouse: self.cfg.focus_follows_mouse,
            numbers: NUMBERS.map(|n| self.cfg.value(n.0).unwrap_or_default()),
            check_updates: self.cfg.check_updates,
            verbose_log: self.cfg.verbose_log,
            autostart: self.p.autostart(),
            excluded: self.cfg.excluded.clone(),
            open: self.open_programs(),
            log_folder: self.log_folder().unwrap_or_default(),
            rows: rows(&self.cfg.hotkeys, &self.hotkey_status),
        }
    }

    /// Releases every global shortcut so the keys reach the capture.
    pub(super) fn begin_capture(&mut self) { self.unregister_hotkeys(); }

    /// Applies the decision and registers the shortcuts again.
    pub(super) fn finish_capture(&mut self, action: Action, outcome: Option<Outcome>) {
        match outcome {
            Some(Outcome::Bind(binding)) => self.set_hotkeys(&[(action, Some(binding))]),
            Some(Outcome::Clear) => self.set_hotkeys(&[(action, None)]),
            _ => self.register_hotkeys(),
        }
    }
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub(super) fn show_view(window: HWND, view: &View) {
    set_check(window, ID_FOLLOW, view.follow_mouse);
    set_check(window, ID_CHECK_UPDATES, view.check_updates);
    set_check(window, ID_VERBOSE, view.verbose_log);
    show_autostart(window, view.autostart);
    unsafe { let _ = EnableWindow(control(window, ID_NUMBER), view.follow_mouse); }
    for (i, value) in view.numbers.iter().enumerate() { set_text(window, ID_NUMBER + i, value); }

    fill_lists(window, view);
    set_text(window, ID_ABOUT_PATH, &if view.log_folder.is_empty() { "There is no log folder on this system.".to_string() } else { format!("Log folder: {}", view.log_folder) });
    unsafe { let _ = EnableWindow(control(window, ID_ABOUT_LOGS), !view.log_folder.is_empty()); }

    let mut problems = 0;
    for (i, row) in view.rows.iter().enumerate() {
        if row.problem { problems |= 1 << i; }
    }
    PROBLEMS.with(|p| p.set(problems));
    for (i, row) in view.rows.iter().enumerate() {
        set_text(window, ID_ROW + i * 3, &row.keys);
        set_text(window, ID_STATUS + i, &row.status);
    }
}

/// The program behind the selected entry of a list.
fn chosen(window: HWND, list: usize, shown: &'static LocalKey<RefCell<Vec<String>>>) -> Option<String> {
    let index = unsafe { SendMessageW(control(window, list), LB_GETCURSEL, None, None).0 };
    usize::try_from(index).ok().and_then(|i| shown.with(|s| s.borrow().get(i).cloned()))
}

/// Refills a list box. The chosen program stays chosen wherever it moved to; when it is gone,
/// nothing is selected, so a button never acts on a program the user did not pick.
fn fill_list(window: HWND, list: usize, shown: &'static LocalKey<RefCell<Vec<String>>>, entries: &[(&str, &str)]) {
    let before = chosen(window, list, shown);
    shown.with(|s| *s.borrow_mut() = entries.iter().map(|(program, _)| program.to_string()).collect());
    let list = control(window, list);
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, None, None);
        for (_, label) in entries {
            let text = wide(label);
            SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
        }
        let again = before.and_then(|b| entries.iter().position(|(program, _)| program.to_lowercase() == b.to_lowercase()));
        if let Some(i) = again { SendMessageW(list, LB_SETCURSEL, Some(WPARAM(i)), None); }
    }
}

fn fill_lists(window: HWND, view: &View) {
    fill_list(window, ID_EXCEPTIONS, &EXCLUDED_SHOWN, &view.excluded.iter().map(|e| (e.as_str(), e.as_str())).collect::<Vec<_>>());
    fill_list(window, ID_OPEN, &OPEN_SHOWN, &view.open.iter().map(|(exe, label)| (exe.as_str(), label.as_str())).collect::<Vec<_>>());
    enable_list_buttons(window);
}

/// "Tile again" and "Don't tile it" need a selection. A button that loses the keyboard focus this
/// way hands it to its list.
fn enable_list_buttons(window: HWND) {
    for (list, button) in [(ID_EXCEPTIONS, ID_REMOVE), (ID_OPEN, ID_ADD_OPEN)] {
        let (list, button) = (control(window, list), control(window, button));
        unsafe {
            let on = SendMessageW(list, LB_GETCURSEL, None, None).0 >= 0;
            if !on && GetFocus() == button { let _ = SetFocus(Some(list)); }
            let _ = EnableWindow(button, on);
        }
    }
}

fn show_autostart(window: HWND, autostart: Option<bool>) {
    set_check(window, ID_AUTOSTART, autostart == Some(true));
    unsafe { let _ = EnableWindow(control(window, ID_AUTOSTART), autostart.is_some()); }
    set_text(window, ID_AUTOSTART_NOTE, if autostart.is_none() { "Only the installed version can start with Windows." } else { "" });
}

fn refresh(window: HWND) {
    if let Some(view) = with_app(|app| app.settings_view()) { show_view(window, &view); }
}

pub(super) fn show_page(window: HWND, page: usize) {
    stop_capture();
    for (id, _, on) in layout(96).1 {
        if let Some(on) = on { unsafe { let _ = ShowWindow(control(window, id), if on == page { SW_SHOWNA } else { SW_HIDE }); } }
    }
    unsafe { SendMessageW(control(window, ID_TABS), TCM_SETCURSEL, Some(WPARAM(page)), None); }
}

fn current_page(window: HWND) -> usize {
    unsafe { SendMessageW(control(window, ID_TABS), TCM_GETCURSEL, None, None).0.max(0) as usize }
}

/// Applies the number fields that were changed; unreadable input goes back to the current value.
fn commit_numbers(window: HWND) {
    let mut changes = Vec::new();
    for (i, (key, ..)) in NUMBERS.iter().enumerate() {
        changes.push((*key, text_of(window, ID_NUMBER + i)));
    }
    if with_app(|app| for (key, value) in &changes { app.change_setting(key, value); }).is_some() { refresh(window); }
}

/// Moves every control to its place for `dpi` and gives it the matching font.
pub(super) fn arrange(window: HWND, dpi: u32) {
    ui::arrange(window, layout(dpi).1.into_iter().map(|(id, r, _)| (id, r)), &[ID_ABOUT_TITLE, ID_HELP_TITLE], dpi, &FONT);
}

fn window_size(dpi: u32) -> (i32, i32) { ui::window_size(layout(dpi).0, STYLE, dpi) }

pub(super) const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);

/// Creates the window and its controls without showing it.
pub(super) fn create(x: i32, y: i32, dpi: u32, dark: bool) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = w!("TileworkSettings");
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_TAB_CLASSES });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc), hInstance: instance.into(), lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // Resource 1 is the program icon.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default(),
            ..Default::default()
        });
        let (w, h) = window_size(dpi);
        let window = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Tilework settings"), STYLE, x, y, w, h, None, None, Some(instance.into()), None)
            .map_err(|e| log(&format!("could not create the settings window: {e}"))).ok()?;
        let ui = Builder { window };
        let plain = WINDOW_EX_STYLE(0);
        let button = |id, text| ui.button(id, text);
        let check = |id, text| ui.check(id, text);
        let label = |id, text: &str| ui.label(id, text);

        check(ID_FOLLOW, "Focus the window under the mouse");
        for (i, (_, text, ..)) in NUMBERS.iter().enumerate() {
            label(ID_NUMBER_LABEL + i, text);
            ui.edit(ID_NUMBER + i, ES_NUMBER as u32, 5);
            label(ID_NUMBER_HINT + i, &number_hint(i));
        }
        check(ID_CHECK_UPDATES, "Check for updates once a day (default: on)");
        check(ID_VERBOSE, "Write window titles into the log (default: off)");
        check(ID_AUTOSTART, "Start Tilework with Windows");
        label(ID_AUTOSTART_NOTE, "");
        button(ID_RESET_ALL, "Reset all settings to defaults");
        label(ID_RESET_NOTE, "Includes the shortcuts. The list of programs that are not tiled is kept.");

        label(ID_EXCEPTIONS_INTRO, "Windows of these programs are never tiled.");
        label(ID_EXCLUDED_LABEL, "Not tiled:");
        ui.list(ID_EXCEPTIONS);
        button(ID_REMOVE, "Tile again");
        label(ID_OPEN_LABEL, "Open now:");
        ui.list(ID_OPEN);
        button(ID_ADD_OPEN, "Don't tile it");
        label(ID_ADD_LABEL, "Or type a file name:");
        ui.edit(ID_ADD_NAME, 0, 260);
        button(ID_ADD, "Add");
        label(ID_ADD_HINT, "For a program that is not open, type its file name, for example calc.exe.");

        label(ID_ABOUT_TITLE, concat!("Tilework ", env!("CARGO_PKG_VERSION")));
        label(ID_ABOUT_TEXT, "Automatic window tiling for Windows. Free and open source (MIT license).");
        button(ID_ABOUT_UPDATE, "Check for updates");
        button(ID_ABOUT_PROJECT, "Project on GitHub");
        button(ID_ABOUT_RELEASES, "All releases");
        ui.paragraph(ID_ABOUT_NOTE, "");
        label(ID_HELP_TITLE, "If something goes wrong");
        ui.paragraph(ID_HELP_TEXT, HELP_TEXT);
        button(ID_ABOUT_LOGS, "Open log folder");
        button(ID_ABOUT_ISSUE, "Report a problem");
        label(ID_ABOUT_PATH, "");

        ui.add(ID_INTRO, w!("STATIC"), SHORTCUT_INTRO, 0x0080, plain);
        for (i, action) in ACTIONS.iter().enumerate() {
            label(ID_LABEL + i, action.label());
            button(ID_ROW + i * 3, "");
            button(ID_ROW + i * 3 + 1, "Clear");
            button(ID_ROW + i * 3 + 2, "Default");
            ui.add(ID_STATUS + i, w!("STATIC"), "", 0x0080, plain);
        }
        button(ID_RESET_KEYS, "Reset shortcuts to defaults");
        button(ID_CANCEL, "Close");

        // Only the row of page names; the pages lie directly on the window.
        ui.add(ID_TABS, w!("SysTabControl32"), "", WS_TABSTOP.0, plain);
        for (i, name) in PAGES.iter().enumerate() {
            let mut text = wide(name);
            let item = TCITEMW { mask: TCIF_TEXT, pszText: windows::core::PWSTR(text.as_mut_ptr()), ..Default::default() };
            SendMessageW(control(window, ID_TABS), TCM_INSERTITEMW, Some(WPARAM(i)), Some(LPARAM(&item as *const _ as isize)));
        }
        arrange(window, dpi);
        show_page(window, 0);
        ui::apply_theme(window, dark);
        Some(window)
    }
}

/// Opens the window on the monitor under the cursor, or brings the open one forward, showing
/// `page` when one is asked for.
pub(super) fn open(page: Option<usize>) {
    // Picks up edits made to the settings file by hand.
    with_app(|app| app.reload_settings());
    let existing = WINDOW.with(Cell::get);
    if !existing.is_invalid() {
        refresh(existing);
        if let Some(page) = page { show_page(existing, page); }
        unsafe { let _ = ShowWindow(existing, SW_RESTORE); let _ = SetForegroundWindow(existing); }
        return;
    }
    let (work, dpi) = ui::cursor_monitor();
    let dpi = fitting_dpi(dpi, work);
    let (w, h) = window_size(dpi);
    let Some(window) = create(work.x + (work.w - w) / 2, work.y + ((work.h - h) / 2).max(0), dpi, ui::system_dark()) else { return };
    WINDOW.with(|c| c.set(window));
    // A shortcut refused at start-up may be free by now.
    with_app(|app| app.register_hotkeys());
    refresh(window);
    if let Some(page) = page { show_page(window, page); }
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(control(window, if page.is_some() { ID_TABS } else { ID_FOLLOW })));
    }
}

pub(super) fn close() {
    let window = WINDOW.with(Cell::get);
    if !window.is_invalid() { unsafe { let _ = DestroyWindow(window); } }
}

pub(super) fn take_pending_register() -> bool { PENDING_REGISTER.with(|p| p.replace(false)) }

/// Updates the open window, if any.
pub(super) fn sync<P: Win>(app: &App<P>) {
    let window = WINDOW.with(Cell::get);
    if !window.is_invalid() { show_view(window, &app.settings_view()); }
}

/// Dialog keyboard handling for the message loop.
pub(super) fn dialog_message(msg: &MSG) -> bool {
    let window = WINDOW.with(Cell::get);
    if window.is_invalid() { return false; }
    // Ctrl+Tab and Ctrl+Page Up/Down switch pages, as in other settings windows.
    let ours = msg.hwnd == window || unsafe { IsChild(window, msg.hwnd).as_bool() };
    if ours && msg.message == WM_KEYDOWN && CAPTURE.with(|c| c.borrow().is_none()) && unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0 {
        let key = msg.wParam.0 as u16;
        let back = key == VK_PRIOR.0 || key == VK_TAB.0 && unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
        if key == VK_TAB.0 || key == VK_PRIOR.0 || key == VK_NEXT.0 {
            show_page(window, (current_page(window) + if back { PAGES.len() - 1 } else { 1 }) % PAGES.len());
            unsafe { let _ = SetFocus(Some(control(window, ID_TABS))); }
            return true;
        }
    }
    unsafe { IsDialogMessageW(window, msg).as_bool() }
}

fn start_capture(window: HWND, action: Action) {
    stop_capture();
    let hook = match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), GetModuleHandleW(None).ok().map(Into::into), 0) } {
        Ok(hook) => hook,
        Err(e) => {
            log(&format!("could not read the keyboard: {e}"));
            set_text(window, ID_STATUS + action.index(), "Could not read the keyboard");
            return;
        }
    };
    with_app(|app| app.begin_capture());
    CAPTURE.with(|c| *c.borrow_mut() = Some(Capturing { window, action: Some(action), capture: Capture::default(), outcome: None, hook }));
    set_text(window, ID_ROW + action.index() * 3, "Press the new keys...");
    set_text(window, ID_STATUS + action.index(), "Esc cancels, Delete removes it");
}

/// Ends a capture without a decision and registers the shortcuts again.
fn stop_capture() {
    let Some(capturing) = CAPTURE.with(|c| c.borrow_mut().take()) else { return };
    unsafe { let _ = UnhookWindowsHookEx(capturing.hook); }
    if let Some(action) = capturing.action {
        // The app is busy when its own focus change deactivated the window; its next poll
        // then brings the shortcuts back.
        if with_app(|app| app.finish_capture(action, None)).is_none() { PENDING_REGISTER.with(|p| p.set(true)); }
        refresh(capturing.window);
    }
}

/// The hook reported a decision or the last key release.
fn capture_progress(window: HWND) {
    let step = CAPTURE.with(|c| {
        let mut slot = c.borrow_mut();
        let capturing = slot.as_mut()?;
        let outcome = capturing.outcome.take();
        let action = match outcome {
            Some(Outcome::Rejected(_)) | None => capturing.action,
            Some(_) => capturing.action.take(),
        };
        let done = capturing.action.is_none() && capturing.capture.finished();
        Some((action, outcome, if done { slot.take().map(|s| s.hook) } else { None }))
    });
    let Some((action, outcome, hook)) = step else { return };
    if let Some(hook) = hook { unsafe { let _ = UnhookWindowsHookEx(hook); } }
    let (Some(action), Some(outcome)) = (action, outcome) else { return };
    if let Outcome::Rejected(reason) = outcome {
        set_text(window, ID_STATUS + action.index(), reason);
        return;
    }
    with_app(|app| app.finish_capture(action, Some(outcome)));
    refresh(window);
}

fn foreground() -> HWND {
    #[cfg(test)]
    if let Some(h) = crate::seam::with(|s| s.foreground) { return crate::platform::hwnd_of(h); }
    unsafe { GetForegroundWindow() }
}

/// Hands one key to the hook as Windows would. A hidden desktop receives no real keyboard input.
#[cfg(test)]
pub(super) fn hook_key(vk: u32, down: bool) -> bool {
    let info = KBDLLHOOKSTRUCT { vkCode: vk, ..Default::default() };
    let message = if down { WM_KEYDOWN } else { WM_KEYUP };
    unsafe { keyboard_hook(HC_ACTION as i32, WPARAM(message as usize), LPARAM(&info as *const _ as isize)) }.0 == 1
}

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let swallow = callback_guard(|| {
        if code != HC_ACTION as i32 { return false; }
        let info = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        CAPTURE.with(|c| {
            let Ok(mut slot) = c.try_borrow_mut() else { return false };
            let Some(capturing) = slot.as_mut() else { return false };
            if capturing.action.is_some() && foreground() != capturing.window { return false; }
            let (swallow, outcome) = capturing.capture.key(info.vkCode, down);
            if outcome.is_some() { capturing.outcome = outcome; }
            if outcome.is_some() || capturing.capture.finished() {
                unsafe { let _ = PostMessageW(Some(capturing.window), WM_CAPTURE, WPARAM(0), LPARAM(0)); }
            }
            swallow
        })
    });
    if swallow { LRESULT(1) } else { unsafe { CallNextHookEx(None, code, wp, lp) } }
}

fn about(window: HWND, what: About) {
    if let Some(note) = with_app(|app| app.about(what)) { set_text(window, ID_ABOUT_NOTE, &note); }
}

/// "Don't tile it" for the program selected among the open ones.
fn exclude_selected(window: HWND) {
    let Some(exe) = chosen(window, ID_OPEN, &OPEN_SHOWN) else { return };
    with_app(|app| app.set_excluded(&exe, true));
    refresh(window);
}

fn command(window: HWND, id: usize) {
    match id {
        ID_OK => {
            let focused = unsafe { GetFocus() };
            if focused.is_invalid() || focused == window { return; }
            let focused_id = unsafe { GetDlgCtrlID(focused) } as usize;
            if (ID_NUMBER..ID_NUMBER + NUMBERS.len()).contains(&focused_id) { commit_numbers(window); }
            else if focused_id == ID_ADD_NAME { command(window, ID_ADD); }
            else if focused_id == ID_OPEN { exclude_selected(window); }
            else if focused_id != ID_EXCEPTIONS && focused_id != ID_TABS { unsafe { SendMessageW(focused, BM_CLICK, None, None); } }
        }
        ID_CANCEL => {
            commit_numbers(window);
            unsafe { let _ = DestroyWindow(window); }
        }
        ID_FOLLOW | ID_CHECK_UPDATES | ID_VERBOSE => {
            let key = match id { ID_FOLLOW => "focus_follows_mouse", ID_CHECK_UPDATES => "check_updates", _ => "verbose_log" };
            let value = if checked(window, id) { "true" } else { "false" };
            with_app(|app| app.change_setting(key, value));
            refresh(window);
        }
        ID_AUTOSTART => {
            let on = checked(window, id);
            let result = with_app(|app| app.set_autostart(on));
            refresh(window);
            if result == Some(false) { set_text(window, ID_AUTOSTART_NOTE, "Windows did not accept the change. The log has the details."); }
        }
        ID_RESET_ALL => {
            with_app(|app| app.reset_settings());
            refresh(window);
        }
        ID_REMOVE => {
            // By name: the file may have changed since the list was filled.
            if let Some(exe) = chosen(window, ID_EXCEPTIONS, &EXCLUDED_SHOWN) { with_app(|app| app.set_excluded(&exe, false)); }
            refresh(window);
        }
        ID_ADD => {
            let name = text_of(window, ID_ADD_NAME);
            if with_app(|app| app.add_exception(&name)) == Some(true) { set_text(window, ID_ADD_NAME, ""); }
            refresh(window);
        }
        ID_ADD_OPEN => exclude_selected(window),
        ID_ABOUT_UPDATE => { with_app(|app| app.check_now()); }
        ID_ABOUT_PROJECT => about(window, About::Project),
        ID_ABOUT_RELEASES => about(window, About::Releases),
        ID_ABOUT_LOGS => about(window, About::LogFolder),
        ID_ABOUT_ISSUE => about(window, About::Issues),
        ID_RESET_KEYS => {
            stop_capture();
            with_app(|app| app.reset_hotkeys());
            refresh(window);
        }
        id if (ID_ROW..ID_ROW + COUNT * 3).contains(&id) => {
            let action = ACTIONS[(id - ID_ROW) / 3];
            match (id - ID_ROW) % 3 {
                0 => start_capture(window, action),
                part => {
                    stop_capture();
                    let binding = (part == 2).then(|| action.default_binding());
                    with_app(|app| app.set_hotkeys(&[(action, binding)]));
                    refresh(window);
                }
            }
        }
        _ => {}
    }
}

fn tone(id: usize) -> Tone {
    if (ID_STATUS..ID_STATUS + COUNT).contains(&id) && PROBLEMS.with(Cell::get) & (1 << (id - ID_STATUS)) != 0 { return Tone::Problem; }
    let hint = (ID_NUMBER_HINT..ID_NUMBER_HINT + NUMBERS.len()).contains(&id) || matches!(id, ID_AUTOSTART_NOTE | ID_RESET_NOTE | ID_ADD_HINT | ID_ABOUT_PATH);
    if hint { Tone::Hint } else { Tone::Normal }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    callback_guard(|| {
        if let Some(result) = ui::theme_message(window, msg, wp, lp, tone) { return result; }
        match msg {
        WM_COMMAND => {
            let (id, code) = (wp.0 & 0xFFFF, ((wp.0 >> 16) & 0xFFFF) as u32);
            if (ID_NUMBER..ID_NUMBER + NUMBERS.len()).contains(&id) {
                if code == EN_KILLFOCUS { commit_numbers(window); }
            } else if (id == ID_OPEN || id == ID_EXCEPTIONS) && code == LBN_SELCHANGE {
                enable_list_buttons(window);
            } else if id == ID_OPEN && code == LBN_DBLCLK {
                exclude_selected(window);
            } else if code == 0 {
                // Button clicks; other controls report other codes.
                command(window, id);
            }
            LRESULT(0)
        }
        WM_CAPTURE => { capture_progress(window); LRESULT(0) }
        WM_CLOSE => { command(window, ID_CANCEL); LRESULT(0) }
        WM_NOTIFY => {
            let header = unsafe { &*(lp.0 as *const NMHDR) };
            if header.idFrom == ID_TABS && header.code == TCN_SELCHANGE { show_page(window, current_page(window)); }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == WA_INACTIVE as usize {
                LAST_FOCUS.with(|f| f.set(unsafe { GetFocus() }));
                stop_capture();
            } else {
                // Programs opened or closed meanwhile, or autostart changed in the welcome window.
                // The number fields keep what is typed into them.
                if let Some(view) = with_app(|app| app.settings_view()) {
                    fill_lists(window, &view);
                    show_autostart(window, view.autostart);
                }
                ui::restore_focus(window, LAST_FOCUS.with(Cell::get), ID_TABS);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => unsafe {
            let suggested = &*(lp.0 as *const RECT);
            arrange(window, (wp.0 & 0xFFFF) as u32);
            let _ = SetWindowPos(window, None, suggested.left, suggested.top, suggested.right - suggested.left, suggested.bottom - suggested.top, SWP_NOZORDER | SWP_NOACTIVATE);
            LRESULT(0)
        },
        WM_DESTROY => {
            stop_capture();
            if WINDOW.with(Cell::get) == window { WINDOW.with(|w| w.set(HWND::default())); }
            LAST_FOCUS.with(|f| f.set(HWND::default()));
            ui::release_fonts(&FONT);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
        }
    })
}

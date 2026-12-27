//! The settings window: pages for general settings, programs that are not tiled and keyboard
//! shortcuts. Standard Windows controls (usable with the keyboard alone and by screen readers),
//! laid out for the DPI of its monitor. Every change applies and is saved at once. While it waits
//! for a new combination, the global shortcuts are released and a low-level keyboard hook reads
//! the keys, so combinations that Windows or other programs own reach Tilework and can be
//! reported instead of acting.

use super::{callback_guard, log, wide, App, APP};
use crate::config::Config;
use crate::hotkeys::{Action, Bindings, Capture, Outcome, Status, ACTIONS, COUNT};
use crate::platform::Win;
use crate::tree::{scaled, Rect};
use std::cell::{Cell, RefCell};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateFontIndirectW, DeleteObject, GetMonitorInfoW, GetSysColor, GetSysColorBrush, MonitorFromPoint, SetBkMode, SetTextColor, COLOR_GRAYTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, HDC, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, TRANSPARENT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, SystemParametersInfoForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, NMHDR, TCIF_TEXT, TCITEMW, TCM_GETCURSEL, TCM_INSERTITEMW, TCM_SETCURSEL, TCN_SELCHANGE};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_NEXT, VK_PRIOR, VK_SHIFT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_CAPTURE: u32 = WM_APP + 20;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const ID_ROW: usize = 1000; // + row * 3 + (0 keys, 1 clear, 2 default)
const ID_LABEL: usize = 2000;
const ID_STATUS: usize = 3000;
const ID_RESET_KEYS: usize = 4000;
const ID_INTRO: usize = 4001;
const ID_TABS: usize = 4002;
const ID_OK: usize = 1; // Enter
const ID_CANCEL: usize = 2; // Esc and the Close button

const ID_FOLLOW: usize = 5000;
const ID_CHECK_UPDATES: usize = 5001;
const ID_VERBOSE: usize = 5002;
const ID_AUTOSTART: usize = 5003;
const ID_AUTOSTART_NOTE: usize = 5004;
const ID_RESET_ALL: usize = 5005;
const ID_RESET_NOTE: usize = 5006;
const ID_NUMBER: usize = 5100; // + field
const ID_NUMBER_LABEL: usize = 5200;
const ID_NUMBER_HINT: usize = 5300;
const ID_EXCEPTIONS_INTRO: usize = 6000;
const ID_EXCEPTIONS: usize = 6001;
const ID_REMOVE: usize = 6002;
const ID_ADD_LABEL: usize = 6003;
const ID_ADD_NAME: usize = 6004;
const ID_ADD: usize = 6005;
const ID_ADD_HINT: usize = 6006;

pub(super) const PAGES: [&str; 3] = ["General", "Not tiled", "Shortcuts"];

/// The number settings: config key, label, smallest and largest value.
pub(super) const NUMBERS: [(&str, &str, u64, u64); 4] = [
    ("focus_delay_ms", "Wait before focusing (milliseconds)", 50, 5000),
    ("border_width", "Frame around the focused window (pixels)", 1, 10),
    ("min_zone_width", "Smallest tile width (pixels)", 80, 1000),
    ("min_zone_height", "Smallest tile height (pixels)", 60, 1000),
];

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
    let r = |x, y, w, h| Rect::new(scaled(x, dpi), scaled(y, dpi), scaled(w, dpi), scaled(h, dpi));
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
    items.push((ID_EXCEPTIONS_INTRO, r(24, 50, 848, 24), exceptions));
    items.push((ID_EXCEPTIONS, r(24, 80, 420, 290), exceptions));
    items.push((ID_REMOVE, r(456, 80, 150, 28), exceptions));
    items.push((ID_ADD_LABEL, r(24, 386, 140, 24), exceptions));
    items.push((ID_ADD_NAME, r(172, 386, 272, 24), exceptions));
    items.push((ID_ADD, r(456, 384, 150, 28), exceptions));
    items.push((ID_ADD_HINT, r(24, 418, 848, 22), exceptions));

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
    ((scaled(896, dpi), scaled(500, dpi)), items)
}

/// Shrinks the scale when the window would not fit the work area.
pub(super) fn fitting_dpi(dpi: u32, work: Rect) -> u32 {
    let ((width, height), _) = layout(96);
    let fit_w = i64::from(work.w - 16) * 96 / i64::from(width);
    let fit_h = i64::from(work.h - 48) * 96 / i64::from(height);
    dpi.min(fit_w.min(fit_h).clamp(72, 960) as u32)
}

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
    static FONT: Cell<HFONT> = const { Cell::new(HFONT(std::ptr::null_mut())) };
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

fn control(window: HWND, id: usize) -> HWND {
    unsafe { GetDlgItem(Some(window), id as i32).unwrap_or_default() }
}

fn set_text(window: HWND, id: usize, text: &str) {
    let text = wide(text);
    unsafe { let _ = SetWindowTextW(control(window, id), PCWSTR(text.as_ptr())); }
}

fn set_check(window: HWND, id: usize, on: bool) {
    unsafe { SendMessageW(control(window, id), BM_SETCHECK, Some(WPARAM(usize::from(on))), None); }
}

fn text_of(window: HWND, id: usize) -> String {
    let mut buffer = [0u16; 261];
    let len = unsafe { GetWindowTextW(control(window, id), &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

pub(super) fn show_view(window: HWND, view: &View) {
    set_check(window, ID_FOLLOW, view.follow_mouse);
    set_check(window, ID_CHECK_UPDATES, view.check_updates);
    set_check(window, ID_VERBOSE, view.verbose_log);
    set_check(window, ID_AUTOSTART, view.autostart == Some(true));
    unsafe {
        let _ = EnableWindow(control(window, ID_AUTOSTART), view.autostart.is_some());
        let _ = EnableWindow(control(window, ID_NUMBER), view.follow_mouse);
    }
    set_text(window, ID_AUTOSTART_NOTE, if view.autostart.is_none() { "Only the installed version can start with Windows." } else { "" });
    for (i, value) in view.numbers.iter().enumerate() { set_text(window, ID_NUMBER + i, value); }

    let list = control(window, ID_EXCEPTIONS);
    unsafe {
        let selected = SendMessageW(list, LB_GETCURSEL, None, None).0;
        SendMessageW(list, LB_RESETCONTENT, None, None);
        for exe in &view.excluded {
            let text = wide(exe);
            SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
        }
        if !view.excluded.is_empty() {
            let keep = (selected.max(0) as usize).min(view.excluded.len() - 1);
            SendMessageW(list, LB_SETCURSEL, Some(WPARAM(keep)), None);
        }
        let _ = EnableWindow(control(window, ID_REMOVE), !view.excluded.is_empty());
    }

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

fn message_font(dpi: u32) -> HFONT {
    let mut metrics = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
    let ok = unsafe { SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, metrics.cbSize, Some(&mut metrics as *mut _ as *mut _), 0, dpi) }.is_ok();
    if !ok { return HFONT::default(); }
    unsafe { CreateFontIndirectW(&metrics.lfMessageFont) }
}

/// Moves every control to its place for `dpi` and gives it the matching font.
pub(super) fn arrange(window: HWND, dpi: u32) {
    let font = message_font(dpi);
    let old = FONT.with(|f| f.replace(font));
    for (id, r, _) in layout(dpi).1 {
        let item = control(window, id);
        unsafe {
            SendMessageW(item, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
            let _ = SetWindowPos(item, None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    if !old.is_invalid() { unsafe { let _ = DeleteObject(old.into()); } }
}

fn window_size(dpi: u32) -> (i32, i32) {
    let ((w, h), _) = layout(dpi);
    let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
    unsafe { let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE(0), dpi); }
    (r.right - r.left, r.bottom - r.top)
}

pub(super) const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);

/// Creates the window and its controls without showing it.
pub(super) fn create(x: i32, y: i32, dpi: u32) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = w!("TileworkSettings");
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_TAB_CLASSES });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc), hInstance: instance.into(), lpszClassName: class,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            // Resource 1 is the program icon.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default(),
            ..Default::default()
        });
        let (w, h) = window_size(dpi);
        let window = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Tilework settings"), STYLE, x, y, w, h, None, None, Some(instance.into()), None)
            .map_err(|e| log(&format!("could not create the settings window: {e}"))).ok()?;
        let add = |id: usize, class: PCWSTR, text: &str, style: u32, extended: WINDOW_EX_STYLE| {
            let text = wide(text);
            let style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPSIBLINGS.0 | style);
            if let Err(e) = CreateWindowExW(extended, class, PCWSTR(text.as_ptr()), style, 0, 0, 0, 0, Some(window), Some(HMENU(std::ptr::without_provenance_mut(id))), Some(instance.into()), None) {
                log(&format!("could not create a settings control: {e}"));
            }
        };
        const CENTERED: u32 = 0x0200; // SS_CENTERIMAGE
        const NOPREFIX: u32 = 0x0080; // SS_NOPREFIX
        let plain = WINDOW_EX_STYLE(0);
        let button = |id, text| add(id, w!("BUTTON"), text, WS_TABSTOP.0, plain);
        let check = |id, text| add(id, w!("BUTTON"), text, WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32, plain);
        let label = |id, text: &str| add(id, w!("STATIC"), text, CENTERED | NOPREFIX, plain);

        check(ID_FOLLOW, "Focus the window under the mouse");
        for (i, (_, text, ..)) in NUMBERS.iter().enumerate() {
            label(ID_NUMBER_LABEL + i, text);
            add(ID_NUMBER + i, w!("EDIT"), "", WS_TABSTOP.0 | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE);
            SendMessageW(control(window, ID_NUMBER + i), EM_SETLIMITTEXT, Some(WPARAM(5)), None);
            label(ID_NUMBER_HINT + i, &number_hint(i));
        }
        check(ID_CHECK_UPDATES, "Check for updates once a day (default: on)");
        check(ID_VERBOSE, "Write window titles into the log (default: off)");
        check(ID_AUTOSTART, "Start Tilework with Windows");
        label(ID_AUTOSTART_NOTE, "");
        button(ID_RESET_ALL, "Reset all settings to defaults");
        label(ID_RESET_NOTE, "Includes the shortcuts. The list of programs that are not tiled is kept.");

        label(ID_EXCEPTIONS_INTRO, "Windows of these programs are never tiled.");
        add(ID_EXCEPTIONS, w!("LISTBOX"), "", WS_TABSTOP.0 | WS_VSCROLL.0 | LBS_NOINTEGRALHEIGHT as u32 | LBS_NOTIFY as u32, WS_EX_CLIENTEDGE);
        button(ID_REMOVE, "Tile again");
        label(ID_ADD_LABEL, "Add a program:");
        add(ID_ADD_NAME, w!("EDIT"), "", WS_TABSTOP.0 | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE);
        SendMessageW(control(window, ID_ADD_NAME), EM_SETLIMITTEXT, Some(WPARAM(260)), None);
        button(ID_ADD, "Don't tile it");
        label(ID_ADD_HINT, "Type its file name, for example calc.exe. You can also use \"Don't tile\" in the menu of the Tilework icon.");

        add(ID_INTRO, w!("STATIC"), SHORTCUT_INTRO, NOPREFIX, plain);
        for (i, action) in ACTIONS.iter().enumerate() {
            label(ID_LABEL + i, action.label());
            button(ID_ROW + i * 3, "");
            button(ID_ROW + i * 3 + 1, "Clear");
            button(ID_ROW + i * 3 + 2, "Default");
            add(ID_STATUS + i, w!("STATIC"), "", NOPREFIX, plain);
        }
        button(ID_RESET_KEYS, "Reset shortcuts to defaults");
        button(ID_CANCEL, "Close");

        // Only the row of page names; the pages lie directly on the window.
        add(ID_TABS, w!("SysTabControl32"), "", WS_TABSTOP.0, plain);
        for (i, name) in PAGES.iter().enumerate() {
            let mut text = wide(name);
            let item = TCITEMW { mask: TCIF_TEXT, pszText: windows::core::PWSTR(text.as_mut_ptr()), ..Default::default() };
            SendMessageW(control(window, ID_TABS), TCM_INSERTITEMW, Some(WPARAM(i)), Some(LPARAM(&item as *const _ as isize)));
        }
        arrange(window, dpi);
        show_page(window, 0);
        Some(window)
    }
}

/// Opens the window on the monitor under the cursor, or brings the open one forward.
pub(super) fn open() {
    // Picks up edits made to the settings file by hand.
    with_app(|app| app.reload_settings());
    let existing = WINDOW.with(Cell::get);
    if !existing.is_invalid() {
        refresh(existing);
        unsafe { let _ = ShowWindow(existing, SW_RESTORE); let _ = SetForegroundWindow(existing); }
        return;
    }
    let (work, dpi) = unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut x, mut y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let r = info.rcWork;
        (Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top), x)
    };
    let dpi = fitting_dpi(dpi, work);
    let (w, h) = window_size(dpi);
    let Some(window) = create(work.x + (work.w - w) / 2, work.y + ((work.h - h) / 2).max(0), dpi) else { return };
    WINDOW.with(|c| c.set(window));
    // A shortcut refused at start-up may be free by now.
    with_app(|app| app.register_hotkeys());
    refresh(window);
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(control(window, ID_FOLLOW)));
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

unsafe extern "system" fn keyboard_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let swallow = callback_guard(|| {
        if code != HC_ACTION as i32 { return false; }
        let info = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        CAPTURE.with(|c| {
            let Ok(mut slot) = c.try_borrow_mut() else { return false };
            let Some(capturing) = slot.as_mut() else { return false };
            if capturing.action.is_some() && unsafe { GetForegroundWindow() } != capturing.window { return false; }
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

fn checked(window: HWND, id: usize) -> bool {
    unsafe { SendMessageW(control(window, id), BM_GETCHECK, None, None).0 == 1 }
}

fn command(window: HWND, id: usize) {
    match id {
        ID_OK => {
            let focused = unsafe { GetFocus() };
            if focused.is_invalid() || focused == window { return; }
            let focused_id = unsafe { GetDlgCtrlID(focused) } as usize;
            if (ID_NUMBER..ID_NUMBER + NUMBERS.len()).contains(&focused_id) { commit_numbers(window); }
            else if focused_id == ID_ADD_NAME { command(window, ID_ADD); }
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
            let result = with_app(|app| app.p.set_autostart(on));
            refresh(window);
            if let Some(Err(e)) = result {
                log(&e);
                set_text(window, ID_AUTOSTART_NOTE, "Windows did not accept the change. The log has the details.");
            }
        }
        ID_RESET_ALL => {
            with_app(|app| app.reset_settings());
            refresh(window);
        }
        ID_REMOVE => {
            let list = control(window, ID_EXCEPTIONS);
            let index = unsafe { SendMessageW(list, LB_GETCURSEL, None, None).0 };
            with_app(|app| if let Some(exe) = usize::try_from(index).ok().and_then(|i| app.cfg.excluded.get(i).cloned()) { app.set_excluded(&exe, false); });
            refresh(window);
        }
        ID_ADD => {
            let name = text_of(window, ID_ADD_NAME);
            if with_app(|app| app.add_exception(&name)) == Some(true) { set_text(window, ID_ADD_NAME, ""); }
            refresh(window);
        }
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

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    callback_guard(|| match msg {
        WM_COMMAND => {
            let (id, code) = (wp.0 & 0xFFFF, ((wp.0 >> 16) & 0xFFFF) as u32);
            if (ID_NUMBER..ID_NUMBER + NUMBERS.len()).contains(&id) {
                if code == EN_KILLFOCUS { commit_numbers(window); }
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
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => unsafe {
            let dc = HDC(wp.0 as *mut _);
            let id = GetDlgCtrlID(HWND(lp.0 as *mut _)) as usize;
            let problem = (ID_STATUS..ID_STATUS + COUNT).contains(&id) && PROBLEMS.with(Cell::get) & (1 << (id - ID_STATUS)) != 0;
            let hint = (ID_NUMBER_HINT..ID_NUMBER_HINT + NUMBERS.len()).contains(&id) || matches!(id, ID_AUTOSTART_NOTE | ID_RESET_NOTE | ID_ADD_HINT);
            SetTextColor(dc, COLORREF(if problem { 0x0000_00C0 } else { GetSysColor(if hint { COLOR_GRAYTEXT } else { COLOR_WINDOWTEXT }) }));
            SetBkMode(dc, TRANSPARENT);
            LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
        },
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == WA_INACTIVE as usize {
                LAST_FOCUS.with(|f| f.set(unsafe { GetFocus() }));
                stop_capture();
            } else {
                let last = LAST_FOCUS.with(Cell::get);
                if !last.is_invalid() { unsafe { let _ = SetFocus(Some(last)); } }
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
            let font = FONT.with(|f| f.replace(HFONT::default()));
            if !font.is_invalid() { unsafe { let _ = DeleteObject(font.into()); } }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    })
}

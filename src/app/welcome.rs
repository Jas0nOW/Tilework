//! The introduction: a welcome on the first start, a short "what's new" once after an update.
//! Both stay reachable from the tray menu.

use super::ui::{self, checked, control, set_check, set_text, Builder, Fonts, Tone};
use super::{callback_guard, log, App, APP};
use crate::hotkeys::{Action, Bindings, Direction, Status, ACTIONS, COUNT};
use crate::platform::Win;
use crate::tree::{scaled, Rect};
use std::cell::Cell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The config key that records which introduction was shown.
pub(crate) const SEEN_KEY: &str = "intro_seen";
/// Raise this when the news text changes, so that updates show it once again.
pub(crate) const NEWS: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Intro { Welcome, News }

/// What to show at start-up, from the text of the settings file. A new file carries
/// `intro_seen=0`; a file from before the introduction has no such line.
pub(super) fn intro_due(config: &str) -> Option<Intro> {
    let seen = config.trim_start_matches('\u{feff}').lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| key.trim() == SEEN_KEY)
        .filter_map(|(_, value)| value.trim().parse::<u32>().ok())
        .next_back();
    match seen {
        Some(0) => Some(Intro::Welcome),
        Some(n) if n >= NEWS => None,
        _ => Some(Intro::News),
    }
}

/// Everything the window says, apart from the shortcuts' current keys.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Content {
    pub(super) window: &'static str,
    pub(super) title: &'static str,
    pub(super) lead: &'static str,
    pub(super) heading: &'static str,
    pub(super) lines: [&'static str; 5],
    /// (what, keys)
    pub(super) keys: [(&'static str, String); 5],
    /// `None` when this copy is not installed and cannot start with Windows.
    pub(super) autostart: Option<bool>,
}

const TRAY_HINT: &str = "Tilework lives next to the clock: click its icon to pause, right-click it for settings. Windows may hide new icons behind the ^ arrow.";

fn one_key(bindings: &Bindings, statuses: &[Status; COUNT], action: Action) -> String {
    let i = action.index();
    match bindings[i] {
        None => "Not set".to_string(),
        Some(b) if statuses[i].is_problem() => format!("{b} (not working)"),
        Some(b) => b.to_string(),
    }
}

/// The four direction shortcuts as one entry, when they only differ in the arrow.
fn arrow_keys(bindings: &Bindings, statuses: &[Status; COUNT], action: fn(Direction) -> Action) -> String {
    use Direction::*;
    let mut prefixes = [(Left, "Left"), (Right, "Right"), (Up, "Up"), (Down, "Down")].map(|(direction, arrow)| {
        let i = action(direction).index();
        if statuses[i].is_problem() { return None; }
        bindings[i].and_then(|b| b.to_string().strip_suffix(arrow).map(str::to_string))
    }).into_iter();
    let first = prefixes.next().flatten();
    match first {
        Some(first) if prefixes.all(|p| p.as_deref() == Some(first.as_str())) => format!("{first}arrow keys"),
        _ => "See Settings, Shortcuts".to_string(),
    }
}

pub(super) fn content(intro: Intro, bindings: &Bindings, statuses: &[Status; COUNT], autostart: Option<bool>) -> Content {
    debug_assert_eq!(ACTIONS.len(), COUNT);
    let keys = [
        ("Turn tiling on or off", one_key(bindings, statuses, Action::ToggleTiling)),
        ("Float or tile the current window", one_key(bindings, statuses, Action::ToggleFloat)),
        ("Make all tiles equal", one_key(bindings, statuses, Action::Equalise)),
        ("Go to a neighbouring window", arrow_keys(bindings, statuses, Action::Focus)),
        ("Move a window", arrow_keys(bindings, statuses, Action::Swap)),
    ];
    match intro {
        Intro::Welcome => Content {
            window: "Welcome to Tilework",
            title: "Welcome to Tilework",
            lead: "Your windows now arrange themselves. Open a window and it gets a place; close it and the others take its space.",
            heading: "Rearrange by dragging a window's title bar:",
            lines: [
                "\u{2022}  onto the middle of a window: the two swap places",
                "\u{2022}  onto the edge of a window: the two share its space",
                "\u{2022}  to the edge of the screen: a full column or row",
                "A preview shows the result before you let go.",
                "Drag the border between two windows to resize them.",
            ],
            keys,
            autostart,
        },
        Intro::News => Content {
            window: "What's new in Tilework",
            title: "Tilework has been updated",
            lead: "Your settings and your window arrangement are kept.",
            heading: "New in this version:",
            lines: [
                "\u{2022}  A settings window: right-click the Tilework icon, then Settings",
                "\u{2022}  Keep programs out of the tiles, or let one window float",
                "\u{2022}  Move the focus and your windows with the keyboard",
                "\u{2022}  Windows keep their places when new ones open and after restarts",
                "\u{2022}  Light and dark mode, following Windows",
            ],
            keys,
            autostart,
        },
    }
}

pub(super) const ID_GOT_IT: usize = 2; // Esc
pub(super) const ID_OK: usize = 1; // Enter
pub(super) const ID_SETTINGS: usize = 100;
pub(super) const ID_AUTOSTART: usize = 101;
pub(super) const ID_AUTOSTART_NOTE: usize = 102;
pub(super) const ID_TITLE: usize = 110;
pub(super) const ID_LEAD: usize = 111;
pub(super) const ID_HEADING: usize = 112;
pub(super) const ID_LINE: usize = 120; // + line
pub(super) const ID_KEYS_HEADING: usize = 130;
pub(super) const ID_ACTION: usize = 140; // + row
pub(super) const ID_KEY: usize = 150; // + row
pub(super) const ID_TRAY: usize = 160;

/// Client size and every control of the window.
pub(super) fn layout(dpi: u32) -> ((i32, i32), Vec<(usize, Rect)>) {
    let r = |x, y, w, h| ui::at(dpi, x, y, w, h);
    let mut items = vec![(ID_TITLE, r(24, 18, 560, 32)), (ID_LEAD, r(24, 58, 560, 40)), (ID_HEADING, r(24, 108, 560, 24))];
    for i in 0..5 { items.push((ID_LINE + i, r(32, 134 + 23 * i as i32, 552, 22))); }
    items.push((ID_KEYS_HEADING, r(24, 256, 560, 23)));
    for i in 0..5 {
        let y = 282 + 23 * i as i32;
        items.push((ID_ACTION + i, r(32, y, 256, 22)));
        items.push((ID_KEY + i, r(296, y, 288, 22)));
    }
    items.push((ID_TRAY, r(24, 402, 560, 42)));
    items.push((ID_AUTOSTART, r(24, 450, 420, 24)));
    items.push((ID_AUTOSTART_NOTE, r(44, 476, 540, 22)));
    items.push((ID_SETTINGS, r(346, 508, 130, 30)));
    items.push((ID_GOT_IT, r(488, 508, 96, 30)));
    ((scaled(608, dpi), scaled(554, dpi)), items)
}

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    static FONT: Cell<Fonts> = const { Cell::new(Fonts::NONE) };
    static LAST_FOCUS: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

impl<P: Win> App<P> {
    pub(super) fn intro_content(&self, intro: Intro) -> Content {
        content(intro, &self.cfg.hotkeys, &self.hotkey_status, self.p.autostart())
    }

    /// Records that the introduction was seen, so it does not come back by itself.
    pub(super) fn intro_shown(&mut self) {
        self.save_settings(&[(SEEN_KEY, &NEWS.to_string())]);
    }
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

pub(super) fn show_content(window: HWND, content: &Content) {
    let title: Vec<u16> = super::wide(content.window);
    unsafe { let _ = SetWindowTextW(window, PCWSTR(title.as_ptr())); }
    set_text(window, ID_TITLE, content.title);
    set_text(window, ID_LEAD, content.lead);
    set_text(window, ID_HEADING, content.heading);
    for (i, line) in content.lines.iter().enumerate() { set_text(window, ID_LINE + i, line); }
    for (i, (what, keys)) in content.keys.iter().enumerate() {
        set_text(window, ID_ACTION + i, what);
        set_text(window, ID_KEY + i, keys);
    }
    show_autostart(window, content.autostart);
}

fn show_autostart(window: HWND, autostart: Option<bool>) {
    set_check(window, ID_AUTOSTART, autostart == Some(true));
    unsafe { let _ = EnableWindow(control(window, ID_AUTOSTART), autostart.is_some()); }
    set_text(window, ID_AUTOSTART_NOTE, if autostart.is_none() { "Only the installed version can start with Windows." } else { "" });
}

pub(super) const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0);

fn window_size(dpi: u32) -> (i32, i32) { ui::window_size(layout(dpi).0, STYLE, dpi) }

fn arrange(window: HWND, dpi: u32) {
    ui::arrange(window, layout(dpi).1.into_iter(), &[ID_TITLE], dpi, &FONT);
}

/// Creates the window and its controls without showing it.
pub(super) fn create(x: i32, y: i32, dpi: u32, dark: bool) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = w!("TileworkWelcome");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc), hInstance: instance.into(), lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default(),
            ..Default::default()
        });
        let (w, h) = window_size(dpi);
        let window = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Welcome to Tilework"), STYLE, x, y, w, h, None, None, Some(instance.into()), None)
            .map_err(|e| log(&format!("could not create the welcome window: {e}"))).ok()?;
        let ui = Builder { window };
        ui.label(ID_TITLE, "");
        ui.paragraph(ID_LEAD, "");
        ui.label(ID_HEADING, "");
        for i in 0..5 { ui.label(ID_LINE + i, ""); }
        ui.label(ID_KEYS_HEADING, "Keyboard shortcuts (you can change them in the settings):");
        for i in 0..5 {
            ui.label(ID_ACTION + i, "");
            ui.label(ID_KEY + i, "");
        }
        ui.paragraph(ID_TRAY, TRAY_HINT);
        ui.check(ID_AUTOSTART, "Start Tilework with Windows");
        ui.label(ID_AUTOSTART_NOTE, "");
        ui.button(ID_SETTINGS, "Open settings");
        ui.button(ID_GOT_IT, "Got it");
        arrange(window, dpi);
        ui::apply_theme(window, dark);
        Some(window)
    }
}

/// Opens the introduction on the monitor under the cursor, or brings the open one forward.
pub(super) fn open(intro: Intro) {
    let Some(content) = with_app(|app| app.intro_content(intro)) else { return };
    let existing = WINDOW.with(Cell::get);
    if !existing.is_invalid() {
        show_content(existing, &content);
        unsafe { let _ = ShowWindow(existing, SW_RESTORE); let _ = SetForegroundWindow(existing); }
        return;
    }
    let (work, dpi) = ui::cursor_monitor();
    let dpi = ui::fitting_dpi(dpi, work, layout(96).0);
    let (w, h) = window_size(dpi);
    let Some(window) = create(work.x + (work.w - w) / 2, work.y + ((work.h - h) / 2).max(0), dpi, ui::system_dark()) else { return };
    WINDOW.with(|c| c.set(window));
    show_content(window, &content);
    unsafe {
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(control(window, ID_GOT_IT)));
    }
    with_app(|app| app.intro_shown());
}

pub(super) fn close() {
    let window = WINDOW.with(Cell::get);
    if !window.is_invalid() { unsafe { let _ = DestroyWindow(window); } }
}

/// Dialog keyboard handling for the message loop.
pub(super) fn dialog_message(msg: &MSG) -> bool {
    let window = WINDOW.with(Cell::get);
    !window.is_invalid() && unsafe { IsDialogMessageW(window, msg).as_bool() }
}

fn command(window: HWND, id: usize) {
    match id {
        ID_OK => {
            let focused = unsafe { GetFocus() };
            if !focused.is_invalid() && focused != window { unsafe { SendMessageW(focused, BM_CLICK, None, None); } }
        }
        ID_GOT_IT => unsafe { let _ = DestroyWindow(window); },
        ID_SETTINGS => {
            unsafe { let _ = DestroyWindow(window); }
            super::settings_ui::open(None);
        }
        ID_AUTOSTART => {
            let on = checked(window, id);
            let done = with_app(|app| app.set_autostart(on));
            if let Some(autostart) = with_app(|app| app.p.autostart()) { show_autostart(window, autostart); }
            if done == Some(false) { set_text(window, ID_AUTOSTART_NOTE, "Windows did not accept the change. The log has the details."); }
        }
        _ => {}
    }
}

fn tone(id: usize) -> Tone {
    if matches!(id, ID_AUTOSTART_NOTE | ID_TRAY) { Tone::Hint } else { Tone::Normal }
}

unsafe extern "system" fn window_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    callback_guard(|| {
        if let Some(result) = ui::theme_message(window, msg, wp, lp, tone) { return result; }
        match msg {
            WM_COMMAND => {
                if (wp.0 >> 16) & 0xFFFF == 0 { command(window, wp.0 & 0xFFFF); }
                LRESULT(0)
            }
            WM_CLOSE => { command(window, ID_GOT_IT); LRESULT(0) }
            WM_ACTIVATE => {
                if wp.0 & 0xFFFF == WA_INACTIVE as usize {
                    LAST_FOCUS.with(|f| f.set(unsafe { GetFocus() }));
                } else {
                    // Changed in the settings window or the tray menu meanwhile.
                    if let Some(autostart) = with_app(|app| app.p.autostart()) { show_autostart(window, autostart); }
                    ui::restore_focus(window, LAST_FOCUS.with(Cell::get), ID_GOT_IT);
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
                if WINDOW.with(Cell::get) == window { WINDOW.with(|w| w.set(HWND::default())); }
                LAST_FOCUS.with(|f| f.set(HWND::default()));
                ui::release_fonts(&FONT);
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
        }
    })
}

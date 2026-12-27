//! End-to-end tests: the real `app::run` with the real `Platform` against real windows of other
//! processes, on a desktop of their own that is never shown. Opt-in, because they create desktops
//! and start processes and take about a minute:
//!
//! ```text
//! cargo test --locked e2e -- --ignored --test-threads=1
//! ```
//!
//! What a hidden desktop lacks is supplied by `crate::seam` (compiled into test builds only):
//! foreground window, cursor, virtual desktop id, global shortcuts, the Snap setting, autostart and
//! the light/dark setting. Input arrives as window messages; nothing is injected into the session.

use super::*;
use crate::hotkeys::{Action, Direction};
use crate::seam::{self, Hidden};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::NotifyWinEvent;
use windows::Win32::UI::Controls::{TCM_GETCURSEL, TCM_GETITEMRECT};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetActiveWindow, SetKeyboardState, VK_CONTROL, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB};

pub(super) const WM_RUN: u32 = WM_APP + 90;
const DESKTOP_PREFIX: &str = "TileworkE2E";
const FIXTURE_ARG: &str = "e2e-fixture|";
const GENERIC_ALL: u32 = 0x1000_0000;
const QUIET: &str = "intro_seen=1\nfocus_follows_mouse=false\ncheck_updates=false\n";

type Job = Box<dyn FnOnce() + Send>;

/// Runs a closure posted to the app's main window, on the app's thread.
pub(super) fn run_posted(lp: LPARAM) {
    let job = unsafe { Box::from_raw(lp.0 as *mut Job) };
    job();
}

fn thread_desktop_name() -> String {
    unsafe {
        let Ok(desktop) = GetThreadDesktop(GetCurrentThreadId()) else { return String::new() };
        let mut name = [0u16; 128];
        if GetUserObjectInformationW(HANDLE(desktop.0), UOI_NAME, Some(name.as_mut_ptr().cast()), 256, None).is_err() { return String::new(); }
        String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(0)])
    }
}

/// Moves the calling thread to the hidden desktop. Without it no window may be created.
fn enter(desktop: isize) {
    unsafe {
        SetThreadDesktop(HDESK(desktop as *mut _)).expect("switch to the hidden desktop");
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    assert!(thread_desktop_name().starts_with(DESKTOP_PREFIX), "not on the hidden desktop");
}

fn pump(wait_ms: u32) {
    unsafe {
        MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&msg); }
    }
}

fn find(class: &str, title: Option<&str>) -> Option<isize> {
    let class = wide(class);
    let title = title.map(wide);
    let title = title.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr()));
    unsafe { FindWindowW(PCWSTR(class.as_ptr()), title) }.ok().map(id_of)
}

/// The visible edges, asked from DWM independently of the code under test.
fn visible(h: isize) -> Rect {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(hwnd_of(h), DWMWA_EXTENDED_FRAME_BOUNDS, (&mut r as *mut RECT).cast(), 16).expect("frame bounds"); }
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn outer(h: isize) -> Rect {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd_of(h), &mut r).expect("window rectangle"); }
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn work_area() -> Rect {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
        let r = info.rcWork;
        Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
}

fn near(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() <= 1 && (a.y - b.y).abs() <= 1 && (a.w - b.w).abs() <= 2 && (a.h - b.h).abs() <= 2
}

/// The windows cover the area without gaps or overlaps (to a pixel per edge).
fn covers(windows: &[isize], area: Rect) -> bool {
    let rects: Vec<Rect> = windows.iter().map(|&h| visible(h)).collect();
    let inside = rects.iter().all(|r| r.x >= area.x - 1 && r.y >= area.y - 1 && r.right() <= area.right() + 1 && r.bottom() <= area.bottom() + 1);
    let size: i64 = rects.iter().map(|r| i64::from(r.w) * i64::from(r.h)).sum();
    let slack = i64::from(area.w + area.h) * 2 * windows.len() as i64;
    let apart = rects.iter().enumerate().all(|(i, a)| rects.iter().skip(i + 1).all(|b|
        a.right().min(b.right()) - a.x.max(b.x) <= 1 || a.bottom().min(b.bottom()) - a.y.max(b.y) <= 1));
    inside && apart && (size - i64::from(area.w) * i64::from(area.h)).abs() <= slack
}

fn text(h: isize) -> String {
    let mut buffer = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd_of(h), &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..n])
}

fn item(window: isize, id: usize) -> isize { id_of(ui::control(hwnd_of(window), id)) }

fn send(h: isize, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(hwnd_of(h), msg, Some(WPARAM(wp)), Some(LPARAM(lp))).0 }
}

fn post(h: isize, msg: u32, wp: usize, lp: isize) {
    unsafe { PostMessageW(Some(hwnd_of(h)), msg, WPARAM(wp), LPARAM(lp)).expect("post message"); }
}

fn list_entries(list: isize) -> Vec<String> {
    (0..send(list, LB_GETCOUNT, 0, 0)).map(|i| {
        let mut buffer = [0u16; 512];
        let n = send(list, LB_GETTEXT, i as usize, buffer.as_mut_ptr() as isize).max(0) as usize;
        String::from_utf16_lossy(&buffer[..n])
    }).collect()
}

/// A window of another process on the hidden desktop.
struct Fixture { hwnd: isize, process: HANDLE }

struct Desk {
    dir: PathBuf,
    name: String,
    desktop: isize,
    app: Option<std::thread::JoinHandle<Vec<String>>>,
    main: isize,
    processes: Vec<HANDLE>,
    autostart: Option<bool>,
    log: Vec<String>,
}

impl Desk {
    fn start(&mut self) {
        let (desktop, config, autostart) = (self.desktop, self.dir.join("config.ini"), self.autostart);
        self.app = Some(std::thread::spawn(move || {
            enter(desktop);
            seam::install(Hidden { config, desktop: 0x7157, autostart, ..Default::default() });
            run(None);
            seam::with(|s| std::mem::take(&mut s.log)).unwrap_or_default()
        }));
        let start = Instant::now();
        loop {
            if let Some(main) = find("TileworkMain", None) { self.main = main; break; }
            assert!(start.elapsed() < Duration::from_secs(10) && !self.app.as_ref().is_some_and(|a| a.is_finished()), "Tilework did not start");
            pump(10);
        }
        // Answered by the message loop, so the start-up is over.
        self.sync();
    }

    fn stop(&mut self) {
        let Some(app) = self.app.take() else { return };
        post(self.main, WM_CLOSE, 0, 0);
        let start = Instant::now();
        while !app.is_finished() && start.elapsed() < Duration::from_secs(10) { pump(10); }
        assert!(app.is_finished(), "Tilework did not exit");
        self.log = app.join().expect("app thread");
    }

    fn on_app<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static) -> R {
        let (tx, rx) = mpsc::channel();
        let job: Job = Box::new(move || { let _ = tx.send(f()); });
        post(self.main, WM_RUN, 0, Box::into_raw(Box::new(job)) as isize);
        rx.recv_timeout(Duration::from_secs(10)).expect("the app thread answers")
    }

    /// Everything posted before has been handled.
    fn sync(&self) { self.on_app(|| ()); }

    fn read<R: Send + 'static>(&self, f: impl FnOnce(&mut App) -> R + Send + 'static) -> R {
        self.on_app(|| APP.with(|a| f(a.borrow_mut().as_mut().expect("app"))))
    }

    fn hidden<R: Send + 'static>(&self, f: impl FnOnce(&mut Hidden) -> R + Send + 'static) -> R {
        self.on_app(|| seam::with(f).expect("hidden state"))
    }

    #[track_caller]
    fn wait(&self, what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > Duration::from_secs(seconds) {
                let log = self.hidden(|s| s.log.iter().rev().take(15).rev().cloned().collect::<Vec<_>>());
                let mut windows = Vec::new();
                for h in Platform::new().all_top_level() {
                    let class = Platform::new().class_name(h);
                    if class == "TileworkFixture" { windows.push(format!("{} {:?}", text(h), visible(h))); }
                }
                panic!("timed out waiting for {what}\nwindows: {windows:#?}\nlog: {log:#?}");
            }
            pump(15);
        }
    }

    /// Lets the app's timers run for a while, for checks that nothing changes.
    fn settle(&self, ms: u64) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) { pump(15); }
    }

    /// Starts a window in a process of its own; `program` is its file name without `.exe`.
    fn open(&mut self, program: &str, title: &str, min: (i32, i32)) -> isize { self.spawn(program, title, min).hwnd }

    fn spawn(&mut self, program: &str, title: &str, min: (i32, i32)) -> Fixture {
        let exe = self.dir.join(format!("{program}.exe"));
        if !exe.exists() { std::fs::copy(std::env::current_exe().unwrap(), &exe).expect("copy fixture program"); }
        let offset = 40 * self.processes.len() as i32;
        let mut command = wide(&format!(
            "\"{}\" \"{FIXTURE_ARG}{title}|{}|{}|700|500|{}|{}|{}\" app::e2e_tests::fixture_process --ignored --exact --test-threads=1",
            exe.display(), 120 + offset, 90 + offset, min.0, min.1, std::process::id()));
        let mut station = [0u16; 128];
        unsafe {
            let handle = GetProcessWindowStation().expect("window station");
            GetUserObjectInformationW(HANDLE(handle.0), UOI_NAME, Some(station.as_mut_ptr().cast()), 256, None).expect("station name");
        }
        let station = String::from_utf16_lossy(&station[..station.iter().position(|&c| c == 0).unwrap_or(0)]);
        let mut desktop = wide(&format!("{station}\\{}", self.name));
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(desktop.as_mut_ptr()), ..Default::default() };
        let mut info = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(None, Some(PWSTR(command.as_mut_ptr())), None, None, false, CREATE_NO_WINDOW, None, None, &startup, &mut info).expect("start fixture");
            let _ = CloseHandle(info.hThread);
        }
        self.processes.push(info.hProcess);
        let start = Instant::now();
        loop {
            if let Some(hwnd) = find("TileworkFixture", Some(title))
                && unsafe { IsWindowVisible(hwnd_of(hwnd)).as_bool() } { return Fixture { hwnd, process: info.hProcess }; }
            assert!(start.elapsed() < Duration::from_secs(15), "fixture {title} did not appear");
            pump(10);
        }
    }

    /// Posts the message Windows would send for the registered shortcut of `action`.
    fn press(&self, action: Action) {
        let id = action.id();
        assert!(self.hidden(move |s| s.hotkeys.contains_key(&id)), "{action:?} has no registered shortcut");
        post(self.main, WM_HOTKEY, id as usize, 0);
        self.sync();
    }

    fn foreground(&self, h: isize) {
        self.hidden(move |s| s.foreground = h);
        unsafe { NotifyWinEvent(EVENT_SYSTEM_FOREGROUND, hwnd_of(h), 0, 0); }
        self.sync();
    }

    fn open_settings(&self) -> isize {
        self.on_app(|| settings_ui::open(None));
        find("TileworkSettings", None).expect("settings window")
    }

    fn click_at(&self, control: isize, x: i32, y: i32) {
        let at = ((y as isize) << 16) | (x as isize & 0xFFFF);
        post(control, WM_LBUTTONDOWN, 1, at);
        post(control, WM_LBUTTONUP, 0, at);
        self.sync();
    }

    #[track_caller]
    fn click(&self, window: isize, id: usize) {
        let control = item(window, id);
        assert!(control != 0 && unsafe { IsWindowVisible(hwnd_of(control)).as_bool() && IsWindowEnabled(hwnd_of(control)).as_bool() }, "control {id} is not usable");
        let mut r = RECT::default();
        unsafe { GetClientRect(hwnd_of(control), &mut r).unwrap(); }
        // A check box only reacts on its box and label, so click near the left edge.
        self.click_at(control, 8, r.bottom / 2);
    }

    fn show_tab(&self, settings: isize, page: usize) {
        let tabs = item(settings, settings_ui::ID_TABS);
        let mut r = RECT::default();
        send(tabs, TCM_GETITEMRECT, page, &mut r as *mut RECT as isize);
        self.click_at(tabs, (r.left + r.right) / 2, (r.top + r.bottom) / 2);
        assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), page as isize);
    }

    #[track_caller]
    fn select(&self, window: isize, id: usize, entry: &str) {
        let list = item(window, id);
        let entries = list_entries(list);
        let index = entries.iter().position(|e| e.contains(entry)).unwrap_or_else(|| panic!("{entry} is not in {entries:?}"));
        let mut r = RECT::default();
        send(list, LB_GETITEMRECT, index, &mut r as *mut RECT as isize);
        self.click_at(list, r.left + 5, (r.top + r.bottom) / 2);
        assert_eq!(send(list, LB_GETCURSEL, 0, 0), index as isize);
    }

    fn focused(&self) -> isize { self.on_app(|| id_of(unsafe { GetFocus() })) }

    fn focus_control(&self, window: isize, id: usize) {
        let control = item(window, id);
        self.on_app(move || unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd_of(control))); });
    }

    /// A key press delivered to the focused control, through the app's own message loop.
    fn key(&self, vk: u16) {
        let target = self.focused();
        assert!(target != 0, "no control has the focus");
        post(target, WM_KEYDOWN, vk as usize, 1);
        post(target, WM_KEYUP, vk as usize, 0xC000_0001u32 as isize);
        self.sync();
    }

    fn ctrl_tab(&self) {
        let ctrl = |down: bool| move || unsafe {
            let mut state = [0u8; 256];
            if down { state[VK_CONTROL.0 as usize] = 0x80; }
            SetKeyboardState(&state).expect("key state of this thread");
        };
        self.on_app(ctrl(true));
        self.key(VK_TAB.0);
        self.on_app(ctrl(false));
    }

    fn type_text(&self, window: isize, id: usize, value: &str) {
        let edit = item(window, id);
        self.focus_control(window, id);
        send(edit, 0x00B1, 0, -1); // EM_SETSEL: all
        for c in value.encode_utf16() { post(edit, WM_CHAR, c as usize, 1); }
        self.sync();
    }

    /// Lets the hook read one combination: modifiers down, key down and up, modifiers up.
    fn keys(&self, combination: &'static [u32]) {
        self.on_app(move || {
            for &vk in combination { settings_ui::hook_key(vk, true); }
            for &vk in combination.iter().rev() { settings_ui::hook_key(vk, false); }
        });
        self.sync();
    }

    fn config(&self) -> String { std::fs::read_to_string(self.dir.join("config.ini")).unwrap_or_default() }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if let Some(app) = self.app.take() {
            unsafe { let _ = PostMessageW(Some(hwnd_of(self.main)), WM_CLOSE, WPARAM(0), LPARAM(0)); }
            let start = Instant::now();
            while !app.is_finished() && start.elapsed() < Duration::from_secs(5) { pump(10); }
        }
        for process in self.processes.drain(..) {
            unsafe {
                let _ = TerminateProcess(process, 0);
                WaitForSingleObject(process, 5000);
                let _ = CloseHandle(process);
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs a test on a fresh hidden desktop with a fresh settings folder. `body` starts Tilework.
fn e2e(config: &str, autostart: Option<bool>, body: impl FnOnce(&mut Desk) + Send + 'static) {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let name = format!("{DESKTOP_PREFIX}-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::SeqCst));
    let dir = std::env::temp_dir().join(&name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    if !config.is_empty() { std::fs::write(dir.join("config.ini"), config).unwrap(); }
    // As `main` does, so monitor scales are reported as the released program sees them.
    unsafe { let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    let desktop_name = wide(&name);
    let desktop = unsafe { CreateDesktopW(PCWSTR(desktop_name.as_ptr()), None, None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL, None) }.expect("hidden desktop").0 as isize;
    let result = std::thread::spawn(move || {
        enter(desktop);
        let mut desk = Desk { dir, name, desktop, app: None, main: 0, processes: Vec::new(), autostart, log: Vec::new() };
        body(&mut desk);
        desk.stop();
    }).join();
    unsafe { let _ = CloseDesktop(HDESK(desktop as *mut _)); }
    if let Err(panic) = result { std::panic::resume_unwind(panic); }
}

// ---------- the fixture program ----------

static MIN_SIZE: (std::sync::atomic::AtomicI32, std::sync::atomic::AtomicI32) = (std::sync::atomic::AtomicI32::new(0), std::sync::atomic::AtomicI32::new(0));

unsafe extern "system" fn fixture_proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            let (w, h) = (MIN_SIZE.0.load(Ordering::SeqCst), MIN_SIZE.1.load(Ordering::SeqCst));
            if w > 0 { info.ptMinTrackSize = POINT { x: w, y: h }; }
            LRESULT(0)
        }
        WM_DESTROY => { unsafe { PostQuitMessage(0); } LRESULT(0) }
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

/// Not a test: the body of the processes the tests start. Without their argument it does nothing.
#[test]
#[ignore = "helper process of the end-to-end tests"]
fn fixture_process() {
    let Some(spec) = std::env::args().find_map(|a| a.strip_prefix(FIXTURE_ARG).map(str::to_string)) else { return };
    let parts: Vec<&str> = spec.split('|').collect();
    let number = |i: usize| parts[i].parse::<i32>().expect("number");
    // Started on the hidden desktop; anywhere else nothing may appear.
    if !thread_desktop_name().starts_with(DESKTOP_PREFIX) { std::process::exit(3); }
    MIN_SIZE.0.store(number(5), Ordering::SeqCst);
    MIN_SIZE.1.store(number(6), Ordering::SeqCst);
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let parent = OpenProcess(PROCESS_SYNCHRONIZE, false, number(7) as u32).expect("parent");
        let instance = GetModuleHandleW(None).expect("module");
        let class = w!("TileworkFixture");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fixture_proc), hInstance: instance.into(), lpszClassName: class, ..Default::default() });
        let title = wide(parts[0]);
        CreateWindowExW(WINDOW_EX_STYLE(0), class, PCWSTR(title.as_ptr()), WS_OVERLAPPEDWINDOW | WS_VISIBLE, number(1), number(2), number(3), number(4), None, None, Some(instance.into()), None).expect("fixture window");
        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed() < Duration::from_secs(120) {
            if MsgWaitForMultipleObjects(Some(&[parent]), false, 1000, QS_ALLINPUT) == WAIT_OBJECT_0 { break; }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT { std::process::exit(0); }
                DispatchMessageW(&msg);
            }
        }
    }
}

// ---------- tiling ----------

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn windows_are_tiled_edge_to_edge_and_close_up() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let one = d.open("alpha", "one", (0, 0));
        d.start();
        d.wait("one window filling the work area", 10, || near(visible(one), area));
        // The visible edges are placed, not the outer ones with their invisible borders.
        assert!(outer(one).w > visible(one).w, "this Windows has no invisible borders: {:?}", outer(one));
        let mut all = vec![one];
        for title in ["two", "three", "four", "five"] {
            all.push(d.open("alpha", title, (0, 0)));
            d.wait(&format!("{} windows covering the work area", all.len()), 10, || covers(&all, area));
            match all.len() {
                2 => assert!(all.iter().all(|&h| visible(h).h >= area.h - 2 && (visible(h).w - area.w / 2).abs() <= 2)),
                4 => assert!(all.iter().all(|&h| (visible(h).w - area.w / 2).abs() <= 2 && (visible(h).h - area.h / 2).abs() <= 2)),
                5 => assert_eq!(all.iter().filter(|&&h| visible(h).h >= area.h - 2).count(), 1, "the fifth window opens a third column"),
                _ => {}
            }
        }
        // A window that moves itself is put back.
        let tile = visible(one);
        unsafe { SetWindowPos(hwnd_of(one), None, 300, 300, 500, 400, SWP_NOZORDER | SWP_NOACTIVATE).unwrap(); }
        d.wait("a displaced window returning to its tile", 10, || near(visible(one), tile));
        for index in [4, 1] {
            post(all.remove(index), WM_CLOSE, 0, 0);
            d.wait("the neighbours taking the space", 10, || covers(&all, area));
        }
        assert!(!seam::SNAP.load(Ordering::SeqCst), "Snap is off while tiling");
        d.stop();
        assert!(seam::SNAP.load(Ordering::SeqCst), "Snap is restored on exit");
        assert!(d.log.iter().any(|l| l == "exit"), "{:?}", d.log);
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn pausing_minimizing_and_maximizing_keep_the_tiles() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let all = [d.open("alpha", "one", (0, 0)), d.open("alpha", "two", (0, 0)), d.open("alpha", "three", (0, 0))];
        d.start();
        d.wait("three tiles", 10, || covers(&all, area));
        let tiles = all.map(visible);
        let same = |d: &Desk, what: &str| d.wait(what, 10, || all.iter().zip(tiles).all(|(&h, r)| near(visible(h), r)));

        // A click on the tray icon pauses: windows are left where they are put.
        post(d.main, WM_TRAY, 0, WM_LBUTTONUP as isize);
        d.sync();
        assert!(seam::SNAP.load(Ordering::SeqCst), "Snap is back while paused");
        assert!(d.read(|a| a.tray_tip().contains("OFF")));
        unsafe { SetWindowPos(hwnd_of(all[0]), None, 200, 200, 500, 400, SWP_NOZORDER | SWP_NOACTIVATE).unwrap(); }
        let moved = visible(all[0]);
        d.settle(2000);
        assert!(near(visible(all[0]), moved), "a paused desktop is not touched");
        d.press(Action::ToggleTiling);
        same(d, "the tiles after resuming");
        assert!(!seam::SNAP.load(Ordering::SeqCst));

        // The neighbours that change are the ones sharing a column or row with `two`.
        let [a, b, c] = all;
        let (ra, rb, rc) = (tiles[0], tiles[1], tiles[2]);
        // Minimized: its place is kept in the layout, and whoever shares the column uses the room.
        unsafe { let _ = ShowWindow(hwnd_of(b), SW_SHOWMINNOACTIVE); }
        d.wait("the others covering the area", 10, || covers(&[a, c], area));
        unsafe { let _ = ShowWindow(hwnd_of(b), SW_RESTORE); }
        same(d, "the minimized window back on its tile");
        // Maximized: nobody else moves.
        unsafe { let _ = ShowWindow(hwnd_of(b), SW_SHOWMAXIMIZED); }
        d.settle(2200);
        assert!(near(visible(a), ra) && near(visible(c), rc), "neighbours keep their places");
        unsafe { let _ = ShowWindow(hwnd_of(b), SW_RESTORE); }
        same(d, "the maximized window back on its tile");
        assert!(near(visible(b), rb));
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn float_equalise_focus_and_swap_by_shortcut() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let a = d.open("alpha", "one", (0, 0));
        d.start();
        let b = d.open("alpha", "two", (0, 0));
        d.wait("two tiles", 10, || covers(&[a, b], area));
        let c = d.open("alpha", "three", (0, 0));
        d.wait("three tiles", 10, || covers(&[a, b, c], area));
        let tiles = [a, b, c].map(visible);
        // `a` has a full column; `b` and `c` share the other.
        let column = if visible(a).h >= area.h - 2 { a } else { b };
        let stacked: Vec<isize> = [a, b, c].into_iter().filter(|&h| h != column).collect();
        let (top, bottom) = if visible(stacked[0]).y < visible(stacked[1]).y { (stacked[0], stacked[1]) } else { (stacked[1], stacked[0]) };
        let left_is_column = visible(column).x < visible(top).x;
        let (toward_stack, toward_column) = if left_is_column { (Direction::Right, Direction::Left) } else { (Direction::Left, Direction::Right) };

        d.foreground(column);
        d.wait("the focus frame on the focused window", 5, || find("TileworkFocusBorder", None).is_some_and(|f| unsafe { IsWindowVisible(hwnd_of(f)).as_bool() } && near(outer(f), visible(column))));
        let focused = |d: &Desk| d.hidden(|s| s.foreground);
        d.press(Action::Focus(toward_stack));
        assert!([top, bottom].contains(&focused(d)));
        d.foreground(top);
        d.press(Action::Focus(Direction::Down));
        assert_eq!(focused(d), bottom);
        d.press(Action::Focus(Direction::Down));
        assert_eq!(focused(d), bottom, "nothing below");
        d.press(Action::Focus(toward_column));
        assert_eq!(focused(d), column);

        let (was_column, was_top) = (visible(column), visible(top));
        d.foreground(top);
        d.press(Action::Swap(toward_column));
        d.wait("the two windows exchanged", 10, || near(visible(top), was_column) && near(visible(column), was_top));
        d.press(Action::Swap(toward_stack));
        d.wait("the exchange undone", 10, || near(visible(top), was_top) && near(visible(column), was_column));

        // Float: the window gets its own place again and the others take the room.
        d.foreground(top);
        d.press(Action::ToggleFloat);
        let others = [column, bottom];
        d.wait("the other two filling the area", 10, || covers(&others, area));
        d.wait("the floating window leaving its tile", 5, || !near(visible(top), was_top));
        let free = visible(top);
        d.settle(2000);
        assert!(near(visible(top), free), "a floating window is left alone");
        d.press(Action::ToggleFloat);
        d.wait("the window back in its place", 10, || [a, b, c].iter().zip(tiles).all(|(&h, r)| near(visible(h), r)));

        // Drag the border between the columns, then make all tiles equal.
        d.hidden(move |s| s.cursor = Some((if left_is_column { was_column.right() } else { was_column.x }, was_column.y + 100)));
        let widened = Rect::new(if left_is_column { was_column.x } else { was_column.x - 200 }, was_column.y, was_column.w + 200, was_column.h);
        let (window, border) = (outer(column), visible(column));
        unsafe { NotifyWinEvent(EVENT_SYSTEM_MOVESIZESTART, hwnd_of(column), 0, 0); }
        d.sync();
        unsafe { SetWindowPos(hwnd_of(column), None, window.x + widened.x - border.x, window.y, window.w + 200, window.h, SWP_NOZORDER | SWP_NOACTIVATE).unwrap(); }
        unsafe { NotifyWinEvent(EVENT_SYSTEM_MOVESIZEEND, hwnd_of(column), 0, 0); }
        d.wait("the neighbours following the dragged border", 10, || covers(&[a, b, c], area) && near(visible(column), widened));
        d.press(Action::Equalise);
        d.wait("equal tiles again", 10, || [a, b, c].iter().zip(tiles).all(|(&h, r)| near(visible(h), r)));
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn the_tray_menu_actions_reach_the_window_in_front() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let (a, b) = (d.open("alpha", "one", (0, 0)), d.open("beta", "two", (0, 0)));
        d.start();
        d.wait("two tiles", 10, || covers(&[a, b], area));
        let tiles = [a, b].map(visible);
        // What opening the menu and picking an entry does; the popup itself would wait for a user.
        let choose = |d: &Desk, command: usize| d.read(move |app| { app.menu_snapshot(); app.menu_command(command); });
        d.foreground(b);
        choose(d, MENU_FLOAT);
        d.wait("the floating window leaving its tile", 10, || near(visible(a), area) && !near(visible(b), tiles[1]));
        choose(d, MENU_FLOAT);
        d.wait("it back in its place", 10, || near(visible(a), tiles[0]) && near(visible(b), tiles[1]));
        choose(d, MENU_EXCLUDE);
        d.wait("the excluded program released", 10, || near(visible(a), area));
        assert!(d.config().contains("excluded_programs=beta.exe\n"), "{}", d.config());
        d.foreground(b);
        choose(d, MENU_EXCLUDE);
        d.wait("tiled again", 10, || covers(&[a, b], area));
        assert!(d.config().contains("excluded_programs=\n"), "{}", d.config());
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn dragging_a_window_onto_another_swaps_them_with_a_preview() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let (a, b) = (d.open("alpha", "one", (0, 0)), d.open("alpha", "two", (0, 0)));
        d.start();
        d.wait("two tiles", 10, || covers(&[a, b], area));
        let (ra, rb) = (visible(a), visible(b));
        let shown = |class: &str| find(class, None).is_some_and(|w| unsafe { IsWindowVisible(hwnd_of(w)).as_bool() });
        // Grab the title bar, so Windows itself reports a move and not a resize.
        d.hidden(move |s| s.cursor = Some((ra.x + 200, ra.y + 12)));
        unsafe { NotifyWinEvent(EVENT_SYSTEM_MOVESIZESTART, hwnd_of(a), 0, 0); }
        d.sync();
        d.hidden(move |s| s.cursor = Some((rb.x + rb.w / 2, rb.y + rb.h / 2)));
        let from = outer(a);
        unsafe { SetWindowPos(hwnd_of(a), None, from.x + 60, from.y + 40, from.w, from.h, SWP_NOZORDER | SWP_NOACTIVATE).unwrap(); }
        d.wait("the drop preview", 2, || shown("TileworkOverlay"));
        // The end event never comes: the released button is noticed and the window dropped.
        d.wait("the windows exchanged", 10, || near(visible(a), rb) && near(visible(b), ra));
        assert!(!shown("TileworkOverlay"), "the preview goes away");
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn resting_the_mouse_on_a_window_focuses_it() {
    e2e("intro_seen=1\ncheck_updates=false\nfocus_delay_ms=100\n", None, |d| {
        let area = work_area();
        let (a, b) = (d.open("alpha", "one", (0, 0)), d.open("alpha", "two", (0, 0)));
        d.start();
        d.wait("two tiles", 10, || covers(&[a, b], area));
        let middle = |h: isize| { let r = visible(h); (r.x + r.w / 2, r.y + r.h / 2) };
        let (pa, pb) = (middle(a), middle(b));
        d.hidden(move |s| s.cursor = Some(pa));
        d.foreground(a);
        d.settle(300);
        d.hidden(move |s| s.cursor = Some(pb));
        d.wait("the window under the mouse focused", 5, || d.hidden(|s| s.foreground) == b);
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn a_restart_brings_every_window_back_to_its_place() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let all = [d.open("alpha", "one", (0, 0)), d.open("alpha", "two", (0, 0)), d.open("beta", "three", (0, 0)), d.open("beta", "four", (0, 0))];
        d.start();
        d.wait("four tiles", 10, || covers(&all, area));
        let first = all.map(visible);
        d.foreground(all[0]);
        d.press(Action::Swap(if first[0].x < area.x + area.w / 2 - 2 { Direction::Right } else { Direction::Left }));
        d.wait("a changed arrangement", 10, || !near(visible(all[0]), first[0]) && covers(&all, area));
        let arranged = all.map(visible);
        // Saved by the next poll.
        d.wait("the arrangement on disk", 10, || std::fs::read_to_string(d.dir.join("layout.txt")).is_ok_and(|t| t.contains("surface")));
        d.settle(1800);
        d.stop();
        for (i, &h) in all.iter().enumerate() {
            unsafe { SetWindowPos(hwnd_of(h), Some(HWND_TOP), 150 + 90 * (3 - i as i32), 120, 640, 480, SWP_NOACTIVATE).unwrap(); }
        }
        d.start();
        d.wait("the same places after the restart", 10, || all.iter().zip(arranged).all(|(&h, r)| near(visible(h), r)));
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn a_newcomer_that_does_not_fit_floats_until_there_is_room() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let min = (area.w * 45 / 100, area.h * 6 / 10);
        let (a, b) = (d.open("alpha", "one", min), d.open("alpha", "two", min));
        d.start();
        d.wait("two tiles", 10, || covers(&[a, b], area));
        let tiles = [a, b].map(visible);
        let c = d.open("alpha", "three", min);
        d.wait("the newcomer giving way", 30, || d.read(move |app| app.yielded.contains(&c)));
        d.wait("the older windows back on their tiles", 10, || near(visible(a), tiles[0]) && near(visible(b), tiles[1]));
        assert!(visible(c).h >= min.1 - 20);
        post(a, WM_CLOSE, 0, 0);
        d.wait("the floating window taking the free tile", 30, || covers(&[b, c], area));
    });
}

// ---------- the settings window ----------

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn exceptions_work_in_both_directions_from_the_settings_window() {
    e2e(QUIET, None, |d| {
        let area = work_area();
        let a = d.open("alpha", "one", (0, 0));
        let b = d.open("beta", "two", (0, 0));
        let free = visible(b);
        d.start();
        d.wait("two tiles", 10, || covers(&[a, b], area));
        let tile = visible(b);
        let settings = d.open_settings();
        d.show_tab(settings, 1);
        d.select(settings, settings_ui::ID_OPEN, "beta.exe");
        d.click(settings, settings_ui::ID_ADD_OPEN);
        d.wait("alpha alone", 10, || near(visible(a), area));
        d.wait("beta at its old size again", 5, || near(visible(b), free));
        assert!(d.config().contains("excluded_programs=beta.exe"), "{}", d.config());
        assert_eq!(list_entries(item(settings, settings_ui::ID_EXCEPTIONS)), ["beta.exe"]);

        d.select(settings, settings_ui::ID_EXCEPTIONS, "beta.exe");
        d.click(settings, settings_ui::ID_REMOVE);
        d.wait("beta tiled again", 10, || near(visible(b), tile) && covers(&[a, b], area));
        assert!(d.config().contains("excluded_programs=\n"), "{}", d.config());

        d.type_text(settings, settings_ui::ID_ADD_NAME, "alpha");
        d.key(VK_RETURN.0);
        d.wait("the typed program released", 10, || near(visible(b), area));
        assert!(d.config().contains("excluded_programs=alpha.exe"), "{}", d.config());
        assert_eq!(text(item(settings, settings_ui::ID_ADD_NAME)), "");
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn a_list_keeps_the_chosen_program_when_it_is_refilled() {
    e2e("intro_seen=1\nfocus_follows_mouse=false\ncheck_updates=false\nexcluded_programs=delta.exe|gamma.exe\n", None, |d| {
        d.open("beta", "two", (0, 0));
        d.open("gamma", "three", (0, 0));
        d.start();
        let settings = d.open_settings();
        d.show_tab(settings, 1);
        let open = item(settings, settings_ui::ID_OPEN);
        let excluded = item(settings, settings_ui::ID_EXCEPTIONS);
        let activate = |d: &Desk| { send(settings, WM_ACTIVATE, WA_ACTIVE as usize, 0); d.sync(); };

        // Nothing is chosen for the user.
        assert_eq!((send(open, LB_GETCURSEL, 0, 0), send(excluded, LB_GETCURSEL, 0, 0)), (-1, -1));
        send(settings, WM_COMMAND, settings_ui::ID_ADD_OPEN, 0);
        send(settings, WM_COMMAND, settings_ui::ID_REMOVE, 0);
        assert!(d.config().contains("excluded_programs=delta.exe|gamma.exe\n"), "{}", d.config());

        // A program that sorts first appears while the window is in the background.
        d.select(settings, settings_ui::ID_OPEN, "beta.exe");
        let first = d.spawn("alpha", "one", (0, 0));
        activate(d);
        assert_eq!(list_entries(open).len(), 2);
        let chosen = send(open, LB_GETCURSEL, 0, 0);
        assert!(chosen >= 0 && list_entries(open)[chosen as usize].contains("beta.exe"), "{chosen} {:?}", list_entries(open));
        d.click(settings, settings_ui::ID_ADD_OPEN);
        assert!(d.config().contains("excluded_programs=delta.exe|gamma.exe|beta.exe\n"), "{}", d.config());
        // The button has nothing to act on now; the keyboard focus moves on to its list.
        assert_eq!(d.focused(), open);

        // The chosen program closes: nothing else gets selected in its place.
        d.select(settings, settings_ui::ID_OPEN, "alpha.exe");
        unsafe { let _ = TerminateProcess(first.process, 0); WaitForSingleObject(first.process, 5000); }
        activate(d);
        assert_eq!(send(open, LB_GETCURSEL, 0, 0), -1, "{:?}", list_entries(open));

        // The same for the programs that are not tiled, when the file was edited by hand.
        d.select(settings, settings_ui::ID_EXCEPTIONS, "gamma.exe");
        let edited = d.config().replace("excluded_programs=delta.exe|", "excluded_programs=aaa.exe|delta.exe|");
        std::fs::write(d.dir.join("config.ini"), edited).unwrap();
        d.on_app(|| settings_ui::open(None));
        d.click(settings, settings_ui::ID_REMOVE);
        assert!(d.config().contains("excluded_programs=aaa.exe|delta.exe|beta.exe\n"), "{}", d.config());
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn the_settings_window_works_with_mouse_and_keyboard() {
    e2e(QUIET, Some(false), |d| {
        let area = work_area();
        let a = d.open("alpha", "one", (0, 0));
        d.start();
        d.wait("one tile", 10, || near(visible(a), area));
        let settings = d.open_settings();
        let checked = |id| send(item(settings, id), BM_GETCHECK, 0, 0) == 1;

        for (id, key, on) in [(settings_ui::ID_FOLLOW, "focus_follows_mouse", true), (settings_ui::ID_CHECK_UPDATES, "check_updates", true), (settings_ui::ID_VERBOSE, "verbose_log", true)] {
            d.click(settings, id);
            assert!(checked(id) == on && d.config().contains(&format!("{key}={on}\n")), "{key}: {}", d.config());
            // Space on the focused check box switches it back.
            d.focus_control(settings, id);
            d.key(VK_SPACE.0);
            assert!(checked(id) != on && d.config().contains(&format!("{key}={}\n", !on)), "{key}: {}", d.config());
        }
        assert!(!unsafe { IsWindowEnabled(hwnd_of(item(settings, settings_ui::ID_NUMBER))).as_bool() }, "no delay without hover focus");
        d.click(settings, settings_ui::ID_AUTOSTART);
        assert_eq!(d.hidden(|s| s.autostart), Some(true));

        // Numbers: typed and confirmed with Enter; nonsense goes back; out of range is clamped.
        d.type_text(settings, settings_ui::ID_NUMBER + 1, "7");
        d.key(VK_RETURN.0);
        assert!(d.config().contains("border_width=7\n"), "{}", d.config());
        d.type_text(settings, settings_ui::ID_NUMBER + 2, "99999");
        d.key(VK_RETURN.0);
        assert_eq!(text(item(settings, settings_ui::ID_NUMBER + 2)), "1000");
        d.click(settings, settings_ui::ID_RESET_ALL);
        assert!(d.config().contains("border_width=2\n") && d.config().contains("min_zone_width=260\n"), "{}", d.config());

        // Tab moves on, Ctrl+Tab turns the page.
        d.focus_control(settings, settings_ui::ID_CHECK_UPDATES);
        d.key(VK_TAB.0);
        assert_eq!(d.focused(), item(settings, settings_ui::ID_VERBOSE));
        for page in [1, 2, 3, 0] {
            d.ctrl_tab();
            assert_eq!(send(item(settings, settings_ui::ID_TABS), TCM_GETCURSEL, 0, 0), page);
        }
        d.show_tab(settings, settings_ui::ABOUT_PAGE);
        d.click(settings, settings_ui::ID_ABOUT_PROJECT);
        d.click(settings, settings_ui::ID_ABOUT_LOGS);
        let opened = d.hidden(|s| s.opened.clone());
        assert_eq!(opened, ["https://github.com/Jas0nOW/Tilework".to_string(), d.dir.display().to_string()]);

        d.focus_control(settings, settings_ui::ID_ABOUT_ISSUE);
        d.key(VK_ESCAPE.0);
        d.wait("Esc closing the window", 5, || find("TileworkSettings", None).is_none());
        assert!(near(visible(a), area), "the settings window is never tiled");
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn new_shortcuts_are_recorded_cleared_and_reset() {
    const CTRL: u32 = 0xA2;
    const ALT: u32 = 0xA4;
    const WIN: u32 = 0x5B;
    e2e(QUIET, None, |d| {
        d.start();
        let settings = d.open_settings();
        // The hook only records while its window is in front.
        d.foreground(settings);
        d.show_tab(settings, 2);
        let row = Action::Equalise.index();
        let keys = settings_ui::ID_ROW + row * 3;
        let shown = || text(item(settings, keys));
        let status = || text(item(settings, settings_ui::ID_STATUS + row));
        let bound = |d: &Desk| d.hidden(|s| s.hotkeys.get(&Action::Equalise.id()).map(ToString::to_string));

        d.click(settings, keys);
        assert_eq!(shown(), "Press the new keys...");
        assert!(d.hidden(|s| s.hotkeys.is_empty()), "shortcuts are released while recording");
        d.keys(&[CTRL, ALT, WIN, b'K' as u32]);
        assert_eq!(shown(), "Ctrl+Alt+Win+K");
        assert_eq!(bound(d).as_deref(), Some("Ctrl+Alt+Win+K"));
        assert!(d.config().contains("hotkey_equalise=Ctrl+Alt+Win+K\n"), "{}", d.config());

        d.click(settings, keys);
        d.keys(&[0x1B]);
        assert_eq!(shown(), "Ctrl+Alt+Win+K", "Esc cancels");
        d.click(settings, keys);
        d.keys(&[0x41]);
        assert!(shown() == "Press the new keys..." && status().contains("Hold Ctrl"), "{} / {}", shown(), status());
        d.keys(&[0x2E]);
        assert!(shown() == "Not set" && bound(d).is_none(), "Delete removes");
        assert!(d.config().contains("hotkey_equalise=none\n"), "{}", d.config());

        d.click(settings, keys + 2);
        assert_eq!(shown(), "Ctrl+Alt+Win+E");
        d.click(settings, keys + 1);
        assert_eq!(shown(), "Not set");
        d.click(settings, keys);
        d.keys(&[WIN, b'Y' as u32]);
        assert!(status().contains("same keys"), "{}", status());
        d.click(settings, settings_ui::ID_RESET_KEYS);
        assert_eq!(shown(), "Ctrl+Alt+Win+E");
        assert_eq!(bound(d).as_deref(), Some("Ctrl+Alt+Win+E"));
        assert_eq!(d.hidden(|s| s.hotkeys.len()), crate::hotkeys::COUNT);
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn the_welcome_window_greets_once_and_leads_to_the_settings() {
    e2e("", Some(false), |d| {
        d.start();
        let welcome = find("TileworkWelcome", None).expect("a new user is welcomed");
        assert_eq!(text(welcome), "Welcome to Tilework");
        assert!(d.config().contains("intro_seen=1\n"), "{}", d.config());
        assert_eq!(d.focused(), item(welcome, welcome::ID_GOT_IT));
        d.click(welcome, welcome::ID_AUTOSTART);
        assert_eq!(d.hidden(|s| s.autostart), Some(true));
        // Tab reaches "Open settings", Enter presses it.
        d.focus_control(welcome, welcome::ID_AUTOSTART);
        d.key(VK_TAB.0);
        assert_eq!(d.focused(), item(welcome, welcome::ID_SETTINGS));
        d.key(VK_RETURN.0);
        d.wait("the settings window instead of the welcome", 5, || find("TileworkWelcome", None).is_none() && find("TileworkSettings", None).is_some());
        d.stop();
        d.start();
        assert!(find("TileworkWelcome", None).is_none(), "only once");
        d.stop();
        // A settings file from before the introduction gets the news.
        std::fs::write(d.dir.join("config.ini"), "border_width=3\ncheck_updates=false\n").unwrap();
        d.start();
        let news = find("TileworkWelcome", None).expect("news after an update");
        assert_eq!(text(news), "What's new in Tilework");
        d.key(VK_ESCAPE.0);
        d.wait("Esc closing the window", 5, || find("TileworkWelcome", None).is_none());
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn the_welcome_window_keeps_its_focus_after_switching_away() {
    e2e("", Some(false), |d| {
        d.start();
        let welcome = find("TileworkWelcome", None).expect("welcome");
        let settings = d.open_settings();
        let activate = |d: &Desk, window: isize| d.on_app(move || unsafe { let _ = SetActiveWindow(hwnd_of(window)); });
        activate(d, welcome);
        d.focus_control(welcome, welcome::ID_AUTOSTART);
        activate(d, settings);
        activate(d, welcome);
        assert_eq!(d.focused(), item(welcome, welcome::ID_AUTOSTART), "the focus returns to where it was");
        // Without a remembered control the default button takes it.
        activate(d, settings);
        d.hidden(|s| s.autostart = None);
        activate(d, welcome);
        assert_eq!(d.focused(), item(welcome, welcome::ID_GOT_IT));
        d.key(VK_ESCAPE.0);
        d.wait("Esc closing the window", 5, || find("TileworkWelcome", None).is_none());
    });
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn start_with_windows_follows_a_change_made_in_the_welcome_window() {
    e2e("", Some(false), |d| {
        d.start();
        let welcome = find("TileworkWelcome", None).expect("welcome");
        let settings = d.open_settings();
        let activate = |d: &Desk, window: isize| d.on_app(move || unsafe { let _ = SetActiveWindow(hwnd_of(window)); });
        d.type_text(settings, settings_ui::ID_NUMBER + 1, "9");
        activate(d, welcome);
        // Typed but not confirmed when the window was left: saved on leaving, kept afterwards.
        d.click(welcome, welcome::ID_AUTOSTART);
        activate(d, settings);
        assert_eq!(send(item(settings, settings_ui::ID_AUTOSTART), BM_GETCHECK, 0, 0), 1);
        assert_eq!(text(item(settings, settings_ui::ID_NUMBER + 1)), "9");
    });
}

// ---------- light and dark ----------

/// The colour of the window's background, painted into a bitmap.
fn background(window: isize) -> u32 {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, 1200, 900);
        let old = SelectObject(memory, bitmap.into());
        assert!(windows::Win32::Storage::Xps::PrintWindow(hwnd_of(window), memory, windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(1)).as_bool());
        let colour = GetPixel(memory, 3, 200).0;
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        colour
    }
}

#[test]
#[ignore = "end-to-end on a hidden desktop"]
fn open_windows_switch_between_light_and_dark() {
    e2e("", None, |d| {
        d.start();
        let windows = [find("TileworkWelcome", None).expect("welcome"), d.open_settings()];
        for dark in [true, false, true] {
            d.hidden(move |s| s.dark = dark);
            for window in windows {
                send(window, WM_SETTINGCHANGE, 0, 0);
                d.sync();
                assert_eq!(d.on_app(move || ui::is_dark(hwnd_of(window))), dark);
                let colour = background(window);
                assert_eq!(colour & 0xFF < 0x40, dark, "dark={dark} background={colour:06x}");
            }
        }
    });
}

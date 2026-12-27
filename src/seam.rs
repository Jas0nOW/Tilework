//! Test seam for the end-to-end tests (`app/e2e_tests.rs`). Compiled into test builds only.
//!
//! A hidden desktop has no foreground window, no cursor, no virtual desktop id and no shell. The
//! thread that runs the app there installs a [`Hidden`] state that stands in for those. Everything
//! else (window queries, placement, DWM frame bounds, hooks, timers, controls) is real.
//!
//! Separately, every test build is kept away from the session: it never writes Windows Snap,
//! registers no global shortcut, changes no autostart entry, opens nothing, shows no message box,
//! adds no tray icon, asks GitHub nothing and has no settings folder unless a test names one.

use crate::hotkeys::Binding;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
pub struct Hidden {
    /// `config.ini` of this run, in a temporary folder.
    pub config: PathBuf,
    /// Reported as the id of the current virtual desktop and of every window.
    pub desktop: u128,
    pub foreground: isize,
    pub cursor: Option<(i32, i32)>,
    pub hotkeys: HashMap<i32, Binding>,
    pub autostart: Option<bool>,
    pub dark: bool,
    pub opened: Vec<String>,
    pub log: Vec<String>,
}

thread_local! {
    static HIDDEN: RefCell<Option<Hidden>> = const { RefCell::new(None) };
}

/// Stands in for the session-wide Snap setting.
pub static SNAP: AtomicBool = AtomicBool::new(true);

pub fn install(hidden: Hidden) { HIDDEN.with(|h| *h.borrow_mut() = Some(hidden)); }

/// `None` on threads without a hidden-desktop state.
pub fn with<R>(f: impl FnOnce(&mut Hidden) -> R) -> Option<R> {
    HIDDEN.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.as_mut().map(f)))
}

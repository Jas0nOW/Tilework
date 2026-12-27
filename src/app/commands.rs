//! Exceptions, floating windows, keyboard actions, shortcut registration and remembered layouts of
//! unplugged monitors.

use super::*;
use super::memory::Memory;
use crate::config::is_store_host;
use crate::hotkeys::{Action, Binding, Direction, Status, ACTIONS};

const PROJECT_URL: &str = "https://github.com/Jas0nOW/Tilework";

/// What the buttons of the About page open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum About { Project, Releases, Issues, LogFolder }

/// Only a window added this recently gives way when minimum sizes do not fit.
const NEWCOMER: Duration = Duration::from_secs(30);

/// The window a tray menu entry is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) hwnd: Hwnd,
    pub(super) exe: String,
    pub(super) excluded: bool,
    pub(super) floating: bool,
}

/// `chrome.exe` reads as `chrome` in menus.
pub(super) fn program_name(exe: &str) -> &str {
    match exe.len().checked_sub(4).and_then(|i| exe.get(i..).map(|end| (i, end))) {
        Some((i, end)) if i > 0 && end.eq_ignore_ascii_case(".exe") => &exe[..i],
        _ => exe,
    }
}

/// Menu text: a single `&` would be read as a keyboard mnemonic.
pub(super) fn menu_text(text: &str) -> String {
    clean_text(text, 60).replace('&', "&&")
}

/// The tile next to `from`: it must lie entirely on that side. Tiles sharing a stretch of the edge
/// win over diagonal ones, then the nearest, then the one best centred. Virtual screen coordinates
/// make this work across monitors, also left of or above the primary one.
pub(super) fn neighbour(from: Rect, tiles: impl Iterator<Item = (Hwnd, Rect)>, direction: Direction) -> Option<Hwnd> {
    tiles.filter_map(|(h, r)| {
        let (gap, overlap, offset) = match direction {
            Direction::Left => (from.x - r.right(), from.bottom().min(r.bottom()) - from.y.max(r.y), (r.y * 2 + r.h) - (from.y * 2 + from.h)),
            Direction::Right => (r.x - from.right(), from.bottom().min(r.bottom()) - from.y.max(r.y), (r.y * 2 + r.h) - (from.y * 2 + from.h)),
            Direction::Up => (from.y - r.bottom(), from.right().min(r.right()) - from.x.max(r.x), (r.x * 2 + r.w) - (from.x * 2 + from.w)),
            Direction::Down => (r.y - from.bottom(), from.right().min(r.right()) - from.x.max(r.x), (r.x * 2 + r.w) - (from.x * 2 + from.w)),
        };
        (gap >= -1).then_some(((overlap <= 0, gap, offset.abs(), r.y, r.x), h))
    }).min().map(|(_, h)| h)
}

/// Where a released window goes: back to its size and place from before tiling, else centred.
pub(super) fn release_rect(area: Rect, original: Option<Rect>) -> Rect {
    let centred = |w: i32, h: i32| Rect::new(area.x + (area.w - w) / 2, area.y + (area.h - h) / 2, w, h);
    match original {
        // A window that filled the screen would hide every tile again.
        Some(o) if o.w > 0 && o.h > 0 && !(o.w >= area.w * 9 / 10 && o.h >= area.h * 9 / 10) => {
            let (w, h) = (o.w.min(area.w), o.h.min(area.h));
            if area.contains(o.x + o.w / 2, o.y + o.h / 2) {
                Rect::new(o.x.clamp(area.x, area.right() - w), o.y.clamp(area.y, area.bottom() - h), w, h)
            } else {
                centred(w, h)
            }
        }
        _ => centred(area.w * 2 / 3, area.h * 2 / 3),
    }
}

impl<P: Win> App<P> {
    pub(super) fn is_excluded(&self, h: Hwnd) -> bool {
        if self.cfg.excluded.is_empty() { return false; }
        let exe = self.p.exe_name(h);
        self.excludes(&exe)
    }

    pub(super) fn excludes(&self, exe: &str) -> bool {
        self.cfg.excluded.iter().any(|e| e.to_lowercase() == exe.to_lowercase())
    }

    /// Excluded programs and floated windows are never placed.
    pub(super) fn is_ignored(&self, h: Hwnd) -> bool {
        self.user_floating.contains(&h) || self.is_excluded(h)
    }

    pub(super) fn save_settings(&mut self, keys: &[(&str, &str)]) {
        if let Err(e) = Config::update_keys_in(self.config_path.as_deref(), keys) { log(&format!("settings update failed: {e}")); }
    }

    /// Changes one setting from the settings window: applied at once and saved.
    pub(super) fn change_setting(&mut self, key: &str, value: &str) {
        let mut new = self.cfg.clone();
        new.apply(key, value.trim());
        if new == self.cfg { return; }
        let written = new.value(key).unwrap_or_default();
        self.save_settings(&[(key, &written)]);
        self.apply_config(new);
    }

    /// Takes over edits made to the settings file.
    pub(super) fn reload_settings(&mut self) {
        // A file that is gone or locked keeps the current settings instead of the defaults.
        let Some(path) = self.config_path.clone().filter(|p| crate::config::read_state(p).is_ok()) else { return };
        self.apply_config(Config::load_from(&path));
    }

    /// Everything back to the defaults except the list of programs, which is the user's own.
    pub(super) fn reset_settings(&mut self) {
        self.reload_settings();
        let new = Config { excluded: self.cfg.excluded.clone(), ..Config::default() };
        let text = new.to_text();
        let keys: Vec<(&str, &str)> = text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).collect();
        self.save_settings(&keys);
        self.apply_config(new);
        self.register_hotkeys();
    }

    fn apply_config(&mut self, new: Config) {
        let old = std::mem::replace(&mut self.cfg, new);
        if (old.min_zone_width, old.min_zone_height) != (self.cfg.min_zone_width, self.cfg.min_zone_height) {
            crate::tree::set_min_zone(self.cfg.min_zone_width, self.cfg.min_zone_height);
            self.cancel_drag();
            self.yielded.clear();
            self.reconcile(true);
        }
        if old.border_width != self.cfg.border_width { self.apply_border_width(); }
        if old.excluded != self.cfg.excluded { self.apply_exclusions(&old.excluded); }
        if old.hotkeys != self.cfg.hotkeys { self.register_hotkeys(); }
    }

    /// Starts Tilework with Windows, or no longer. False when Windows refused.
    pub(super) fn set_autostart(&mut self, on: bool) -> bool {
        match self.p.set_autostart(on) {
            Ok(()) => { log(if on { "autostart entry registered" } else { "autostart entry removed" }); true }
            Err(e) => { log(&e); false }
        }
    }

    pub(super) fn check_now(&self) { check_update_async(self.main, UpdateCheck::Manual); }

    pub(super) fn log_folder(&self) -> Option<String> {
        self.config_path.as_ref().and_then(|p| p.parent()).map(|p| p.display().to_string())
    }

    /// Opens a page or folder of the About page. Returns what to tell the user when nothing was
    /// opened. An elevated Tilework opens nothing, so no browser ever runs as administrator.
    pub(super) fn about(&mut self, what: About) -> String {
        let target = match what {
            About::Project => Some(PROJECT_URL.to_string()),
            About::Releases => Some(crate::setup::RELEASES_URL.to_string()),
            About::Issues => Some(format!("{PROJECT_URL}/issues")),
            About::LogFolder => self.log_folder(),
        };
        let Some(target) = target else { return "There is no log folder on this system.".to_string() };
        if self.p.elevated() { return format!("Tilework runs as administrator, so it opens nothing from here. The address is {target}"); }
        if self.p.open(&target) { String::new() } else { format!("Windows could not open it. The address is {target}") }
    }

    /// The programs that have a window open and could be kept out of the tiles, as (file name,
    /// list entry), sorted by the entry.
    pub(super) fn open_programs(&self) -> Vec<(String, String)> {
        let current = self.current_desktop();
        let mut seen = HashSet::new();
        let mut programs: Vec<(String, String)> = self.p.all_top_level().into_iter()
            .filter(|&h| self.p.is_listable(h, current))
            .filter_map(|h| {
                let exe = self.p.exe_name(h);
                if exe.is_empty() || is_store_host(&exe) || exe.eq_ignore_ascii_case("tilework.exe")
                    || self.excludes(&exe) || !seen.insert(exe.to_lowercase()) { return None; }
                let name = self.p.friendly_name(h);
                let label = if name.is_empty() || name.eq_ignore_ascii_case(&exe) || name.eq_ignore_ascii_case(program_name(&exe)) {
                    exe.clone()
                } else {
                    format!("{} ({exe})", clean_text(&name, 32))
                };
                Some((exe, label))
            })
            .collect();
        programs.sort_by_cached_key(|(_, label)| label.to_lowercase());
        programs
    }

    pub(super) fn notify_user(&mut self, title: &str, text: &str) {
        self.notice = Some(text.to_string());
        self.show_balloon(title, text);
    }

    /// The program the tray menu offers to exclude: the one the user was in last, since opening the
    /// menu moves the focus to the taskbar.
    pub(super) fn menu_target(&self) -> Option<Target> {
        let current = self.current_desktop();
        let hwnd = self.last_app.filter(|&h| self.p.all_top_level().contains(&h) && self.p.desktop_id(h) == current)?;
        let exe = self.p.exe_name(hwnd);
        if exe.is_empty() || is_store_host(&exe) { return None; }
        Some(Target { hwnd, excluded: self.excludes(&exe), floating: self.user_floating.contains(&hwnd), exe })
    }

    /// Takes a window out of every layout and gives it a free-standing position.
    fn release(&mut self, h: Hwnd) {
        let mut tiled_here = false;
        for (key, s) in self.surfaces.iter_mut() {
            if s.tree.remove(h) { tiled_here |= !self.disabled.contains(&key.desktop); }
        }
        self.placed.remove(&h);
        self.reserved.remove(&h);
        self.monitor_moves.remove(&h);
        let original = self.original.remove(&h);
        if !tiled_here || self.p.is_minimized(h) || self.p.is_maximized(h) || self.p.is_fullscreen(h) || self.p.is_hung(h) { return; }
        let area = self.p.monitor_of(h).1;
        if area.w <= 0 || area.h <= 0 { return; }
        let mut target = release_rect(area, original);
        // Releasing has to be visible: after a restart the place from before tiling is unknown and
        // the window's first rectangle is its tile.
        let near = crate::tree::scaled(32, self.p.monitor_dpi(self.p.monitor_of(h).0));
        if self.p.visible_rect(h).is_some_and(|now| [now.x - target.x, now.y - target.y, now.right() - target.right(), now.bottom() - target.bottom()]
            .iter().all(|d| d.abs() <= near)) {
            target = release_rect(area, None);
        }
        if !self.p.place(h, target) { log(&format!("could not release {h:x}")); }
    }

    /// Adds or removes a program from the exceptions, saves it and applies it at once.
    pub(super) fn set_excluded(&mut self, exe: &str, excluded: bool) {
        if exe.is_empty() || excluded && is_store_host(exe) { return; }
        // The file may have been edited by hand since it was read.
        self.reload_settings();
        if excluded == self.excludes(exe) { return; }
        let mut list = self.cfg.excluded.clone();
        if excluded { list.push(exe.to_string()); } else { list.retain(|e| e.to_lowercase() != exe.to_lowercase()); }
        self.save_settings(&[("excluded_programs", &list.join("|"))]);
        let new = Config { excluded: list, ..self.cfg.clone() };
        self.apply_config(new);
        log(&format!("{exe} {}", if excluded { "is no longer tiled" } else { "is tiled again" }));
    }

    /// A program typed into the settings window; `.exe` may be left out. False if nothing usable
    /// was typed.
    pub(super) fn add_exception(&mut self, typed: &str) -> bool {
        let name = typed.trim().trim_matches('"');
        let name = name.rsplit(['\\', '/']).next().unwrap_or("").trim_end_matches('.');
        if name.is_empty() || name.chars().any(|c| c.is_control() || "<>:|?*\"".contains(c)) { return false; }
        let name = if name.to_lowercase().ends_with(".exe") { name.to_string() } else { format!("{name}.exe") };
        if is_store_host(&name) { return false; }
        self.set_excluded(&name, true);
        true
    }

    fn apply_exclusions(&mut self, before: &[String]) {
        self.cancel_drag();
        let mut tracked: Vec<Hwnd> = self.surfaces.values().flat_map(|s| s.tree.leaves()).collect();
        tracked.sort_unstable();
        for h in tracked {
            if self.is_excluded(h) { self.release(h); }
        }
        self.surfaces.retain(|_, s| !s.tree.is_empty());
        // Asking to tile a program again also ends the floating of its single windows.
        let allowed: Vec<Hwnd> = self.user_floating.iter().copied().filter(|&h| {
            let exe = self.p.exe_name(h).to_lowercase();
            before.iter().any(|e| e.to_lowercase() == exe) && !self.excludes(&exe)
        }).collect();
        for h in allowed { self.user_floating.remove(&h); }
        self.reconcile(false);
    }

    /// Switches one window between floating and tiled.
    pub(super) fn toggle_float(&mut self, h: Hwnd) {
        let cur = self.current_desktop();
        if h == 0 || cur == 0 || !self.desktop_on(cur) { return; }
        let tracked = self.surface_containing(h).is_some();
        if !tracked && !self.user_floating.contains(&h) && !self.p.is_manageable(h, cur) { return; }
        let exe = self.p.exe_name(h);
        if self.excludes(&exe) {
            self.notify_user("Tilework", &format!("{} is set to never be tiled. Use the tray menu to tile it again.", program_name(&exe)));
            return;
        }
        self.cancel_drag();
        if !self.yielded.remove(&h) && !self.user_floating.remove(&h) {
            self.user_floating.insert(h);
            self.release(h);
            self.surfaces.retain(|_, s| !s.tree.is_empty());
        }
        log(&format!("{h:x} {}", if self.user_floating.contains(&h) { "floats" } else { "is tiled again" }));
        self.reconcile(false);
        // On top of the tiles, and the next press reaches the same window.
        self.p.focus(h);
        self.refresh_focus();
    }

    /// Gives every zone on the shown desktop the same share of its container again.
    pub(super) fn equalise(&mut self) {
        let cur = self.current_desktop();
        if cur == 0 || cur != self.shown || !self.desktop_on(cur) { return; }
        self.cancel_drag();
        let keys: Vec<SurfaceKey> = self.surfaces.keys().copied().filter(|k| k.desktop == cur).collect();
        for key in keys {
            if let Some(s) = self.surfaces.get_mut(&key) { s.tree.equalize(); }
            self.apply(key, true);
        }
        log("tiles made equal");
        self.refresh_focus();
    }

    /// Every tile on the shown desktop, on all monitors.
    fn shown_tiles(&self) -> Vec<(Hwnd, SurfaceKey, Rect)> {
        self.surfaces.iter().filter(|(k, _)| k.desktop == self.shown)
            .flat_map(|(k, s)| {
                let mut tree = s.tree.clone();
                tree.skipped = tree.leaves().into_iter().filter(|h| self.p.is_minimized(*h)).collect();
                tree.layout(s.area).into_iter().map(move |(h, r)| (h, *k, r))
            })
            .collect()
    }

    pub(super) fn focus_direction(&mut self, direction: Direction) {
        let cur = self.current_desktop();
        if cur == 0 || cur != self.shown || !self.desktop_on(cur) || self.drag.is_some() { return; }
        let tiles = self.shown_tiles();
        let fg = self.p.foreground_window();
        // From the focused tile; from a floating window or dialog where it is; else the last tile.
        let from = tiles.iter().find(|t| t.0 == fg).map(|t| (t.0, t.2))
            .or_else(|| (fg != 0 && self.p.is_manageable(fg, cur)).then(|| self.p.visible_rect(fg)).flatten().map(|r| (fg, r)))
            .or_else(|| tiles.iter().find(|t| Some(t.0) == self.last_tracked_focus).map(|t| (t.0, t.2)));
        let Some((origin, rect)) = from else { return };
        let others = tiles.iter().filter(|t| t.0 != origin).map(|t| (t.0, t.2));
        // A floating window overlaps the tiles, so there the centres decide.
        let target = neighbour(rect, others.clone(), direction).or_else(|| {
            if tiles.iter().any(|t| t.0 == origin) { return None; }
            let centre = Rect::new(rect.x + rect.w / 2, rect.y + rect.h / 2, 0, 0);
            neighbour(centre, others.map(|(h, r)| (h, Rect::new(r.x + r.w / 2, r.y + r.h / 2, 0, 0))), direction)
        });
        let Some(target) = target else { return };
        if !self.p.focus(target) { log(&format!("Windows did not give {target:x} the focus")); }
        self.refresh_focus();
    }

    /// Exchanges the focused tile with its neighbour; the focus stays with the moved window.
    pub(super) fn swap_direction(&mut self, direction: Direction) {
        let cur = self.current_desktop();
        if cur == 0 || cur != self.shown || !self.desktop_on(cur) || self.drag.is_some() { return; }
        let h = self.p.foreground_window();
        let tiles = self.shown_tiles();
        let Some(&(_, home, rect)) = tiles.iter().find(|t| t.0 == h) else { return };
        let Some(other) = neighbour(rect, tiles.iter().filter(|t| t.0 != h).map(|t| (t.0, t.2)), direction) else { return };
        let Some(&(_, away, _)) = tiles.iter().find(|t| t.0 == other) else { return };
        if [h, other].iter().any(|&w| self.p.is_maximized(w) || self.p.is_fullscreen(w)) { return; }
        let exchange = |surface: &Surface, old: Hwnd, new: Hwnd| {
            let mut tree = surface.tree.clone();
            let done = if home == away { tree.swap(old, new) } else { tree.replace(old, new) };
            // The same rule as for a drop: never squeeze a window below its minimum.
            (done && tree.violations(surface.area) <= surface.tree.violations(surface.area)).then_some(tree)
        };
        let Some(first) = exchange(&self.surfaces[&home], h, other) else { return };
        if home == away {
            self.surfaces.get_mut(&home).expect("tile was found").tree = first;
            self.apply(home, true);
        } else {
            let Some(second) = exchange(&self.surfaces[&away], other, h) else { return };
            self.surfaces.get_mut(&home).expect("tile was found").tree = first;
            self.surfaces.get_mut(&away).expect("tile was found").tree = second;
            for (window, to) in [(h, away), (other, home)] {
                let observed = self.p.surface_of(window).0;
                if observed.desktop == to.desktop && observed.monitor != to.monitor {
                    self.monitor_moves.insert(window, MonitorMove { from: observed, to, started: Instant::now() });
                }
            }
            self.apply(home, true);
            self.apply(away, true);
        }
        self.refresh_focus();
    }

    pub(super) fn run_action(&mut self, action: Action) {
        match action {
            Action::ToggleTiling => self.toggle(),
            Action::ToggleFloat => self.toggle_float(self.p.foreground_window()),
            Action::Equalise => self.equalise(),
            Action::Focus(d) => self.focus_direction(d),
            Action::Swap(d) => self.swap_direction(d),
        }
    }

    // ---------- shortcuts ----------

    pub(super) fn unregister_hotkeys(&mut self) {
        for (action, status) in ACTIONS.iter().zip(self.hotkey_status) {
            if status == Status::Active { self.p.unregister_hotkey(action.id()); }
        }
        self.hotkey_status = [Status::Off; crate::hotkeys::COUNT];
    }

    /// (Re)registers every shortcut and records which ones do not work.
    pub(super) fn register_hotkeys(&mut self) {
        self.unregister_hotkeys();
        for (i, action) in ACTIONS.iter().enumerate() {
            let Some(binding) = self.cfg.hotkeys[i] else { continue };
            self.hotkey_status[i] = if let Some(first) = self.cfg.hotkeys[..i].iter().position(|b| *b == Some(binding)) {
                Status::SameAs(ACTIONS[first])
            } else if self.p.register_hotkey(action.id(), binding) {
                Status::Active
            } else {
                log(&format!("shortcut {binding} for {} was refused", action.config_key()));
                Status::Refused
            };
        }
    }

    pub(super) fn hotkey_problems(&self) -> bool { self.hotkey_status.iter().any(|s| s.is_problem()) }

    /// Changes shortcuts, saves them and registers the new set without a restart.
    pub(super) fn set_hotkeys(&mut self, changes: &[(Action, Option<Binding>)]) {
        let mut bindings = self.cfg.hotkeys;
        for (action, binding) in changes { bindings[action.index()] = *binding; }
        let values: Vec<(&str, String)> = changes.iter().map(|(a, b)| (a.config_key(), crate::config::binding_text(*b))).collect();
        let keys: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.save_settings(&keys);
        self.cfg.hotkeys = bindings;
        self.register_hotkeys();
    }

    pub(super) fn reset_hotkeys(&mut self) {
        let changes: Vec<_> = ACTIONS.iter().map(|&a| (a, Some(a.default_binding()))).collect();
        self.set_hotkeys(&changes);
    }

    /// The shortcut text shown next to a tray menu entry, when it works.
    pub(super) fn hotkey_text(&self, action: Action) -> Option<String> {
        (self.hotkey_status[action.index()] == Status::Active).then(|| self.cfg.hotkeys[action.index()].map(|b| b.to_string())).flatten()
    }

    // ---------- remembered layouts ----------

    pub(super) fn identity(&mut self, h: Hwnd) -> String {
        if let Some(ident) = self.idents.get(&h) { return ident.clone(); }
        let ident = self.p.identity(h);
        self.idents.insert(h, ident.clone());
        ident
    }

    fn identities(&mut self, windows: Vec<Hwnd>) -> Vec<(Hwnd, String)> {
        windows.into_iter().map(|h| (h, self.identity(h))).collect()
    }

    fn layout_path(&self) -> Option<std::path::PathBuf> {
        self.config_path.as_ref().map(|p| p.with_file_name("layout.txt"))
    }

    /// Reads the arrangement of the last run.
    pub(super) fn load_layout(&mut self) {
        let Some(path) = self.layout_path() else { return };
        match crate::config::read_state(&path) {
            Ok(text) => self.memory = Memory::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log(&format!("could not read the window arrangement: {e}")),
        }
    }

    /// Records every layout and saves them when something changed.
    pub(super) fn remember_layout(&mut self) {
        let surfaces: Vec<SurfaceKey> = self.surfaces.keys().copied().collect();
        let mut changed = false;
        for key in surfaces {
            let idents = self.identities(self.surfaces[&key].tree.leaves());
            let s = &self.surfaces[&key];
            changed |= self.memory.remember(key.desktop, s.area, &s.tree, idents);
        }
        if changed && let Some(path) = self.layout_path()
            && let Err(e) = crate::config::write_state(&path, &self.memory.to_text()) {
            log(&format!("could not save the window arrangement: {e}"));
        }
    }

    /// Gives a monitor that came back its remembered order. Where windows were all along, the
    /// newest arrangement stays, whatever happened to the work area.
    pub(super) fn arrange_as_remembered(&mut self, stayed: &HashSet<SurfaceKey>) {
        let surfaces: Vec<SurfaceKey> = self.surfaces.keys().copied().filter(|k| !stayed.contains(k)).collect();
        for key in surfaces {
            let windows = self.identities(self.surfaces[&key].tree.leaves());
            let area = self.surfaces[&key].area;
            if let Some(tree) = self.memory.arrange(key.desktop, area, &windows) {
                let s = self.surfaces.get_mut(&key).expect("key was just listed");
                s.tree.take_zones(tree);
            }
        }
    }

    /// Learned minimum sizes that cannot fit: the newest window moves, or gives way, never the others.
    pub(super) fn settle_newcomer(&mut self, key: SurfaceKey) {
        let Some(s) = self.surfaces.get_mut(&key) else { return };
        if s.tree.violations(s.area) == 0 { return; }
        let newest = s.tree.leaves().into_iter()
            .filter_map(|h| self.added_at.get(&h).filter(|at| at.elapsed() < NEWCOMER).map(|at| (*at, h)))
            .max();
        let Some((_, newest)) = newest else { return };
        s.tree.reseat(s.area, newest);
        let mut without = s.tree.clone();
        without.remove(newest);
        if s.tree.violations(s.area) > 0 && !without.is_empty() && without.violations(s.area) == 0 {
            log(&format!("no room, stays floating: {newest:x}"));
            self.yielded.insert(newest);
            self.release(newest);
        }
    }
}

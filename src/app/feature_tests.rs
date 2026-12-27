//! Behaviour of exceptions, floating, keyboard actions, shortcuts and remembered layouts on the
//! simulated platform.

use super::scenarios::{app, poll, window, FakeWin, Window};
use super::commands::About;
use super::*;
use crate::hotkeys::{Action, Binding, Direction, Outcome, ACTIONS, COUNT};

const AREA: Rect = Rect::new(0, 0, 1920, 1032);

/// An app with `n` windows (handles 1..=n) on one 1920x1032 work area, not yet tiled.
fn fresh(n: isize) -> (App<FakeWin>, SurfaceKey) {
    let (mut a, key) = app();
    a.p.area.set(AREA);
    a.surfaces.clear();
    let mut windows = a.p.windows.borrow_mut();
    windows.clear();
    for h in 1..=n { windows.insert(h, window(Rect::new(50, 50, 800, 600))); }
    drop(windows);
    (a, key)
}

fn open(a: &mut App<FakeWin>, h: Hwnd) {
    a.p.windows.borrow_mut().insert(h, window(Rect::new(50, 50, 800, 600)));
    a.reconcile(false);
}

fn rects(a: &App<FakeWin>, handles: std::ops::RangeInclusive<isize>) -> Vec<Rect> {
    handles.map(|h| a.p.visible_rect(h).unwrap()).collect()
}

/// Windows from left to right, then top to bottom.
fn order(a: &App<FakeWin>, key: SurfaceKey, handles: std::ops::RangeInclusive<isize>) -> Vec<Hwnd> {
    let s = &a.surfaces[&key];
    let mut tiles: Vec<_> = s.tree.layout(s.area).into_iter().filter(|(h, _)| handles.contains(h)).collect();
    tiles.sort_by_key(|(_, r)| (r.x, r.y));
    tiles.into_iter().map(|(h, _)| h).collect()
}

/// The owner's report: after a seventh window, two old ones that turn out to need more width
/// must not be moved around.
#[test]
fn a_new_window_never_reorders_the_old_ones_when_minimum_sizes_do_not_fit() {
    for stubborn in [[1, 2], [2, 5], [3, 6], [4, 1], [1, 3]] {
        let (mut a, key) = fresh(6);
        a.reconcile(false);
        let before = order(&a, key, 1..=6);
        for h in stubborn { a.p.windows.borrow_mut().get_mut(&h).unwrap().minimum = (800, 0); }
        open(&mut a, 7);
        for _ in 0..12 { poll(&mut a, key); a.reconcile(false); }
        assert_eq!(order(&a, key, 1..=6), before, "stubborn {stubborn:?}");
    }
}

#[test]
fn a_restart_keeps_every_window_where_it_was() {
    let path = temp_config("restart");
    let (mut a, key) = fresh(6);
    a.config_path = Some(path.clone());
    a.reconcile(false);
    let s = a.surfaces.get_mut(&key).unwrap();
    s.tree.swap(1, 6);
    s.tree.swap(2, 3);
    assert!(s.tree.set_edge(AREA, 1, Edge::Right, 900));
    a.apply(key, true);
    a.reconcile(false);
    let before = rects(&a, 1..=6);

    let (mut b, _) = fresh(6);
    b.config_path = Some(path.clone());
    for (h, r) in (1..=6).zip(&before) { b.p.windows.borrow_mut().get_mut(&h).unwrap().rect = *r; }
    b.load_layout();
    b.reconcile(false);
    assert_eq!(rects(&b, 1..=6), before);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

fn temp_config(name: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("tilework-test-{name}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("config.ini")
}

fn exe(a: &App<FakeWin>, h: Hwnd, name: &'static str) {
    a.p.windows.borrow_mut().get_mut(&h).unwrap().exe = name;
}

fn rect(a: &App<FakeWin>, h: Hwnd) -> Rect { a.p.visible_rect(h).unwrap() }

fn tiled(a: &App<FakeWin>, h: Hwnd) -> bool { a.surfaces.values().any(|s| s.tree.contains(h)) }

/// Full-screen tiles never overlap.
fn assert_no_overlap(rects: &[Rect]) {
    for (i, a) in rects.iter().enumerate() {
        for b in &rects[i + 1..] {
            assert!(a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y, "{a:?} {b:?}");
        }
    }
}

const ORIGINAL: Rect = Rect::new(50, 50, 800, 600);

// ---------- remembered places ----------

#[test]
fn a_newcomer_that_fits_nowhere_floats_and_is_tiled_when_there_is_room() {
    let (mut a, key) = fresh(2);
    a.reconcile(false);
    for h in [1, 2] { a.p.windows.borrow_mut().get_mut(&h).unwrap().minimum = (950, 900); }
    let halves = rects(&a, 1..=2);
    open(&mut a, 3);
    for _ in 0..20 { poll(&mut a, key); a.reconcile(false); }
    assert_eq!(rects(&a, 1..=2), halves);
    assert!(a.yielded.contains(&3) && !tiled(&a, 3));
    assert_eq!(rect(&a, 3), ORIGINAL);
    let requests = a.p.requests.borrow().len();
    for _ in 0..5 { a.reconcile(false); }
    assert_eq!(a.p.requests.borrow().len(), requests, "no retry loop");
    a.p.windows.borrow_mut().remove(&2);
    a.reconcile(false);
    assert!(tiled(&a, 3) && a.yielded.is_empty());
}

#[test]
fn a_window_that_was_hidden_comes_back_to_its_place() {
    for hidden in [vec![1], vec![4], vec![2, 5], vec![6, 1, 3]] {
        let (mut a, _) = fresh(6);
        a.reconcile(false);
        let before = rects(&a, 1..=6);
        for &h in &hidden { a.p.windows.borrow_mut().get_mut(&h).unwrap().hidden = true; a.reconcile(false); }
        for &h in &hidden { a.p.windows.borrow_mut().get_mut(&h).unwrap().hidden = false; a.reconcile(false); }
        assert_eq!(rects(&a, 1..=6), before, "{hidden:?}");
    }
}

#[test]
fn a_restart_with_closed_and_new_windows_keeps_the_others_in_order_and_ignores_reused_handles() {
    let path = temp_config("restart-changed");
    let (mut a, key) = fresh(5);
    a.config_path = Some(path.clone());
    a.reconcile(false);
    a.surfaces.get_mut(&key).unwrap().tree.swap(1, 5);
    a.apply(key, true);
    a.reconcile(false);
    let before = order(&a, key, 1..=5);

    let (mut b, _) = fresh(5);
    b.config_path = Some(path.clone());
    b.p.windows.borrow_mut().remove(&3);
    b.p.windows.borrow_mut().insert(9, window(ORIGINAL));
    b.load_layout();
    b.reconcile(false);
    assert_eq!(order(&b, key, 1..=5), before.iter().copied().filter(|&h| h != 3).collect::<Vec<_>>());
    assert!(tiled(&b, 9));

    // The same handles now belong to other programs: nothing is taken over.
    let (mut c, _) = fresh(5);
    c.config_path = Some(path.clone());
    for h in 1..=5 { exe(&c, h, "other.exe"); }
    c.load_layout();
    c.reconcile(false);
    let (mut plain, _) = fresh(5);
    plain.reconcile(false);
    assert_eq!(rects(&c, 1..=5), rects(&plain, 1..=5));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_damaged_arrangement_file_is_ignored() {
    let path = temp_config("damaged");
    std::fs::write(path.with_file_name("layout.txt"), "surface nonsense\n\u{0}\u{1}H((((").unwrap();
    let (mut a, _) = fresh(3);
    a.config_path = Some(path.clone());
    a.load_layout();
    a.reconcile(false);
    assert!((1..=3).all(|h| tiled(&a, h)));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

// ---------- exceptions ----------

#[test]
fn excluding_releases_at_once_and_allowing_again_takes_the_window_back() {
    let path = temp_config("exclude");
    std::fs::write(&path, "# mine\ncustom=1\n").unwrap();
    let (mut a, _) = fresh(3);
    a.config_path = Some(path.clone());
    exe(&a, 2, "Chat.exe");
    a.reconcile(false);
    let before = rects(&a, 1..=3);
    a.set_excluded("chat.EXE", true);
    assert!(!tiled(&a, 2));
    assert_eq!(rect(&a, 2), ORIGINAL, "back where it was before tiling");
    assert_eq!(rect(&a, 1).w + rect(&a, 3).w, AREA.w);
    for _ in 0..3 { a.reconcile(false); }
    assert!(!tiled(&a, 2));
    assert_eq!(Config::load_from(&path).excluded, ["chat.EXE"]);
    assert!(std::fs::read_to_string(&path).unwrap().contains("# mine\ncustom=1"));
    a.set_excluded("Chat.exe", false);
    assert!(a.cfg.excluded.is_empty() && Config::load_from(&path).excluded.is_empty());
    assert_eq!(rects(&a, 1..=3), before, "the old place again");
    a.set_excluded("chat.exe", true);
    // A second window of the program is never adopted either.
    open(&mut a, 4);
    exe(&a, 4, "CHAT.exe");
    a.set_excluded("chat.exe", true);
    assert_eq!(a.cfg.excluded.len(), 1);
    a.p.windows.borrow_mut().remove(&4);
    a.reconcile(false);

    a.set_excluded("Chat.exe", false);
    assert!(a.cfg.excluded.is_empty() && tiled(&a, 2));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn an_exception_from_the_file_holds_after_a_restart() {
    let path = temp_config("exclude-restart");
    std::fs::write(&path, "excluded_programs=chat.exe\n").unwrap();
    let (mut a, _) = fresh(3);
    a.cfg = Config::load_from(&path);
    exe(&a, 2, "Chat.exe");
    a.reconcile(false);
    assert!(tiled(&a, 1) && !tiled(&a, 2) && tiled(&a, 3));
    assert_eq!(rect(&a, 2), ORIGINAL);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn releasing_leaves_maximized_windows_and_paused_desktops_alone() {
    let (mut a, _) = fresh(2);
    exe(&a, 2, "chat.exe");
    a.reconcile(false);
    a.p.windows.borrow_mut().get_mut(&2).unwrap().maximized = true;
    a.p.requests.borrow_mut().clear();
    a.set_excluded("chat.exe", true);
    assert!(!tiled(&a, 2));
    assert!(a.p.requests.borrow().iter().all(|r| r.0 != 2));

    a.set_excluded("chat.exe", false);
    a.p.windows.borrow_mut().get_mut(&2).unwrap().maximized = false;
    a.reconcile(false);
    a.disabled.insert(1);
    a.p.requests.borrow_mut().clear();
    a.set_excluded("chat.exe", true);
    assert!(!tiled(&a, 2) && tiled(&a, 1));
    assert!(a.p.requests.borrow().is_empty(), "tiling is off: nothing moves");
}

#[test]
fn a_released_window_stays_reachable() {
    let centred = Rect::new(320, 172, 1280, 688);
    assert_eq!(commands::release_rect(AREA, None), centred);
    assert_eq!(commands::release_rect(AREA, Some(AREA)), centred, "a screen-filling window would hide the tiles");
    assert_eq!(commands::release_rect(AREA, Some(ORIGINAL)), ORIGINAL);
    assert_eq!(commands::release_rect(AREA, Some(Rect::new(1500, 700, 800, 600))), Rect::new(1120, 432, 800, 600));
    assert_eq!(commands::release_rect(AREA, Some(Rect::new(5000, 0, 800, 600))), Rect::new(560, 216, 800, 600), "monitor gone");
    let left = Rect::new(-1920, -200, 1920, 1040);
    assert_eq!(commands::release_rect(left, Some(Rect::new(-1900, -180, 800, 600))), Rect::new(-1900, -180, 800, 600));
}

// ---------- tray menu ----------

fn entries(a: &mut App<FakeWin>) -> Vec<(usize, String, bool)> {
    a.menu_target = a.menu_target();
    action_entries(&a.menu_snapshot())
}

#[test]
fn the_tray_offers_the_program_used_last_and_both_directions_work() {
    let (mut a, _) = fresh(2);
    exe(&a, 2, "R&D.exe");
    a.p.windows.borrow_mut().insert(9, Window { styled: false, ..window(ORIGINAL) });
    a.reconcile(false);
    a.p.foreground.set(2);
    a.refresh_focus();
    // Opening the menu gives the focus to the taskbar.
    a.p.foreground.set(9);
    a.refresh_focus();
    let shown = entries(&mut a);
    assert_eq!(shown[0], (MENU_EXCLUDE, "Don't tile R&&D".to_string(), false));
    assert_eq!(shown[1], (MENU_FLOAT, "Let this R&&D window float".to_string(), false));
    assert_eq!(shown[2], (MENU_EQUALISE, "Make all tiles equal".to_string(), false));

    a.menu_command(MENU_EXCLUDE);
    assert!(!tiled(&a, 2));
    assert_eq!(a.p.foreground.get(), 2);
    assert_eq!(entries(&mut a)[0].1, "Tile R&&D again");
    a.menu_command(MENU_EXCLUDE);
    assert!(tiled(&a, 2) && a.cfg.excluded.is_empty());

    entries(&mut a);
    a.menu_command(MENU_FLOAT);
    assert!(!tiled(&a, 2));
    assert!(entries(&mut a)[1].2, "float entry is checked");
    a.menu_command(MENU_FLOAT);
    assert!(tiled(&a, 2));

    a.set_excluded("R&D.exe", true);
    a.p.windows.borrow_mut().remove(&2);
    a.reconcile(false);
    assert_eq!(entries(&mut a).len(), 1, "the window is gone: only equalise");
    a.set_excluded("R&D.exe", false);
    assert!(a.cfg.excluded.is_empty());
}

// ---------- floating ----------

#[test]
fn one_window_can_float_and_return_to_its_place() {
    let (mut a, _) = fresh(4);
    a.reconcile(false);
    let before = rects(&a, 1..=4);
    a.p.foreground.set(3);
    a.run_action(Action::ToggleFloat);
    assert!(!tiled(&a, 3));
    assert_eq!(rect(&a, 3), ORIGINAL);
    assert_eq!(a.p.foreground.get(), 3, "the same key press reaches it again");
    for _ in 0..3 { a.reconcile(false); }
    assert!(!tiled(&a, 3));
    a.run_action(Action::ToggleFloat);
    assert_eq!(rects(&a, 1..=4), before);
    a.run_action(Action::ToggleFloat);
    a.p.windows.borrow_mut().remove(&3);
    a.reconcile(false);
    assert!(a.user_floating.is_empty());
}

#[test]
fn floating_respects_exceptions_and_paused_tiling() {
    let (mut a, _) = fresh(2);
    exe(&a, 2, "chat.exe");
    a.reconcile(false);
    a.disabled.insert(1);
    a.toggle_float(1);
    assert!(a.user_floating.is_empty() && tiled(&a, 1));
    a.disabled.clear();
    a.toggle_float(2);
    a.set_excluded("chat.exe", true);
    a.toggle_float(2);
    assert!(a.notice.as_deref().is_some_and(|n| n.contains("chat")));
    assert!(!tiled(&a, 2));
    // Tiling the program again also ends the floating of its windows.
    a.set_excluded("chat.exe", false);
    assert!(a.user_floating.is_empty() && tiled(&a, 2));
}

// ---------- equalise, focus, swap ----------

#[test]
fn equalise_restores_equal_tiles_only_while_tiling_is_on() {
    let (mut a, key) = fresh(4);
    a.reconcile(false);
    let equal = rects(&a, 1..=4);
    assert!(a.surfaces.get_mut(&key).unwrap().tree.set_edge(AREA, 1, Edge::Right, 1300));
    a.apply(key, true);
    let resized = rects(&a, 1..=4);
    assert_ne!(resized, equal);
    a.disabled.insert(1);
    a.run_action(Action::Equalise);
    assert_eq!(rects(&a, 1..=4), resized);
    a.disabled.clear();
    a.run_action(Action::Equalise);
    assert_eq!(rects(&a, 1..=4), equal);
}

/// The window whose tile holds the given point.
fn at(a: &App<FakeWin>, x: i32, y: i32) -> Hwnd {
    a.p.windows.borrow().iter().find(|(_, w)| w.rect.contains(x, y)).map(|(h, _)| *h).unwrap()
}

#[test]
fn focus_and_swap_move_through_the_grid_and_stop_at_its_edges() {
    use Direction::*;
    let (mut a, _) = fresh(4);
    a.reconcile(false);
    let (tl, tr, bl, br) = (at(&a, 10, 10), at(&a, 1000, 10), at(&a, 10, 600), at(&a, 1000, 600));
    a.p.foreground.set(tl);
    for (d, expected) in [(Right, tr), (Down, br), (Left, bl), (Up, tl), (Up, tl), (Left, tl)] {
        a.run_action(Action::Focus(d));
        assert_eq!(a.p.foreground.get(), expected, "{d:?}");
    }
    let slots = [rect(&a, tl), rect(&a, tr), rect(&a, br)];
    a.run_action(Action::Swap(Right));
    assert_eq!((rect(&a, tl), rect(&a, tr)), (slots[1], slots[0]));
    a.run_action(Action::Swap(Down));
    assert_eq!((rect(&a, tl), rect(&a, br)), (slots[2], slots[1]));
    assert_eq!(a.p.foreground.get(), tl, "the focus stays with the moved window");
    let now = rects(&a, 1..=4);
    a.run_action(Action::Swap(Right));
    a.p.windows.borrow_mut().get_mut(&tl).unwrap().maximized = true;
    a.run_action(Action::Swap(Left));
    a.p.windows.borrow_mut().get_mut(&tl).unwrap().maximized = false;
    a.disabled.insert(1);
    a.run_action(Action::Swap(Left));
    a.run_action(Action::Focus(Left));
    assert_eq!(rects(&a, 1..=4), now);
    assert_eq!(a.p.foreground.get(), tl);
}

#[test]
fn a_swap_is_remembered_and_the_mouse_does_not_take_the_focus_back() {
    let (mut a, _) = fresh(2);
    a.reconcile(false);
    let (left, right) = (at(&a, 10, 10), at(&a, 1000, 10));
    a.p.foreground.set(left);
    a.p.cursor.set((10, 10));
    a.observe_foreground(left);
    a.run_action(Action::Focus(Direction::Right));
    let now = Instant::now();
    assert!(!a.hover_ready(left, right, now));
    assert!(!a.hover_ready(left, right, now + Duration::from_secs(5)), "the mouse did not move");
    a.p.cursor.set((200, 200));
    assert!(!a.hover_ready(left, right, now + Duration::from_secs(6)));
    assert!(a.hover_ready(left, right, now + Duration::from_secs(8)), "moving the mouse works as before");
    a.p.foreground.set(right);
    a.run_action(Action::Swap(Direction::Left));
    let swapped = rects(&a, 1..=2);
    for _ in 0..3 { a.reconcile(false); }
    assert_eq!(rects(&a, 1..=2), swapped);
}

#[test]
fn focus_starts_from_a_floating_window_or_the_last_tile() {
    let (mut a, _) = fresh(2);
    a.reconcile(false);
    a.p.windows.borrow_mut().insert(7, window(Rect::new(1100, 100, 400, 300)));
    a.user_floating.insert(7);
    a.reconcile(false);
    let (left, right) = (at(&a, 10, 10), at(&a, 1900, 1000));
    a.p.foreground.set(7);
    a.run_action(Action::Focus(Direction::Left));
    assert_eq!(a.p.foreground.get(), left);
    a.p.foreground.set(0);
    a.run_action(Action::Focus(Direction::Right));
    assert_eq!(a.p.foreground.get(), right);
}

#[test]
fn neighbours_prefer_the_shared_edge_then_the_nearest() {
    let from = Rect::new(0, 0, 100, 100);
    let tiles = [(2, Rect::new(100, 200, 100, 100)), (3, Rect::new(300, 0, 100, 100)), (4, Rect::new(500, 0, 100, 100))];
    assert_eq!(commands::neighbour(from, tiles.into_iter(), Direction::Right), Some(3));
    assert_eq!(commands::neighbour(from, tiles.into_iter(), Direction::Left), None);
    assert_eq!(commands::neighbour(from, tiles.into_iter(), Direction::Down), Some(2));
}

// ---------- monitors ----------

const PRIMARY: Rect = Rect::new(0, 0, 1920, 1040);
/// Left of and above the primary monitor, 150 % scaling.
const SECOND: Rect = Rect::new(-2560, -360, 2560, 1400);

fn two_monitors() -> App<FakeWin> {
    let (mut a, _) = fresh(5);
    *a.p.screens.borrow_mut() = vec![(1, PRIMARY, 96), (2, SECOND, 144)];
    for h in 3..=5 { a.p.windows.borrow_mut().get_mut(&h).unwrap().rect = Rect::new(-2000, 0, 800, 600); }
    a.reconcile(false);
    a
}

fn on(a: &App<FakeWin>, area: Rect, h: Hwnd) -> bool {
    let r = rect(a, h);
    r.x >= area.x && r.right() <= area.right() && r.y >= area.y && r.bottom() <= area.bottom()
}

#[test]
fn focus_and_swap_cross_monitors_with_negative_coordinates() {
    let mut a = two_monitors();
    let edge = at(&a, 10, 10);
    a.p.foreground.set(edge);
    a.run_action(Action::Focus(Direction::Left));
    let other = a.p.foreground.get();
    assert!(on(&a, SECOND, other));
    a.run_action(Action::Focus(Direction::Right));
    assert!(on(&a, PRIMARY, a.p.foreground.get()));

    a.p.foreground.set(edge);
    a.run_action(Action::Swap(Direction::Left));
    for _ in 0..3 { a.reconcile(false); }
    assert!(on(&a, SECOND, edge));
    assert_eq!(a.p.foreground.get(), edge);
    assert_eq!((1..=5).filter(|&h| on(&a, PRIMARY, h)).count(), 2);
    assert_no_overlap(&rects(&a, 1..=5));
}

/// Windows moves every window of a removed monitor to the remaining one.
fn unplug(a: &App<FakeWin>) {
    *a.p.screens.borrow_mut() = vec![(1, PRIMARY, 96)];
    for w in a.p.windows.borrow_mut().values_mut() {
        if w.rect.x < 0 { w.rect = Rect::new(100, 100, 800, 600); }
    }
}

fn replug(a: &App<FakeWin>, handles: &[Hwnd]) {
    // The monitor comes back under a new handle.
    *a.p.screens.borrow_mut() = vec![(1, PRIMARY, 96), (7, SECOND, 144)];
    for h in handles {
        if let Some(w) = a.p.windows.borrow_mut().get_mut(h) { w.rect = Rect::new(-2000, 0, 800, 600); }
    }
}

#[test]
fn unplugging_and_replugging_a_monitor_restores_its_arrangement() {
    for display_change_first in [true, false] {
        let mut a = two_monitors();
        let key = a.surface_containing(3).unwrap();
        let s = a.surfaces.get_mut(&key).unwrap();
        s.tree.swap(3, 5);
        let first = s.tree.layout(SECOND).into_iter().find(|(_, r)| r.x == SECOND.x).unwrap().0;
        assert!(s.tree.set_edge(SECOND, first, Edge::Right, -900));
        a.apply(key, true);
        a.reconcile(false);
        let before = rects(&a, 1..=5);

        unplug(&a);
        if !display_change_first { a.reconcile(false); }
        a.refresh_surfaces();
        assert!((1..=5).all(|h| on(&a, PRIMARY, h)));
        assert_no_overlap(&rects(&a, 1..=5));
        for _ in 0..3 { a.reconcile(false); }

        replug(&a, &[3, 4, 5]);
        if !display_change_first { a.reconcile(false); }
        a.refresh_surfaces();
        a.reconcile(false);
        assert_eq!(rects(&a, 1..=5), before, "{display_change_first}");
    }
}

#[test]
fn windows_returning_one_by_one_or_closed_meanwhile_still_find_their_places() {
    let mut a = two_monitors();
    let before = rects(&a, 1..=5);
    unplug(&a);
    a.refresh_surfaces();
    for h in [5, 3, 4] {
        replug(&a, &[h]);
        a.refresh_surfaces();
    }
    assert_eq!(rects(&a, 1..=5), before);

    unplug(&a);
    a.refresh_surfaces();
    a.p.windows.borrow_mut().remove(&4);
    a.reconcile(false);
    replug(&a, &[3, 5]);
    a.refresh_surfaces();
    assert!(on(&a, SECOND, 3) && on(&a, SECOND, 5) && on(&a, PRIMARY, 1) && on(&a, PRIMARY, 2));
    assert_no_overlap(&[rect(&a, 1), rect(&a, 2), rect(&a, 3), rect(&a, 5)]);
}

#[test]
fn a_taskbar_on_any_side_bounds_the_tiles_and_moving_it_re_tiles() {
    for area in [Rect::new(0, 48, 1920, 1032), Rect::new(72, 0, 1848, 1080), Rect::new(0, 0, 1848, 1080), Rect::new(-1920, 40, 1920, 1040)] {
        let (mut a, _) = fresh(4);
        a.reconcile(false);
        a.p.area.set(area);
        for w in a.p.windows.borrow_mut().values_mut() { if area.x < 0 { w.rect.x -= 1920; } }
        a.refresh_surfaces();
        let tiles = rects(&a, 1..=4);
        assert!((1..=4).all(|h| on(&a, area, h)), "{area:?} {tiles:?}");
        assert_eq!(tiles.iter().map(|r| i64::from(r.w) * i64::from(r.h)).sum::<i64>(), i64::from(area.w) * i64::from(area.h));
        assert_no_overlap(&tiles);
    }
}

#[test]
fn sizes_given_in_pixels_grow_with_the_monitor_scaling() {
    for (dpi, fits) in [(96, true), (192, false)] {
        let (mut a, _) = fresh(2);
        *a.p.screens.borrow_mut() = vec![(1, Rect::new(0, 0, 1000, 600), dpi)];
        a.reconcile(false);
        let tree = &a.surfaces.values().next().unwrap().tree;
        assert_eq!(tree.violations(Rect::new(0, 0, 1000, 600)) == 0, fits, "{dpi}");
        assert_eq!(a.border_px_for(1), 2 * dpi as i32 / 96);
    }
    let area = Rect::new(0, 0, 1920, 1080);
    assert_eq!(App::<Platform>::edge_at(area, 50, 500, scaled(EDGE_PX, 96)), None);
    assert_eq!(App::<Platform>::edge_at(area, 50, 500, scaled(EDGE_PX, 192)), Some(DropZone::Left));
}

// ---------- shortcuts ----------

fn press(a: &mut App<FakeWin>, action: Action) {
    dispatch(a, PendingEvent { msg: WM_HOTKEY, wp: action.id() as usize, lp: 0 });
}

#[test]
fn every_shortcut_is_registered_and_reaches_its_action() {
    let (mut a, _) = fresh(4);
    a.reconcile(false);
    a.register_hotkeys();
    assert_eq!(a.p.registered.borrow().len(), COUNT);
    assert!(a.hotkey_status.iter().all(|s| *s == Status::Active));
    for action in ACTIONS { assert_eq!(a.p.registered.borrow()[&action.id()], action.default_binding()); }
    let tl = at(&a, 10, 10);
    a.p.foreground.set(tl);
    press(&mut a, Action::Focus(Direction::Right));
    assert_ne!(a.p.foreground.get(), tl);
    let moved = a.p.foreground.get();
    let before = rect(&a, moved);
    press(&mut a, Action::Swap(Direction::Left));
    assert_ne!(rect(&a, moved), before);
    press(&mut a, Action::ToggleFloat);
    assert!(!tiled(&a, moved));
    press(&mut a, Action::ToggleFloat);
    press(&mut a, Action::Equalise);
    press(&mut a, Action::ToggleTiling);
    assert!(a.disabled.contains(&1));
    press(&mut a, Action::ToggleTiling);
    assert!(a.disabled.is_empty());
}

#[test]
fn rebinding_clearing_and_reset_apply_at_once_and_survive_a_restart() {
    let path = temp_config("keys");
    let (mut a, _) = fresh(1);
    a.config_path = Some(path.clone());
    a.register_hotkeys();
    let custom = Binding::parse("Ctrl+Win+F9").unwrap();
    a.begin_capture();
    assert!(a.p.registered.borrow().is_empty(), "keys must reach the capture");
    a.finish_capture(Action::Equalise, Some(Outcome::Bind(custom)));
    assert_eq!(a.p.registered.borrow()[&Action::Equalise.id()], custom);
    assert_eq!(a.hotkey_text(Action::Equalise).as_deref(), Some("Ctrl+Win+F9"));
    a.begin_capture();
    a.finish_capture(Action::ToggleTiling, Some(Outcome::Clear));
    assert_eq!(a.p.registered.borrow().len(), COUNT - 1);
    assert_eq!(a.hotkey_text(Action::ToggleTiling), None);
    a.begin_capture();
    a.finish_capture(Action::Equalise, None);
    assert_eq!(a.p.registered.borrow()[&Action::Equalise.id()], custom, "cancel keeps it");

    let (mut restarted, _) = fresh(1);
    restarted.cfg = Config::load_from(&path);
    restarted.register_hotkeys();
    assert_eq!(*restarted.p.registered.borrow(), *a.p.registered.borrow());

    a.set_hotkeys(&[(Action::ToggleTiling, Some(Action::ToggleTiling.default_binding()))]);
    assert_eq!(a.p.registered.borrow().len(), COUNT);
    a.reset_hotkeys();
    assert_eq!(Config::load_from(&path).hotkeys, crate::hotkeys::default_bindings());
    assert_eq!(a.p.registered.borrow()[&Action::Equalise.id()], Action::Equalise.default_binding());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn duplicate_and_refused_shortcuts_are_reported_not_dropped() {
    let (mut a, _) = fresh(1);
    a.p.refused.borrow_mut().push(Action::Equalise.default_binding());
    a.register_hotkeys();
    assert_eq!(a.hotkey_status[Action::Equalise.index()], Status::Refused);
    assert!(a.hotkey_problems());
    assert_eq!(a.hotkey_text(Action::Equalise), None);
    let taken = Action::ToggleTiling.default_binding();
    a.set_hotkeys(&[(Action::ToggleFloat, Some(taken))]);
    assert_eq!(a.hotkey_status[Action::ToggleTiling.index()], Status::Active);
    assert_eq!(a.hotkey_status[Action::ToggleFloat.index()], Status::SameAs(Action::ToggleTiling));
    assert_eq!(a.cfg.hotkeys[Action::ToggleFloat.index()], Some(taken), "kept as chosen");
}

// ---------- settings window ----------

#[test]
fn every_setting_changed_in_the_window_applies_at_once_and_keeps_the_users_lines() {
    let path = temp_config("settings");
    std::fs::write(&path, "# my note\nunknown=7\nfocus_delay_ms=300\n").unwrap();
    let (mut a, _) = fresh(2);
    a.config_path = Some(path.clone());
    a.reload_settings();
    a.register_hotkeys();
    a.reconcile(false);
    for (key, value) in [
        ("focus_follows_mouse", "false"), ("focus_delay_ms", "800"), ("border_width", "6"), ("min_zone_width", "400"),
        ("min_zone_height", "200"), ("check_updates", "false"), ("verbose_log", "true"),
    ] {
        a.change_setting(key, value);
        assert_eq!(a.cfg.value(key).unwrap(), value);
        assert_eq!(Config::load_from(&path).value(key).unwrap(), value);
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("# my note\nunknown=7"), "{text}");
    let view = a.settings_view();
    assert_eq!(view.numbers, ["800", "6", "400", "200"].map(String::from));
    assert!(!view.follow_mouse && !view.check_updates && view.verbose_log);

    // Out of range is limited, unreadable input changes nothing.
    a.change_setting("border_width", "99");
    a.change_setting("focus_delay_ms", "");
    a.change_setting("min_zone_width", "abc");
    assert_eq!((a.cfg.border_width, a.cfg.focus_delay_ms, a.cfg.min_zone_width), (10, 800, 400));
    assert_eq!(Config::load_from(&path).border_width, 10);

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_larger_minimum_size_re_tiles_at_once() {
    let (mut a, _) = fresh(2);
    a.p.area.set(Rect::new(0, 0, 900, 1032));
    a.reconcile(false);
    assert_eq!(rect(&a, 1).w, 450);
    a.change_setting("min_zone_width", "600");
    assert_eq!(a.cfg.min_zone_width, 600);
    a.change_setting("min_zone_width", "260");
    assert_eq!(rect(&a, 1).w, 450);
}

#[test]
fn edits_made_in_the_file_are_applied_when_the_window_opens() {
    let path = temp_config("hand-edit");
    std::fs::write(&path, "").unwrap();
    let (mut a, _) = fresh(2);
    exe(&a, 2, "chat.exe");
    a.config_path = Some(path.clone());
    a.reconcile(false);
    a.register_hotkeys();
    std::fs::write(&path, "excluded_programs=chat.exe\nhotkey_equalise=Ctrl+Win+F9\nborder_width=5\n").unwrap();
    a.reload_settings();
    assert!(!tiled(&a, 2));
    assert_eq!(a.cfg.border_width, 5);
    assert_eq!(a.p.registered.borrow()[&Action::Equalise.id()], Binding::parse("Ctrl+Win+F9").unwrap());
    std::fs::remove_file(&path).unwrap();
    a.reload_settings();
    assert_eq!(a.cfg.border_width, 5, "a missing file must not reset anything");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn programs_can_be_added_and_reset_keeps_them_while_restoring_the_defaults() {
    let path = temp_config("reset");
    std::fs::write(&path, "# keep me\n").unwrap();
    let (mut a, _) = fresh(2);
    a.config_path = Some(path.clone());
    for bad in ["", "   ", "a|b", "what?.exe"] { assert!(!a.add_exception(bad), "{bad:?}"); }
    assert!(a.add_exception("  calc "));
    assert!(a.add_exception("\"C:\\Tools\\Chat.exe\""));
    assert_eq!(a.settings_view().excluded, ["calc.exe", "Chat.exe"]);
    a.change_setting("border_width", "7");
    a.change_setting("focus_delay_ms", "900");
    a.set_hotkeys(&[(Action::Equalise, None)]);
    a.reset_settings();
    let saved = Config::load_from(&path);
    let expected = Config { excluded: vec!["calc.exe".into(), "Chat.exe".into()], ..Config::default() };
    assert_eq!(saved, expected);
    assert_eq!(a.cfg, expected);
    assert_eq!(a.p.registered.borrow().len(), COUNT);
    assert!(std::fs::read_to_string(&path).unwrap().contains("# keep me"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn start_with_windows_is_offered_only_to_the_installed_copy() {
    let (mut a, _) = fresh(1);
    assert_eq!(a.settings_view().autostart, None);
    a.p.autostart.set(Some(false));
    assert!(a.set_autostart(true));
    assert_eq!(a.settings_view().autostart, Some(true));
    assert!(a.set_autostart(false));
    assert_eq!(a.settings_view().autostart, Some(false));
}

#[test]
fn the_settings_window_layout_never_overlaps_and_fits_small_screens() {
    for dpi in [96, 120, 144, 192, 288] {
        let ((w, h), items) = settings_ui::layout(dpi);
        let mut ids: Vec<_> = items.iter().map(|i| i.0).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), items.len());
        assert!(items.iter().all(|i| i.1.x >= 0 && i.1.y >= 0 && i.1.right() <= w && i.1.bottom() <= h), "{dpi}");
        for page in 0..settings_ui::PAGES.len() {
            let shown: Vec<_> = items.iter().filter(|i| i.2.is_none_or(|p| p == page)).map(|i| i.1).collect();
            assert_no_overlap(&shown);
        }
    }
    assert_eq!(settings_ui::fitting_dpi(96, AREA), 96);
    assert_eq!(settings_ui::fitting_dpi(144, Rect::new(0, 0, 2560, 1400)), 144);
    let small = settings_ui::fitting_dpi(192, AREA);
    let ((w, h), _) = settings_ui::layout(small);
    assert!(small < 192 && w <= AREA.w && h <= AREA.h, "{small} {w}x{h}");
}

/// Runs `f` on a thread whose windows live on a desktop of their own, which is never shown.
fn on_hidden_desktop(f: impl FnOnce() + Send + 'static) {
    use windows::Win32::System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop, DESKTOP_CONTROL_FLAGS};
    use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    std::thread::spawn(move || {
        unsafe {
            let desktop = CreateDesktopW(w!("TileworkTest"), None, None, DESKTOP_CONTROL_FLAGS(0), 0x1000_0000, None).expect("hidden desktop");
            // Without the switch no window may be created: it would appear on the visible desktop.
            SetThreadDesktop(desktop).expect("switch to the hidden desktop");
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        f();
    }).join().unwrap();
}

#[test]
fn open_windows_follow_a_change_between_light_and_dark() {
    on_hidden_desktop(|| {
        let wrong = !ui::system_dark();
        let windows = [settings_ui::create(0, 0, 96, wrong).expect("settings"), welcome::create(0, 0, 96, wrong).expect("welcome")];
        for window in windows { assert_eq!(ui::is_dark(window), wrong); }
        for window in windows {
            unsafe { SendMessageW(window, WM_SETTINGCHANGE, None, None); }
            assert_eq!(ui::is_dark(window), ui::system_dark());
        }
        for window in windows { unsafe { DestroyWindow(window).unwrap(); } }
    });
}

/// Draws every page, light and dark, and saves pictures to `TILEWORK_SCREENSHOT_DIR`.
/// Nothing appears on the user's screen.
#[test]
#[ignore = "writes pictures of the settings and welcome windows"]
fn pictures_of_the_settings_window() {
    let Some(dir) = std::env::var_os("TILEWORK_SCREENSHOT_DIR").map(std::path::PathBuf::from) else { return };
    let (mut a, _) = fresh(5);
    a.cfg.excluded = vec!["calc.exe".into(), "Spotify.exe".into()];
    a.p.refused.borrow_mut().push(Action::Equalise.default_binding());
    a.register_hotkeys();
    for (h, file, name) in [(1, "chrome.exe", "Google Chrome"), (2, "explorer.exe", "Windows Explorer"), (3, "Code.exe", "Visual Studio Code"),
        (4, "WINWORD.EXE", "Microsoft Word"), (5, "a-program-with-an-unusually-long-file-name.exe", "A program whose description goes on and on and on")] {
        exe(&a, h, file);
        a.p.names.borrow_mut().insert(file, name);
    }
    a.config_path = Some(std::path::PathBuf::from(r"C:\Users\Maria\AppData\Local\Tilework\config.txt"));
    let view = a.settings_view();
    a.p.autostart.set(Some(true));
    let intros = [welcome::Intro::Welcome, welcome::Intro::News].map(|i| a.intro_content(i));
    on_hidden_desktop(move || {
        for dark in [false, true] {
            let theme = if dark { "dark" } else { "light" };
            for dpi in [96u32, 144] {
                let window = settings_ui::create(0, 0, dpi, dark).expect("window");
                settings_ui::show_view(window, &view);
                unsafe { let _ = ShowWindow(window, SW_SHOWNA); }
                for page in 0..settings_ui::PAGES.len() {
                    settings_ui::show_page(window, page);
                    snapshot(window, &dir.join(format!("settings-{theme}-{dpi}-{page}.bmp")));
                }
                unsafe { DestroyWindow(window).unwrap(); }
                for (name, content) in ["welcome", "news"].iter().zip(&intros) {
                    let window = welcome::create(0, 0, dpi, dark).expect("window");
                    welcome::show_content(window, content);
                    unsafe { let _ = ShowWindow(window, SW_SHOWNA); }
                    snapshot(window, &dir.join(format!("{name}-{theme}-{dpi}.bmp")));
                    unsafe { DestroyWindow(window).unwrap(); }
                }
            }
        }
    });
}

fn snapshot(window: HWND, path: &std::path::Path) {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(window, &mut r).unwrap();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(memory, bitmap.into());
        assert!(PrintWindow(window, memory, PRINT_WINDOW_FLAGS(0)).as_bool());
        let _ = GdiFlush();
        let size = (w * h * 4) as usize;
        let mut file = Vec::with_capacity(54 + size);
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(54 + size as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&w.to_le_bytes());
        file.extend_from_slice(&h.to_le_bytes());
        file.extend_from_slice(&[1, 0, 32, 0]);
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(std::slice::from_raw_parts(bits as *const u8, size));
        std::fs::write(path, file).unwrap();
        SelectObject(memory, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
    }
}

// ---------- welcome, open programs, about, tray ----------

#[test]
fn a_new_user_is_welcomed_once_and_an_update_shows_the_news_once() {
    use welcome::{intro_due, Intro};
    assert_eq!(intro_due("intro_seen=0\n"), Some(Intro::Welcome));
    assert_eq!(intro_due("# old file\nborder_width=2\n"), Some(Intro::News));
    assert_eq!(intro_due(""), Some(Intro::News));
    assert_eq!(intro_due("intro_seen=1\n"), None);
    assert_eq!(intro_due("\u{feff}intro_seen = 7\r\n"), None);

    let path = temp_config("intro");
    let _ = std::fs::remove_file(&path);
    Config::load_from(&path);
    assert_eq!(intro_due(&std::fs::read_to_string(&path).unwrap()), Some(Intro::Welcome));
    let (mut a, _) = fresh(1);
    a.config_path = Some(path.clone());
    a.intro_shown();
    assert_eq!(intro_due(&std::fs::read_to_string(&path).unwrap()), None);
    // Resetting the settings is no reason to greet anybody again.
    a.reset_settings();
    assert_eq!(intro_due(&std::fs::read_to_string(&path).unwrap()), None);
    // An existing file is never rewritten just by starting.
    std::fs::write(&path, "border_width=2\n").unwrap();
    Config::load_from(&path);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "border_width=2\n");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn the_welcome_window_shows_the_shortcuts_that_are_really_set() {
    let (mut a, _) = fresh(1);
    a.register_hotkeys();
    let c = a.intro_content(welcome::Intro::Welcome);
    assert!(c.keys[3].1.ends_with("+arrow keys") && c.keys[4].1.ends_with("+arrow keys") && c.keys[3].1 != c.keys[4].1, "{:?}", c.keys);
    assert_eq!(c.autostart, None);
    a.p.refused.borrow_mut().push(Action::Equalise.default_binding());
    a.set_hotkeys(&[(Action::ToggleFloat, None), (Action::Focus(Direction::Left), Binding::parse("Ctrl+Win+F9"))]);
    let c = a.intro_content(welcome::Intro::News);
    assert_eq!(c.keys[1].1, "Not set");
    assert!(c.keys[2].1.ends_with("(not working)"), "{:?}", c.keys);
    assert_eq!(c.keys[3].1, "See Settings, Shortcuts");
}

#[test]
fn the_welcome_window_layout_never_overlaps() {
    for dpi in [96, 120, 144, 192] {
        let ((w, h), items) = welcome::layout(dpi);
        assert!(items.iter().all(|i| i.1.x >= 0 && i.1.y >= 0 && i.1.right() <= w && i.1.bottom() <= h), "{dpi}");
        assert_no_overlap(&items.iter().map(|i| i.1).collect::<Vec<_>>());
    }
}

#[test]
fn open_programs_are_offered_by_name_until_they_are_kept_out() {
    let (mut a, _) = fresh(5);
    for (h, file) in [(1, "chrome.exe"), (2, "Chrome.exe"), (3, "tool.exe"), (4, "tilework.exe"), (5, "gone.exe")] { exe(&a, h, file); }
    a.p.names.borrow_mut().insert("chrome.exe", "Google Chrome");
    a.p.names.borrow_mut().insert("tool.exe", "Tool");
    // A minimized program is still open; a hidden window is not.
    a.p.windows.borrow_mut().get_mut(&3).unwrap().minimized = true;
    a.p.windows.borrow_mut().get_mut(&5).unwrap().hidden = true;
    let entry = |exe: &str, label: &str| (exe.to_string(), label.to_string());
    assert_eq!(a.settings_view().open, [entry("chrome.exe", "Google Chrome (chrome.exe)"), entry("tool.exe", "tool.exe")]);
    a.set_excluded("chrome.exe", true);
    assert_eq!(a.settings_view().open, [entry("tool.exe", "tool.exe")]);
    a.set_excluded("chrome.exe", false);
    assert_eq!(a.settings_view().open.len(), 2);
}

#[test]
fn the_about_page_opens_pages_and_the_log_folder_but_never_as_administrator() {
    let (mut a, _) = fresh(1);
    assert!(!a.about(About::LogFolder).is_empty() && a.p.opened.borrow().is_empty());
    a.config_path = Some(std::path::PathBuf::from(r"C:\data\Tilework\config.txt"));
    for what in [About::Project, About::Releases, About::Issues, About::LogFolder] { assert_eq!(a.about(what), ""); }
    assert_eq!(a.p.opened.borrow().len(), 4);
    assert_eq!(a.p.opened.borrow()[3], r"C:\data\Tilework");
    assert!(a.p.opened.borrow()[..3].iter().all(|url| url.starts_with("https://github.com/Jas0nOW/Tilework")));
    a.p.elevated.set(true);
    assert!(a.about(About::Project).contains("https://github.com/Jas0nOW/Tilework"));
    assert_eq!(a.p.opened.borrow().len(), 4);
}

#[test]
fn the_tray_menu_is_short_and_shows_the_state() {
    let (mut a, _) = fresh(2);
    a.reconcile(false);
    a.register_hotkeys();
    let labels = |a: &mut App<FakeWin>| menu_items(&a.menu_snapshot()).into_iter()
        .filter_map(|i| match i { MenuItem::Entry { label, .. } => Some(label), MenuItem::Separator => None }).collect::<Vec<_>>();
    let on = labels(&mut a);
    assert!(on[0].starts_with("Turn tiling off") && on[0].contains('\t'), "{on:?}");
    for wanted in ["Settings...", "Help and shortcuts...", "About Tilework...", "Restart as administrator", "Exit Tilework"] {
        assert!(on.iter().any(|l| l == wanted), "{wanted} {on:?}");
    }
    assert!(on.len() <= 10, "{on:?}");
    assert!(a.tray_tip().contains("ON for this desktop"));
    a.toggle();
    assert!(labels(&mut a)[0].starts_with("Turn tiling on"));
    assert!(a.tray_tip().contains("OFF for this desktop"));
    a.p.elevated.set(true);
    assert!(labels(&mut a).iter().any(|l| l == "Running as administrator"));
    assert!(a.tray_tip().ends_with("(Administrator)"));
}

#[test]
fn the_tray_picture_differs_in_shape_when_tiling_is_off() {
    let (on, off) = (icon_pixels(true), icon_pixels(false));
    let shape = |px: &[u32]| px.iter().map(|&p| p >> 24 != 0).collect::<Vec<_>>();
    assert!(shape(&on).iter().zip(shape(&off)).filter(|(a, b)| **a != *b).count() > 100);
}

// ---------- review findings ----------

/// After a restart the windows sit on their tiles, which must not count as their place from before
/// tiling: releasing one has to move it visibly.
#[test]
fn a_window_released_after_a_restart_does_not_stay_on_its_old_tile() {
    for exclude in [false, true] {
        let path = temp_config("release-restart");
        let (mut a, _) = fresh(4);
        a.config_path = Some(path.clone());
        exe(&a, 2, "chat.exe");
        a.reconcile(false);
        let tiles = rects(&a, 1..=4);

        let (mut b, _) = fresh(4);
        b.config_path = Some(path.clone());
        exe(&b, 2, "chat.exe");
        for (h, r) in (1..=4).zip(&tiles) { b.p.windows.borrow_mut().get_mut(&h).unwrap().rect = *r; }
        b.load_layout();
        b.reconcile(false);
        if exclude { b.set_excluded("chat.exe", true); } else { b.toggle_float(2); }
        assert_eq!(rect(&b, 2), commands::release_rect(AREA, None), "exclude={exclude}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

#[test]
fn a_window_that_gave_way_returns_although_older_windows_are_already_too_small() {
    let (mut a, _) = fresh(2);
    a.reconcile(false);
    a.mins.insert(1, LearnedMinimum { size: (2500, 0), dpi: 96 });
    a.yielded.insert(3);
    open(&mut a, 3);
    assert!(tiled(&a, 3) && a.yielded.is_empty());
}

#[test]
fn the_store_app_host_is_never_offered_or_accepted_as_an_exception() {
    let path = temp_config("store-host");
    std::fs::write(&path, "").unwrap();
    let (mut a, _) = fresh(2);
    a.config_path = Some(path.clone());
    for h in [1, 2] { exe(&a, h, "ApplicationFrameHost.exe"); }
    a.reconcile(false);
    a.p.foreground.set(1);
    a.refresh_focus();
    assert_eq!(a.menu_target(), None);
    a.set_excluded("ApplicationFrameHost.exe", true);
    a.add_exception("applicationframehost");
    assert!(a.cfg.excluded.is_empty() && tiled(&a, 1) && tiled(&a, 2));
    assert!(Config::parse("excluded_programs=ApplicationFrameHost.exe|a.exe").excluded == ["a.exe"]);
    assert!(a.settings_view().open.is_empty());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn changing_the_exceptions_keeps_entries_added_to_the_file_by_hand() {
    let path = temp_config("hand-list");
    std::fs::write(&path, "excluded_programs=chat.exe\n").unwrap();
    let (mut a, _) = fresh(1);
    a.config_path = Some(path.clone());
    a.reload_settings();
    std::fs::write(&path, "excluded_programs=chat.exe|game.exe\n").unwrap();
    a.set_excluded("calc.exe", true);
    assert_eq!(Config::load_from(&path).excluded, ["chat.exe", "game.exe", "calc.exe"]);
    std::fs::write(&path, "excluded_programs=chat.exe|game.exe|calc.exe|new.exe\n").unwrap();
    a.set_excluded("chat.exe", false);
    assert_eq!(Config::load_from(&path).excluded, ["game.exe", "calc.exe", "new.exe"]);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_typed_name_with_a_dot_still_gets_its_extension() {
    let (mut a, _) = fresh(1);
    for typed in ["Microsoft.Photos", "Tool.EXE", "calc"] { assert!(a.add_exception(typed)); }
    assert_eq!(a.cfg.excluded, ["Microsoft.Photos.exe", "Tool.EXE", "calc.exe"]);
}

#[test]
fn the_tray_menu_only_acts_on_a_window_of_the_shown_desktop() {
    let (mut a, _) = fresh(2);
    a.reconcile(false);
    a.p.foreground.set(2);
    a.refresh_focus();
    assert!(a.menu_target().is_some());
    a.p.windows.borrow_mut().get_mut(&2).unwrap().desktop = 2;
    assert_eq!(a.menu_target(), None);
}

/// A changed work area (taskbar, resolution) must not bring back an order remembered from before.
#[test]
fn the_newest_arrangement_wins_while_the_windows_stay_on_their_monitor() {
    let (mut a, key) = fresh(3);
    a.reconcile(false);
    let other = Rect::new(0, 0, 1920, 1080);
    a.p.area.set(other);
    a.refresh_surfaces();
    assert!(a.surfaces.get_mut(&key).unwrap().tree.swap(1, 3));
    a.apply(key, true);
    a.reconcile(false);
    let newest = order(&a, key, 1..=3);
    a.p.area.set(AREA);
    a.refresh_surfaces();
    assert_eq!(order(&a, key, 1..=3), newest);
}

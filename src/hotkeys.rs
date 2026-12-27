//! Keyboard shortcuts: the actions, their defaults, the text form used in `config.ini` and the
//! key-capture logic of the shortcut window. No Windows calls, so all of it is tested directly.

use std::fmt;

/// `RegisterHotKey` modifier bits.
pub const MOD_ALT: u32 = 1;
pub const MOD_CTRL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

const VK_BACK: u32 = 0x08;
const VK_TAB: u32 = 0x09;
const VK_ESCAPE: u32 = 0x1B;
const VK_DELETE: u32 = 0x2E;
const VK_F4: u32 = 0x73;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction { Left, Right, Up, Down }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ToggleTiling,
    ToggleFloat,
    Equalise,
    Focus(Direction),
    Swap(Direction),
}

pub const COUNT: usize = 11;

/// Every bindable action, in the order shown and registered. The position is the hotkey id minus 1.
pub const ACTIONS: [Action; COUNT] = [
    Action::ToggleTiling,
    Action::ToggleFloat,
    Action::Equalise,
    Action::Focus(Direction::Left),
    Action::Focus(Direction::Right),
    Action::Focus(Direction::Up),
    Action::Focus(Direction::Down),
    Action::Swap(Direction::Left),
    Action::Swap(Direction::Right),
    Action::Swap(Direction::Up),
    Action::Swap(Direction::Down),
];

impl Action {
    pub fn index(self) -> usize {
        ACTIONS.iter().position(|a| *a == self).expect("every action is listed")
    }

    pub fn id(self) -> i32 { self.index() as i32 + 1 }

    pub fn from_id(id: usize) -> Option<Action> {
        id.checked_sub(1).and_then(|i| ACTIONS.get(i)).copied()
    }

    pub fn config_key(self) -> &'static str {
        use Direction::*;
        match self {
            Action::ToggleTiling => "hotkey_toggle_tiling",
            Action::ToggleFloat => "hotkey_toggle_float",
            Action::Equalise => "hotkey_equalise",
            Action::Focus(Left) => "hotkey_focus_left",
            Action::Focus(Right) => "hotkey_focus_right",
            Action::Focus(Up) => "hotkey_focus_up",
            Action::Focus(Down) => "hotkey_focus_down",
            Action::Swap(Left) => "hotkey_swap_left",
            Action::Swap(Right) => "hotkey_swap_right",
            Action::Swap(Up) => "hotkey_swap_up",
            Action::Swap(Down) => "hotkey_swap_down",
        }
    }

    pub fn label(self) -> &'static str {
        use Direction::*;
        match self {
            Action::ToggleTiling => "Turn tiling on or off",
            Action::ToggleFloat => "Float or tile this window",
            Action::Equalise => "Make all tiles equal",
            Action::Focus(Left) => "Go to the window on the left",
            Action::Focus(Right) => "Go to the window on the right",
            Action::Focus(Up) => "Go to the window above",
            Action::Focus(Down) => "Go to the window below",
            Action::Swap(Left) => "Move window left",
            Action::Swap(Right) => "Move window right",
            Action::Swap(Up) => "Move window up",
            Action::Swap(Down) => "Move window down",
        }
    }

    /// Defaults avoid the shortcuts Windows 10 and 11 use themselves: Win+Arrow (snap),
    /// Win+Shift+Arrow (move to monitor), Win+Ctrl+Left/Right (virtual desktops) and
    /// Win+Alt+Up/Down (snap halves).
    pub fn default_binding(self) -> Binding {
        const FOCUS: u32 = MOD_CTRL | MOD_ALT | MOD_WIN;
        const SWAP: u32 = MOD_CTRL | MOD_SHIFT | MOD_WIN;
        let arrow = |d| match d { Direction::Left => 0x25, Direction::Up => 0x26, Direction::Right => 0x27, Direction::Down => 0x28 };
        match self {
            Action::ToggleTiling => Binding { mods: MOD_WIN, vk: 'Y' as u32 },
            Action::ToggleFloat => Binding { mods: FOCUS, vk: 'F' as u32 },
            Action::Equalise => Binding { mods: FOCUS, vk: 'E' as u32 },
            Action::Focus(d) => Binding { mods: FOCUS, vk: arrow(d) },
            Action::Swap(d) => Binding { mods: SWAP, vk: arrow(d) },
        }
    }
}

/// One key combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub mods: u32,
    pub vk: u32,
}

/// The binding of every action; `None` means the user cleared it.
pub type Bindings = [Option<Binding>; COUNT];

pub fn default_bindings() -> Bindings {
    ACTIONS.map(|a| Some(a.default_binding()))
}

const NAMED: [(u32, &str); 24] = [
    (VK_BACK, "Backspace"), (VK_TAB, "Tab"), (0x0D, "Enter"), (0x13, "Pause"), (VK_ESCAPE, "Esc"),
    (0x20, "Space"), (0x21, "PageUp"), (0x22, "PageDown"), (0x23, "End"), (0x24, "Home"),
    (0x25, "Left"), (0x26, "Up"), (0x27, "Right"), (0x28, "Down"), (0x2C, "PrintScreen"),
    (0x2D, "Insert"), (VK_DELETE, "Delete"), (0x6A, "NumpadMultiply"), (0x6B, "NumpadPlus"),
    (0x6D, "NumpadMinus"), (0x6E, "NumpadDecimal"), (0x6F, "NumpadDivide"), (0x90, "NumLock"),
    (0x91, "ScrollLock"),
];

fn key_name(vk: u32) -> String {
    if let Some((_, name)) = NAMED.iter().find(|(v, _)| *v == vk) { return (*name).to_string(); }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        0x60..=0x69 => format!("Numpad{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        _ => format!("Key{vk}"),
    }
}

fn key_code(name: &str) -> Option<u32> {
    if let Some((vk, _)) = NAMED.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)) { return Some(*vk); }
    let upper = name.to_ascii_uppercase();
    if upper.len() == 1 {
        let c = upper.as_bytes()[0];
        return c.is_ascii_alphanumeric().then_some(u32::from(c));
    }
    if let Some(n) = upper.strip_prefix("NUMPAD").and_then(|n| n.parse::<u32>().ok()) { return (n <= 9).then_some(0x60 + n); }
    if let Some(n) = upper.strip_prefix("KEY").and_then(|n| n.parse::<u32>().ok()) { return (1..=254).contains(&n).then_some(n); }
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) { return (1..=24).contains(&n).then_some(0x6F + n); }
    None
}

impl fmt::Display for Binding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (bit, name) in [(MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift"), (MOD_WIN, "Win")] {
            if self.mods & bit != 0 { write!(f, "{name}+")?; }
        }
        f.write_str(&key_name(self.vk))
    }
}

impl Binding {
    /// Parses `Ctrl+Alt+Win+Left`. A combination needs Ctrl, Alt or Win, else it would take a key
    /// away from typing.
    pub fn parse(text: &str) -> Option<Binding> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let vk = key_code(parts.pop()?)?;
        let mut mods = 0;
        for part in parts {
            mods |= match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => MOD_CTRL,
                "alt" => MOD_ALT,
                "shift" => MOD_SHIFT,
                "win" | "windows" => MOD_WIN,
                _ => return None,
            };
        }
        (mods & (MOD_CTRL | MOD_ALT | MOD_WIN) != 0).then_some(Binding { mods, vk })
    }

    /// Why the shortcut window does not accept a pressed combination.
    pub fn problem(self) -> Option<&'static str> {
        if self.mods & (MOD_CTRL | MOD_ALT | MOD_WIN) == 0 {
            return Some("Hold Ctrl, Alt or Win together with the key.");
        }
        let types_text = matches!(self.vk, 0x30..=0x39 | 0x41..=0x5A | 0xBA..=0xE2);
        if self.mods & MOD_WIN == 0 && types_text {
            if self.mods == MOD_CTRL || self.mods == MOD_ALT {
                return Some("That would block a common shortcut in other programs. Add Win.");
            }
            if self.mods == MOD_CTRL | MOD_ALT {
                return Some("That would block typing AltGr characters. Add Win.");
            }
        }
        None
    }
}

/// Whether an action's shortcut currently works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Active,
    Off,
    /// Another action has the same keys and is registered first.
    SameAs(Action),
    /// `RegisterHotKey` failed: Windows or another program owns the combination.
    Refused,
}

impl Status {
    pub fn is_problem(self) -> bool { matches!(self, Status::SameAs(_) | Status::Refused) }
}

/// What a key event means while the shortcut window waits for a new combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Bind(Binding),
    Clear,
    Cancel,
    Rejected(&'static str),
}

/// State of one capture. Win and Alt are swallowed so they cannot open the Start menu or a window
/// menu; every swallowed key press also swallows its release.
#[derive(Default)]
pub struct Capture {
    mods: u32,
    swallowed: Vec<u32>,
    done: bool,
}

fn modifier(vk: u32) -> Option<u32> {
    match vk {
        0x10 | 0xA0 | 0xA1 => Some(MOD_SHIFT),
        0x11 | 0xA2 | 0xA3 => Some(MOD_CTRL),
        0x12 | 0xA4 | 0xA5 => Some(MOD_ALT),
        0x5B | 0x5C => Some(MOD_WIN),
        _ => None,
    }
}

impl Capture {
    /// Returns whether to swallow the event, and the result once the user has decided.
    pub fn key(&mut self, vk: u32, down: bool) -> (bool, Option<Outcome>) {
        if !down {
            if let Some(m) = modifier(vk) { self.mods &= !m; }
            let held = self.swallowed.iter().position(|&k| k == vk);
            if let Some(i) = held { self.swallowed.remove(i); }
            return (held.is_some(), None);
        }
        if let Some(m) = modifier(vk) {
            self.mods |= m;
            let swallow = m == MOD_ALT || m == MOD_WIN;
            if swallow { self.hold(vk); }
            return (swallow, None);
        }
        // Keys pressed after the decision (auto-repeat) stay swallowed until released.
        if self.done { return (self.swallowed.contains(&vk), None); }
        // Tab keeps moving the focus, so the window stays usable with the keyboard alone.
        if vk == VK_TAB && self.mods & MOD_WIN == 0 {
            self.done = true;
            return (false, Some(Outcome::Cancel));
        }
        self.hold(vk);
        let outcome = if self.mods == 0 && vk == VK_ESCAPE || self.mods == MOD_ALT && vk == VK_F4 {
            Outcome::Cancel
        } else if self.mods == 0 && matches!(vk, VK_BACK | VK_DELETE) {
            Outcome::Clear
        } else {
            let binding = Binding { mods: self.mods, vk };
            match binding.problem() {
                Some(reason) => return (true, Some(Outcome::Rejected(reason))),
                None => Outcome::Bind(binding),
            }
        };
        self.done = true;
        (true, Some(outcome))
    }

    fn hold(&mut self, vk: u32) {
        if !self.swallowed.contains(&vk) { self.swallowed.push(vk); }
    }

    /// The decision is made and every swallowed key has been released.
    pub fn finished(&self) -> bool { self.done && self.swallowed.is_empty() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_is_unique_valid_and_round_trips_as_text() {
        let defaults = default_bindings();
        for (i, a) in ACTIONS.iter().enumerate() {
            let b = defaults[i].unwrap();
            assert_eq!(Binding::parse(&b.to_string()), Some(b), "{a:?}");
            assert_eq!(b.problem(), None, "{a:?}");
            assert_eq!(defaults.iter().filter(|o| **o == Some(b)).count(), 1, "{a:?} {b}");
            assert_eq!(Action::from_id(a.id() as usize), Some(*a));
            assert_eq!(ACTIONS.iter().filter(|o| o.config_key() == a.config_key()).count(), 1);
        }
        assert_eq!(Action::from_id(0), None);
        assert_eq!(Action::from_id(COUNT + 1), None);
        assert_eq!(Action::ToggleTiling.default_binding().to_string(), "Win+Y");
        assert_eq!(Action::Focus(Direction::Left).default_binding().to_string(), "Ctrl+Alt+Win+Left");
        assert_eq!(Action::Swap(Direction::Down).default_binding().to_string(), "Ctrl+Shift+Win+Down");
    }

    #[test]
    fn defaults_avoid_the_windows_shortcuts() {
        // Windows uses these arrow and letter combinations itself.
        let taken = [
            "Win+Left", "Win+Right", "Win+Up", "Win+Down", "Win+Shift+Left", "Win+Shift+Right", "Win+Shift+Up", "Win+Shift+Down",
            "Win+Ctrl+Left", "Win+Ctrl+Right", "Win+Alt+Up", "Win+Alt+Down", "Win+Ctrl+F", "Win+E", "Win+F", "Ctrl+Shift+Win+B",
        ];
        for b in default_bindings().into_iter().flatten() {
            assert!(taken.iter().all(|t| Binding::parse(t) != Some(b)), "{b}");
        }
    }

    #[test]
    fn parsing_accepts_every_key_kind_and_rejects_nonsense() {
        for text in ["Win+Y", "Ctrl+Alt+F12", "Alt+Numpad7", "Win+Key186", "Ctrl+Space", "Win+PageDown", "Alt+Shift+0"] {
            assert_eq!(Binding::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(Binding::parse(" win + y "), Some(Action::ToggleTiling.default_binding()));
        for text in ["", "Y", "Shift+Y", "Win+", "Win+Nope", "Hyper+Y", "Win+F25", "none"] {
            assert_eq!(Binding::parse(text), None, "{text:?}");
        }
    }

    fn press(c: &mut Capture, keys: &[u32]) -> Option<Outcome> {
        keys.iter().filter_map(|&k| c.key(k, true).1).last()
    }

    #[test]
    fn capture_reads_a_combination_and_swallows_matching_releases() {
        let mut c = Capture::default();
        assert_eq!(c.key(0x5B, true), (true, None), "Win is swallowed, the Start menu stays closed");
        assert_eq!(c.key(0xA2, true), (false, None));
        assert_eq!(c.key(0x25, true), (true, Some(Outcome::Bind(Binding { mods: MOD_WIN | MOD_CTRL, vk: 0x25 }))));
        assert_eq!(c.key(0x25, true), (true, None), "auto-repeat after the decision");
        assert!(!c.finished());
        assert_eq!(c.key(0x25, false), (true, None));
        assert_eq!(c.key(0xA2, false), (false, None));
        assert_eq!(c.key(0x5B, false), (true, None));
        assert!(c.finished());
    }

    #[test]
    fn capture_cancels_clears_and_explains_rejections() {
        assert_eq!(press(&mut Capture::default(), &[VK_ESCAPE]), Some(Outcome::Cancel));
        assert_eq!(press(&mut Capture::default(), &[VK_DELETE]), Some(Outcome::Clear));
        assert_eq!(press(&mut Capture::default(), &[VK_BACK]), Some(Outcome::Clear));
        assert_eq!(press(&mut Capture::default(), &[0xA4, VK_F4]), Some(Outcome::Cancel));
        let mut c = Capture::default();
        assert_eq!(c.key(VK_TAB, true), (false, Some(Outcome::Cancel)), "Tab moves on");
        let mut c = Capture::default();
        assert!(matches!(press(&mut c, &[u32::from(b'A')]), Some(Outcome::Rejected(_))));
        c.key(u32::from(b'A'), false);
        assert!(!c.finished(), "still waiting after a rejected key");
        for keys in [[0xA0, u32::from(b'A')], [0xA2, u32::from(b'C')], [0xA4, u32::from(b'H')]] {
            assert!(matches!(press(&mut Capture::default(), &keys), Some(Outcome::Rejected(_))), "{keys:?}");
        }
        assert!(matches!(press(&mut Capture::default(), &[0xA2, 0xA5, u32::from(b'E')]), Some(Outcome::Rejected(_))), "AltGr");
        assert!(matches!(press(&mut Capture::default(), &[0xA2, 0xA4, 0x25]), Some(Outcome::Bind(_))));
    }
}

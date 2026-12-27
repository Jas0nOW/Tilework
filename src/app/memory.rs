//! Remembered layouts. Every monitor work area keeps the last arrangement of its windows, so a
//! window that comes back (after a restart or update, a replugged monitor, hiding to the tray,
//! floating or an exception) takes its old place again. The text form is kept next to the settings.

use crate::tree::{Hwnd, Node, Orientation, Rect, Tree, MAX_ZONES};
use std::collections::{HashMap, HashSet};

/// Old work areas (other resolutions, desktops long gone) are forgotten beyond this.
const MAX_ENTRIES: usize = 32;
const MAX_NESTING: usize = 16;

struct Entry {
    desktop: u128,
    area: Rect,
    tree: Tree,
    /// Which process each window belonged to; Windows reuses window handles.
    idents: HashMap<Hwnd, String>,
}

impl Entry {
    fn knows(&self, h: Hwnd, ident: &str) -> bool {
        self.idents.get(&h).is_some_and(|i| i == ident) && self.tree.contains(h)
    }

    fn only(&self, keep: &HashSet<Hwnd>) -> Tree {
        let mut tree = self.tree.clone();
        for h in tree.leaves() {
            if !keep.contains(&h) { tree.remove(h); }
        }
        tree
    }
}

#[derive(Default)]
pub(super) struct Memory {
    entries: Vec<Entry>,
}

impl Memory {
    fn entry(&self, desktop: u128, area: Rect) -> Option<&Entry> {
        self.entries.iter().find(|e| e.desktop == desktop && e.area == area)
    }

    pub(super) fn knows(&self, desktop: u128, area: Rect, h: Hwnd, ident: &str) -> bool {
        self.entry(desktop, area).is_some_and(|e| e.knows(h, ident))
    }

    /// Puts `h` back where it was, provided the windows that are there now still stand as
    /// remembered; a layout that was changed since is never rearranged.
    pub(super) fn rejoin(&self, desktop: u128, area: Rect, tree: &mut Tree, h: Hwnd, ident: &str) -> bool {
        let Some(entry) = self.entry(desktop, area).filter(|e| e.knows(h, ident)) else { return false };
        let mut keep: HashSet<Hwnd> = tree.leaves().into_iter().collect();
        if !tree.same_zones(&entry.only(&keep)) { return false; }
        keep.insert(h);
        tree.take_zones(entry.only(&keep));
        true
    }

    /// The remembered arrangement of `windows`, with unknown ones added at the end.
    pub(super) fn arrange(&self, desktop: u128, area: Rect, windows: &[(Hwnd, String)]) -> Option<Tree> {
        let entry = self.entry(desktop, area)?;
        let known: HashSet<Hwnd> = windows.iter().filter(|(h, i)| entry.knows(*h, i)).map(|(h, _)| *h).collect();
        if known.is_empty() { return None; }
        let mut tree = entry.only(&known);
        for (h, _) in windows { tree.add(*h, area, None); }
        Some(tree)
    }

    /// Records a layout. Returns whether anything changed; an arrangement that only lacks some
    /// remembered windows keeps them.
    pub(super) fn remember(&mut self, desktop: u128, area: Rect, tree: &Tree, idents: Vec<(Hwnd, String)>) -> bool {
        if tree.is_empty() || area.w <= 0 || area.h <= 0 { return false; }
        if let Some(entry) = self.entry(desktop, area) {
            let keep = idents.iter().map(|(h, _)| *h).collect();
            if idents.iter().all(|(h, i)| entry.knows(*h, i)) && tree.same_zones(&entry.only(&keep)) { return false; }
        }
        self.entries.retain(|e| e.desktop != desktop || e.area != area);
        self.entries.push(Entry { desktop, area, tree: tree.clone(), idents: idents.into_iter().collect() });
        if self.entries.len() > MAX_ENTRIES { self.entries.remove(0); }
        true
    }

    pub(super) fn to_text(&self) -> String {
        let mut text = String::from("# Window arrangement, written by Tilework.\n");
        for e in &self.entries {
            let Some(root) = e.tree.root() else { continue };
            let a = e.area;
            text.push_str(&format!("surface {:x} {} {} {} {} ", e.desktop, a.x, a.y, a.w, a.h));
            write_node(root, &mut text);
            text.push('\n');
            for h in e.tree.leaves() {
                if let Some(ident) = e.idents.get(&h) { text.push_str(&format!("window {h} {ident}\n")); }
            }
        }
        text
    }

    /// Unreadable lines are skipped; a damaged file only loses the remembered positions.
    pub(super) fn parse(text: &str) -> Memory {
        let mut memory = Memory::default();
        let mut open = false;
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("surface") => {
                    open = false;
                    if let Some(entry) = parse_surface(words) && memory.entries.len() < MAX_ENTRIES {
                        memory.entries.push(entry);
                        open = true;
                    }
                }
                Some("window") if open => {
                    if let (Some(h), Some(ident), Some(entry)) = (words.next().and_then(|w| w.parse().ok()), words.next(), memory.entries.last_mut()) {
                        entry.idents.insert(h, ident.to_string());
                    }
                }
                _ => {}
            }
        }
        memory
    }
}

fn parse_surface<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Entry> {
    let desktop = u128::from_str_radix(words.next()?, 16).ok()?;
    let mut number = || words.next()?.parse::<i32>().ok();
    let area = Rect::new(number()?, number()?, number()?, number()?);
    let mut rest = words.next()?;
    let root = read_node(&mut rest, &mut HashSet::new(), 0)?;
    rest.is_empty().then(|| Entry { desktop, area, tree: Tree::from_root(root), idents: HashMap::new() })
}

/// A window is its handle; a container is `H(weight:node,...)`, lower case once resized by hand.
fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::Leaf(h) => out.push_str(&h.to_string()),
        Node::Container { orient, children, weights, auto } => {
            let letter = if *orient == Orientation::Horizontal { 'H' } else { 'V' };
            out.push(if *auto { letter } else { letter.to_ascii_lowercase() });
            out.push('(');
            for (i, (child, weight)) in children.iter().zip(weights).enumerate() {
                if i > 0 { out.push(','); }
                out.push_str(&format!("{weight}:"));
                write_node(child, out);
            }
            out.push(')');
        }
    }
}

fn read_node(text: &mut &str, seen: &mut HashSet<Hwnd>, depth: usize) -> Option<Node> {
    let first = text.chars().next()?;
    let orient = match first.to_ascii_uppercase() {
        'H' => Some(Orientation::Horizontal),
        'V' => Some(Orientation::Vertical),
        _ => None,
    };
    let Some(orient) = orient else {
        let end = text.find([',', ')']).unwrap_or(text.len());
        let h: Hwnd = text[..end].parse().ok()?;
        *text = &text[end..];
        return seen.insert(h).then_some(Node::Leaf(h));
    };
    if depth >= MAX_NESTING { return None; }
    *text = text[1..].strip_prefix('(')?;
    let (mut children, mut weights) = (Vec::new(), Vec::new());
    loop {
        let (weight, rest) = text.split_once(':')?;
        let weight: f64 = weight.parse().ok()?;
        if !weight.is_finite() || weight <= 0.0 || children.len() >= MAX_ZONES { return None; }
        *text = rest;
        children.push(read_node(text, seen, depth + 1)?);
        weights.push(weight);
        let next = text.chars().next()?;
        *text = &text[next.len_utf8()..];
        match next {
            ',' => {}
            ')' => break,
            _ => return None,
        }
    }
    (children.len() >= 2).then_some(Node::Container { orient, children, weights, auto: first.is_ascii_uppercase() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(-1920, 40, 1920, 1040);

    fn remembered(n: isize) -> (Memory, Tree) {
        let mut tree = Tree::new();
        for h in 1..=n { tree.add(h, AREA, None); }
        assert!(tree.set_edge(AREA, 1, Edge::Right, -1200));
        let mut memory = Memory::default();
        let idents = (1..=n).map(|h| (h, format!("p{h}"))).collect();
        assert!(memory.remember(u128::MAX, AREA, &tree, idents));
        (memory, tree)
    }
    use crate::tree::Edge;

    #[test]
    fn the_text_form_round_trips_exactly() {
        let (memory, tree) = remembered(7);
        let read = Memory::parse(&memory.to_text());
        assert_eq!(read.to_text(), memory.to_text());
        assert!(read.entries[0].tree.same_zones(&tree));
        assert_eq!((read.entries[0].desktop, read.entries[0].area), (u128::MAX, AREA));
    }

    #[test]
    fn damaged_files_are_ignored_line_by_line() {
        for text in [
            "surface zz 0 0 1 1 5", "surface 1 0 0 1 1 H(1:5)", "surface 1 0 0 1 1 H(1:5,1:5)", "surface 1 0 0 1 1 H(0:5,1:6)",
            "surface 1 0 0 1 1 H(NaN:5,1:6)", "surface 1 0 0 1 1 H(1:5,1:6", "surface 1 0 0 1 1 H(1:5,1:6)x", "surface 1 0 0 1 1 H(1:1,1:2,1:3,1:4,1:5)", "window 5 p5", "",
        ] {
            assert!(Memory::parse(text).entries.is_empty(), "{text}");
        }
        let deep = format!("surface 1 0 0 1 1 {}9{}", "H(1:".repeat(5000), ",1:8)".repeat(5000));
        assert!(Memory::parse(&deep).entries.is_empty());
        assert_eq!(Memory::parse("surface 1 0 0 1 1 H(1:5,1:6)\ngarbage\nwindow x y\nwindow 5 p5").entries[0].idents.len(), 1);
    }

    #[test]
    fn a_window_returns_to_its_zone_in_any_order_but_never_rearranges_a_changed_layout() {
        let (memory, full) = remembered(6);
        for order in [[1, 2, 3, 4, 5, 6], [6, 5, 4, 3, 2, 1], [3, 6, 1, 5, 2, 4]] {
            let mut tree = Tree::new();
            for h in order { assert!(memory.rejoin(u128::MAX, AREA, &mut tree, h, &format!("p{h}")), "{order:?} {h}"); }
            assert!(tree.same_zones(&full), "{order:?}");
        }
        let mut changed = full.clone();
        changed.remove(6);
        changed.swap(1, 2);
        assert!(!memory.rejoin(u128::MAX, AREA, &mut changed, 6, "p6"));
        let mut tree = Tree::new();
        assert!(!memory.rejoin(u128::MAX, AREA, &mut tree, 1, "another process"), "a reused handle");
        assert!(!memory.rejoin(u128::MAX, Rect::new(0, 0, 800, 600), &mut tree, 1, "p1"), "another work area");
    }

    #[test]
    fn a_layout_that_only_lacks_windows_keeps_their_places() {
        let (mut memory, full) = remembered(5);
        let mut tree = full.clone();
        tree.remove(2);
        let idents: Vec<_> = tree.leaves().into_iter().map(|h| (h, format!("p{h}"))).collect();
        assert!(!memory.remember(u128::MAX, AREA, &tree, idents.clone()));
        tree.swap(1, 3);
        assert!(memory.remember(u128::MAX, AREA, &tree, idents));
        assert!(!memory.knows(u128::MAX, AREA, 2, "p2"));
    }
}

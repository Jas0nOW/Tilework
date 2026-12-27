//! Zone tree for one monitor on one virtual desktop.
//!
//! The screen is divided into *zones*. A container holds up to [`MAX_ZONES`] zones side by side
//! (horizontal) or stacked (vertical); every zone is either a window or another container.
//! Dropping a window on the edge of another window only changes the area of that window, all
//! other windows keep their place. Zone sizes stay equal until the user resizes them.

pub const MAX_ZONES: usize = 4;
pub const MAX_DEPTH: usize = 5;
/// Smallest zone a window may get: enough of the title bar stays free to grab and move it.
#[cfg(not(test))]
static MIN_W_PX: AtomicI32 = AtomicI32::new(260);
#[cfg(not(test))]
static MIN_H_PX: AtomicI32 = AtomicI32::new(160);

#[cfg(test)]
thread_local! {
    static TEST_MIN_ZONE: std::cell::Cell<(i32, i32)> = const { std::cell::Cell::new((260, 160)) };
}

fn min_w() -> i32 {
    #[cfg(not(test))]
    { MIN_W_PX.load(Ordering::Relaxed) }
    #[cfg(test)]
    { TEST_MIN_ZONE.with(|min| min.get().0) }
}

fn min_h() -> i32 {
    #[cfg(not(test))]
    { MIN_H_PX.load(Ordering::Relaxed) }
    #[cfg(test)]
    { TEST_MIN_ZONE.with(|min| min.get().1) }
}

/// Sets the smallest zone size (from the user's settings).
pub fn set_min_zone(w: i32, h: i32) {
    #[cfg(not(test))]
    {
        MIN_W_PX.store(w, Ordering::Relaxed);
        MIN_H_PX.store(h, Ordering::Relaxed);
    }
    #[cfg(test)]
    TEST_MIN_ZONE.with(|min| min.set((w, h)));
}

use std::collections::{HashMap, HashSet};
#[cfg(not(test))]
use std::sync::atomic::{AtomicI32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.right() && py >= self.y && py < self.bottom()
    }
}

/// `Horizontal`: zones side by side. `Vertical`: zones stacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropZone {
    Center,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

pub type Hwnd = isize;

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Leaf(Hwnd),
    Container {
        orient: Orientation,
        children: Vec<Node>,
        weights: Vec<f64>,
        /// true until the user resizes a zone: new zones then get an equal share.
        auto: bool,
    },
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    root: Option<Node>,
    /// Minimum size some windows insist on (learned at runtime); used for placement checks.
    pub mins: HashMap<Hwnd, (i32, i32)>,
    /// Leaves temporarily omitted from layout without changing their positions or weights.
    pub skipped: HashSet<Hwnd>,
    /// Scale of the monitor (96 = 100 %; 0 counts as 96). The smallest zone grows with it.
    pub dpi: u32,
}

/// Where an automatically placed window goes.
#[derive(Clone, Debug)]
enum Cand {
    Around(Hwnd, DropZone),
    /// A new full-length column at this index of a horizontal root.
    Column(usize),
    /// A slot in an existing container, addressed by child indices from the root.
    Slot(Vec<usize>, usize),
}

impl Tree {
    pub fn new() -> Self {
        Self { root: None, mins: HashMap::new(), skipped: HashSet::new(), dpi: 96 }
    }

    /// Number of windows whose zone is smaller than allowed.
    pub fn violations(&self, area: Rect) -> usize {
        self.layout(area)
            .iter()
            .filter(|(h, r)| {
                let (mw, mh) = self.mins.get(h).copied().unwrap_or((0, 0));
                r.w < scaled(min_w(), self.dpi).max(mw) || r.h < scaled(min_h(), self.dpi).max(mh)
            })
            .count()
    }

    pub fn from_root(root: Node) -> Self {
        Self { root: Some(root), ..Self::new() }
    }

    pub fn root(&self) -> Option<&Node> {
        self.root.as_ref()
    }

    /// Same windows in the same zones with the same sizes.
    pub fn same_zones(&self, other: &Tree) -> bool {
        self.root == other.root
    }

    /// Takes over the zones of `other`, keeping what was measured for this monitor.
    pub fn take_zones(&mut self, other: Tree) {
        self.root = other.root;
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn main_columns(&self) -> Vec<&Node> {
        match &self.root {
            Some(Node::Container { orient: Orientation::Horizontal, children, .. }) => {
                children.iter().collect()
            }
            Some(other) => vec![other],
            None => Vec::new(),
        }
    }

    pub fn depth(&self) -> usize {
        fn node_depth(n: &Node) -> usize {
            match n {
                Node::Leaf(_) => 1,
                Node::Container { children, .. } => 1 + children.iter().map(node_depth).max().unwrap_or(0),
            }
        }
        self.root.as_ref().map(node_depth).unwrap_or(0)
    }

    pub fn leaves(&self) -> Vec<Hwnd> {
        let mut out = Vec::new();
        if let Some(n) = &self.root {
            collect(n, &mut out);
        }
        out
    }

    pub fn contains(&self, h: Hwnd) -> bool {
        self.leaves().contains(&h)
    }

    /// Adds the first two windows as full columns. The 3rd and 4th windows split these columns vertically.
    /// Only with the 5th window does a 3rd full column appear automatically.
    /// Existing columns are filled before new columns are created. Minimum violations break ties.
    pub fn add(&mut self, h: Hwnd, area: Rect, focused: Option<Hwnd>) -> bool {
        if self.contains(h) {
            return true;
        }
        if self.root.is_none() {
            self.root = Some(Node::Leaf(h));
            return true;
        }
        let base = self.violations(area);
        let leaves = self.leaves();
        let focus = focused.filter(|f| leaves.contains(f)).or_else(|| leaves.last().copied()).expect("tree is not empty");
        let (mut cands, has_slot) = self.auto_candidates(focus);
        let preferred_len = cands.len();
        // A leaf split is the final fallback after all preferred candidates have been considered.
        let mut order = leaves;
        order.sort_by_key(|l| *l != focus);
        if !has_slot {
            for t in order {
                for z in [DropZone::Right, DropZone::Bottom, DropZone::Left, DropZone::Top] {
                    cands.push(Cand::Around(t, z));
                }
            }
        }
        let mut best: Option<(usize, Tree)> = None;
        for (index, c) in cands.into_iter().enumerate() {
            let mut t = self.clone();
            t.apply_cand(h, c);
            let v = t.violations(area);
            if v == 0 || (index < preferred_len && v <= base) {
                *self = t;
                return true;
            }
            if best.as_ref().map(|(bv, _)| v < *bv).unwrap_or(true) {
                best = Some((v, t));
            }
        }
        if let Some((_, t)) = best {
            *self = t;
            return true;
        }
        false
    }

    fn auto_candidates(&self, focus: Hwnd) -> (Vec<Cand>, bool) {
        let Some(root) = self.root.as_ref() else { return (Vec::new(), false); };
        let mut result = Vec::new();

        // 1. Single leaf -> creates the first two columns (Horizontal split)
        if let Node::Leaf(l) = root {
            result.push(Cand::Around(*l, DropZone::Right));
            return (result, false);
        }

        let cols = self.main_columns();
        let col_count = cols.len();

        // 2. Check for open columns that have fewer than 2 leaves
        let mut open_cols: Vec<(usize, &Node)> = cols
            .iter()
            .enumerate()
            .filter(|(_, col)| self.leaves_of(col).len() < 2)
            .map(|(i, col)| (i, *col))
            .collect();

        if !open_cols.is_empty() {
            if let Some(pos) = open_cols.iter().position(|(_, col)| has(col, focus)) {
                let focused_col = open_cols.remove(pos);
                open_cols.insert(0, focused_col);
            }
            for (_, col) in &open_cols {
                let col_leaves = self.leaves_of(col);
                let target = col_leaves.iter().copied().find(|&l| l == focus).or_else(|| col_leaves.first().copied());
                if let Some(target) = target {
                    result.push(Cand::Around(target, DropZone::Bottom));
                }
            }
        }

        // 3. If all open columns have >= 2 leaves, and we have < MAX_ZONES columns:
        // create a new through column on the right!
        if col_count < MAX_ZONES && matches!(root, Node::Container { orient: Orientation::Horizontal, .. }) {
            result.push(Cand::Column(col_count));
        }

        // 4. Slots in existing containers
        fn slots(n: &Node, focus: Hwnd, path: &mut Vec<usize>, out: &mut Vec<Cand>) {
            if let Node::Container { children, .. } = n {
                if children.len() < MAX_ZONES {
                    let index = children.iter().position(|c| has(c, focus)).unwrap_or(children.len() - 1);
                    out.push(Cand::Slot(path.clone(), index + 1));
                }
                for (i, child) in children.iter().enumerate() {
                    path.push(i);
                    slots(child, focus, path, out);
                    path.pop();
                }
            }
        }
        let before_slots = result.len();
        slots(root, focus, &mut Vec::new(), &mut result);
        let has_slot = result.len() > before_slots;
        (result, has_slot)
    }

    fn apply_cand(&mut self, h: Hwnd, c: Cand) {
        match c {
            Cand::Around(t, z) => {
                if let Some(root) = self.root.take() {
                    self.root = Some(insert_node(root, t, h, z, true));
                }
            },
            Cand::Slot(path, i) => {
                let mut node = self.root.as_mut().expect("candidate requires a root");
                for index in path {
                    if let Node::Container { children, .. } = node {
                        node = &mut children[index];
                    } else {
                        unreachable!("candidate path must point to a container");
                    }
                }
                if let Node::Container { children, weights, auto, .. } = node {
                    let avg = weights.iter().sum::<f64>() / weights.len() as f64;
                    children.insert(i, Node::Leaf(h));
                    weights.insert(i, avg);
                    if *auto { *weights = equal(children.len()); }
                }
            }
            Cand::Column(i) => {
                match &mut self.root {
                    Some(Node::Container { orient: Orientation::Horizontal, children, weights, auto }) => {
                        let i = i.min(children.len());
                        let avg = weights.iter().sum::<f64>() / weights.len().max(1) as f64;
                        children.insert(i, Node::Leaf(h));
                        weights.insert(i, avg);
                        if *auto { *weights = equal(children.len()); }
                    }
                    Some(other) => {
                        let existing = other.clone();
                        *other = Node::Container {
                            orient: Orientation::Horizontal,
                            children: vec![existing, Node::Leaf(h)],
                            weights: equal(2),
                            auto: true,
                        };
                    }
                    None => {
                        self.root = Some(Node::Leaf(h));
                    }
                }
            }
        }
    }

    /// Makes minimum sizes fit by moving only the newest window; all others keep their relative
    /// order. Sizes already adapt in `layout`, so this is needed only when they cannot.
    pub fn reseat(&mut self, area: Rect, newest: Hwnd) -> bool {
        let before = self.violations(area);
        if before == 0 || !self.contains(newest) { return false; }
        let mut base = self.clone();
        base.remove(newest);
        let mut candidates = Vec::new();
        for side in [DropZone::Right, DropZone::Bottom] {
            let mut candidate = base.clone();
            candidate.insert_edge(newest, side);
            candidates.push(candidate);
        }
        for target in base.leaves().into_iter().rev() {
            for side in [DropZone::Right, DropZone::Bottom, DropZone::Left, DropZone::Top] {
                let mut candidate = base.clone();
                candidate.insert(newest, target, side);
                candidates.push(candidate);
            }
        }
        let mut best: Option<(usize, usize, Tree)> = None;
        for candidate in candidates {
            let violations = candidate.violations(area);
            let preserved = match (&self.root, &candidate.root) {
                (Some(original), Some(new)) => preserved_manual_subtrees(original, new),
                _ => 0,
            };
            if candidate.depth() <= MAX_DEPTH && violations < before && best.as_ref().is_none_or(|(n, p, _)| violations < *n || violations == *n && preserved > *p) {
                best = Some((violations, preserved, candidate));
            }
        }
        let Some((_, _, candidate)) = best else { return false };
        *self = candidate;
        true
    }

    /// Adds a window as a new full-length zone along one outer edge of the screen.
    pub fn insert_edge(&mut self, added: Hwnd, side: DropZone) {
        let orient = if matches!(side, DropZone::Left | DropZone::Right) { Orientation::Horizontal } else { Orientation::Vertical };
        let first = matches!(side, DropZone::Left | DropZone::Top);
        let Some(root) = self.root.take() else {
            self.root = Some(Node::Leaf(added));
            return;
        };
        self.root = Some(match root {
            Node::Container { orient: o, mut children, mut weights, auto } if o == orient && children.len() < MAX_ZONES => {
                let avg = weights.iter().sum::<f64>() / weights.len() as f64;
                let at = if first { 0 } else { children.len() };
                children.insert(at, Node::Leaf(added));
                weights.insert(at, avg);
                if auto { weights = equal(children.len()); }
                Node::Container { orient, children, weights, auto }
            }
            other => {
                let pair = if first { vec![Node::Leaf(added), other] } else { vec![other, Node::Leaf(added)] };
                Node::Container { orient, children: pair, weights: equal(2), auto: true }
            }
        });
    }

    /// Moves a window of this tree to an outer edge of the screen.
    pub fn move_edge(&mut self, dragged: Hwnd, side: DropZone) -> bool {
        if !self.contains(dragged) {
            return false;
        }
        self.remove(dragged);
        self.insert_edge(dragged, side);
        true
    }

    /// Complete layout after moving `dragged` next to `target` (None if that squeezes a window or exceeds depth).
    pub fn preview_layout(&self, area: Rect, dragged: Hwnd, target: Hwnd, zone: DropZone) -> Option<Vec<(Hwnd, Rect)>> {
        let mut c = self.clone();
        if !c.move_to(dragged, target, zone) || c.depth() > MAX_DEPTH || c.violations(area) > self.violations(area) {
            return None;
        }
        Some(c.layout(area))
    }

    /// Complete layout after inserting a foreign window next to `target`.
    pub fn preview_insert_layout(&self, area: Rect, added: Hwnd, target: Hwnd, zone: DropZone) -> Option<Vec<(Hwnd, Rect)>> {
        let mut c = self.clone();
        c.insert(added, target, zone);
        if c.depth() > MAX_DEPTH || c.violations(area) > self.violations(area) {
            return None;
        }
        Some(c.layout(area))
    }

    /// Complete layout after putting a window on an outer edge.
    pub fn preview_edge_layout(&self, area: Rect, added: Hwnd, side: DropZone) -> Option<Vec<(Hwnd, Rect)>> {
        let mut c = self.clone();
        if c.contains(added) {
            c.remove(added);
        }
        c.insert_edge(added, side);
        if c.depth() > MAX_DEPTH || c.violations(area) > self.violations(area) {
            return None;
        }
        Some(c.layout(area))
    }

    /// Removes a window; the freed space goes to its neighbours.
    pub fn remove(&mut self, h: Hwnd) -> bool {
        let Some(root) = self.root.take() else { return false };
        let before = self.leaves_of(&root).len();
        self.root = remove_node(root, h);
        let after = self.root.as_ref().map(|n| self.leaves_of(n).len()).unwrap_or(0);
        before != after
    }

    fn leaves_of(&self, n: &Node) -> Vec<Hwnd> {
        let mut v = Vec::new();
        collect(n, &mut v);
        v
    }

    pub fn swap(&mut self, a: Hwnd, b: Hwnd) -> bool {
        if a == b || !self.contains(a) || !self.contains(b) {
            return false;
        }
        if let Some(root) = &mut self.root {
            swap_ids(root, a, b);
        }
        true
    }

    /// Moves a window next to another one (or swaps them for the centre zone).
    pub fn move_to(&mut self, dragged: Hwnd, target: Hwnd, zone: DropZone) -> bool {
        if dragged == target || !self.contains(dragged) || !self.contains(target) {
            return false;
        }
        if zone == DropZone::Center {
            return self.swap(dragged, target);
        }
        self.remove(dragged);
        self.insert_around(target, dragged, zone);
        true
    }

    /// Inserts a window that is not part of this tree yet next to `target`.
    pub fn insert(&mut self, added: Hwnd, target: Hwnd, zone: DropZone) {
        if self.root.is_none() {
            self.root = Some(Node::Leaf(added));
        } else if self.contains(target) && !self.contains(added) {
            self.insert_around(target, added, zone);
        }
    }

    fn insert_around(&mut self, target: Hwnd, added: Hwnd, zone: DropZone) {
        if let Some(root) = self.root.take() {
            self.root = Some(insert_node(root, target, added, zone, false));
        }
    }

    /// Rectangle of every window.
    pub fn layout(&self, area: Rect) -> Vec<(Hwnd, Rect)> {
        let mut out = Vec::new();
        if let Some(n) = self.root.as_ref().and_then(|n| visible_node(n, &self.skipped)) {
            layout_node(&n, area, &mut out, &self.mins, self.dpi);
        }
        out
    }

    pub fn rect_of(&self, area: Rect, h: Hwnd) -> Option<Rect> {
        self.layout(area).into_iter().find(|(id, _)| *id == h).map(|(_, r)| r)
    }

    /// The exact rectangle the dragged window would get if it were dropped here.
    #[cfg(test)]
    pub fn preview(&self, area: Rect, dragged: Hwnd, target: Hwnd, zone: DropZone) -> Option<Rect> {
        let mut c = self.clone();
        if !c.move_to(dragged, target, zone) {
            return None;
        }
        if c.violations(area) > self.violations(area) {
            return None;
        }
        c.rect_of(area, dragged)
    }

    /// Moves the divider that forms the given edge of a window (or of the whole zone the window
    /// is part of) to a new coordinate. Returns false for outer edges without a divider.
    pub fn set_edge(&mut self, area: Rect, h: Hwnd, edge: Edge, coordinate: i32) -> bool {
        match &mut self.root {
            Some(root) => matches!(set_edge_node(root, area, h, edge, coordinate, &self.mins, &self.skipped, self.dpi), EdgeState::Done),
            None => false,
        }
    }

    /// Puts window `new` where window `old` is (used to exchange windows between monitors).
    pub fn replace(&mut self, old: Hwnd, new: Hwnd) -> bool {
        if !self.contains(old) || self.contains(new) { return false; }
        if let Some(root) = &mut self.root { swap_ids(root, old, new); }
        true
    }

    /// Makes all zones of every container equal again.
    pub fn equalize(&mut self) {
        if let Some(root) = &mut self.root {
            equalize_node(root);
        }
    }
}

/// Project the tree for layout while preserving the weights of every visible sibling.
fn visible_node(node: &Node, skipped: &HashSet<Hwnd>) -> Option<Node> {
    match node {
        Node::Leaf(h) => (!skipped.contains(h)).then_some(Node::Leaf(*h)),
        Node::Container { orient, children, weights, auto } => {
            let visible: Vec<_> = children.iter().zip(weights).filter_map(|(child, weight)| {
                visible_node(child, skipped).map(|child| (child, *weight))
            }).collect();
            let (mut children, weights): (Vec<_>, Vec<_>) = visible.into_iter().unzip();
            match children.len() {
                0 => None,
                1 => children.pop(),
                _ => Some(Node::Container { orient: *orient, children, weights, auto: *auto }),
            }
        }
    }
}

/// Which part of a window the cursor is over: the middle swaps, the outer band splits that side.
pub fn zone_at(r: Rect, x: i32, y: i32) -> DropZone {
    let fx = (x - r.x) as f64 / r.w as f64;
    let fy = (y - r.y) as f64 / r.h as f64;
    if fx > 0.28 && fx < 0.72 && fy > 0.28 && fy < 0.72 {
        return DropZone::Center;
    }
    let (dl, dr, dt, db) = (fx, 1.0 - fx, fy, 1.0 - fy);
    let m = dl.min(dr).min(dt).min(db);
    if m == dl {
        DropZone::Left
    } else if m == dr {
        DropZone::Right
    } else if m == dt {
        DropZone::Top
    } else {
        DropZone::Bottom
    }
}

/// Count unchanged manually sized subtrees to prefer preserving user decisions on ties.
fn preserved_manual_subtrees(original: &Node, candidate: &Node) -> usize {
    fn includes(root: &Node, wanted: &Node) -> bool {
        root == wanted || matches!(root, Node::Container { children, .. } if children.iter().any(|child| includes(child, wanted)))
    }
    match original {
        Node::Leaf(_) => 0,
        Node::Container { children, auto, .. } => {
            usize::from(!auto && includes(candidate, original))
                + children.iter().map(|child| preserved_manual_subtrees(child, candidate)).sum::<usize>()
        }
    }
}

fn has(n: &Node, h: Hwnd) -> bool {
    let mut v = Vec::new();
    collect(n, &mut v);
    v.contains(&h)
}

fn collect(n: &Node, out: &mut Vec<Hwnd>) {
    match n {
        Node::Leaf(h) => out.push(*h),
        Node::Container { children, .. } => children.iter().for_each(|c| collect(c, out)),
    }
}

fn equal(n: usize) -> Vec<f64> {
    vec![1.0; n]
}

/// Removes a leaf; containers with a single child dissolve, nested containers of the same
/// orientation merge into their parent when there is room.
fn remove_node(n: Node, h: Hwnd) -> Option<Node> {
    match n {
        Node::Leaf(id) if id == h => None,
        Node::Leaf(_) => Some(n),
        Node::Container { orient, children, weights, auto } => {
            let mut nc = Vec::new();
            let mut nw = Vec::new();
            for (c, w) in children.into_iter().zip(weights) {
                if let Some(c) = remove_node(c, h) {
                    nc.push(c);
                    nw.push(w);
                }
            }
            normalize(orient, nc, nw, auto)
        }
    }
}

fn normalize(orient: Orientation, children: Vec<Node>, mut weights: Vec<f64>, auto: bool) -> Option<Node> {
    match children.len() {
        0 => None,
        1 => children.into_iter().next(),
        _ => {
            if auto {
                weights = equal(children.len());
            }
            Some(Node::Container { orient, children, weights, auto })
        }
    }
}

fn insert_node(n: Node, target: Hwnd, added: Hwnd, zone: DropZone, automatic: bool) -> Node {
    let orient_needed = if matches!(zone, DropZone::Left | DropZone::Right) { Orientation::Horizontal } else { Orientation::Vertical };
    let added_first = matches!(zone, DropZone::Left | DropZone::Top);
    let pair = |t: Node, a: Node| if added_first { vec![a, t] } else { vec![t, a] };
    match n {
        Node::Leaf(id) if id == target => Node::Container { orient: orient_needed, children: pair(Node::Leaf(id), Node::Leaf(added)), weights: equal(2), auto: true },
        Node::Leaf(_) => n,
        Node::Container { orient, mut children, mut weights, auto } => {
            if let Some(i) = children.iter().position(|c| matches!(c, Node::Leaf(id) if *id == target)) {
                if automatic && orient == orient_needed && children.len() < MAX_ZONES {
                    // another zone next to the target (only used in automatic candidate placement)
                    let at = if added_first { i } else { i + 1 };
                    children.insert(at, Node::Leaf(added));
                    if auto {
                        weights = equal(children.len());
                        return Node::Container { orient, children, weights, auto };
                    }
                    let half = weights[i] / 2.0;
                    weights[i] = half;
                    weights.insert(at, half);
                    return Node::Container { orient, children, weights, auto: false };
                }
                // When dragging manually on a window edge (automatic == false), OR when splitting in a different orientation:
                // ALWAYS replace ONLY the target leaf with a nested split container!
                let t = children.remove(i);
                children.insert(i, Node::Container { orient: orient_needed, children: pair(t, Node::Leaf(added)), weights: equal(2), auto: true });
                return Node::Container { orient, children, weights, auto };
            }
            let children = children.into_iter().map(|c| insert_node(c, target, added, zone, automatic)).collect();
            Node::Container { orient, children, weights, auto }
        }
    }
}

fn swap_ids(n: &mut Node, a: Hwnd, b: Hwnd) {
    match n {
        Node::Leaf(id) => {
            if *id == a {
                *id = b;
            } else if *id == b {
                *id = a;
            }
        }
        Node::Container { children, .. } => children.iter_mut().for_each(|c| swap_ids(c, a, b)),
    }
}

fn equalize_node(n: &mut Node) {
    if let Node::Container { children, weights, auto, .. } = n {
        *weights = equal(children.len());
        *auto = true;
        children.iter_mut().for_each(equalize_node);
    }
}

type Mins = HashMap<Hwnd, (i32, i32)>;

/// Converts a length given for 100 % scaling into physical pixels of a monitor.
pub fn scaled(px: i32, dpi: u32) -> i32 {
    if dpi == 0 { return px; }
    ((i64::from(px) * i64::from(dpi) + 48) / 96) as i32
}

fn leaf_min(mins: &Mins, h: Hwnd, dpi: u32) -> (i32, i32) {
    let (mw, mh) = mins.get(&h).copied().unwrap_or((0, 0));
    (scaled(min_w(), dpi).max(mw), scaled(min_h(), dpi).max(mh))
}

/// Smallest (width, height) a node needs so that no window inside is squeezed below its minimum.
fn min_size(n: &Node, mins: &Mins, dpi: u32) -> (i32, i32) {
    match n {
        Node::Leaf(h) => leaf_min(mins, *h, dpi),
        Node::Container { orient, children, .. } => {
            let ms: Vec<(i32, i32)> = children.iter().map(|c| min_size(c, mins, dpi)).collect();
            match orient {
                Orientation::Horizontal => (ms.iter().fold(0_i32, |sum, m| sum.saturating_add(m.0)), ms.iter().map(|m| m.1).max().unwrap_or(0)),
                Orientation::Vertical => (ms.iter().map(|m| m.0).max().unwrap_or(0), ms.iter().fold(0_i32, |sum, m| sum.saturating_add(m.1))),
            }
        }
    }
}

/// Shares `total` between zones by weight, but never below a zone's minimum: zones that need
/// more get exactly what they need, the others share the rest. If even the minimums do not fit,
/// everybody is scaled down evenly.
fn distribute(weights: &[f64], mins: &[i32], total: i32) -> Vec<f64> {
    let n = weights.len();
    let msum: i64 = mins.iter().map(|&m| i64::from(m)).sum();
    if msum >= i64::from(total) {
        return mins.iter().map(|m| total as f64 * *m as f64 / msum.max(1) as f64).collect();
    }
    let mut fixed = vec![false; n];
    loop {
        let fixed_sum: f64 = (0..n).filter(|i| fixed[*i]).map(|i| mins[i] as f64).sum();
        let free = total as f64 - fixed_sum;
        let wsum: f64 = (0..n).filter(|i| !fixed[*i]).map(|i| weights[i]).sum();
        let mut changed = false;
        for i in 0..n {
            if !fixed[i] && free * weights[i] / wsum < mins[i] as f64 {
                fixed[i] = true;
                changed = true;
            }
        }
        if !changed {
            return (0..n).map(|i| if fixed[i] { mins[i] as f64 } else { free * weights[i] / wsum }).collect();
        }
    }
}

/// Pixel size of every zone along the container's axis; the last zone takes the rounding rest.
fn zone_sizes(weights: &[f64], mins: &[i32], total: i32) -> Vec<i32> {
    let f = distribute(weights, mins, total);
    let mut sizes = Vec::with_capacity(f.len());
    let mut used = 0;
    let mut acc = 0.0;
    for (i, w) in f.iter().enumerate() {
        acc += w;
        let end = if i + 1 == f.len() { total } else { acc.round() as i32 };
        sizes.push(end - used);
        used = end;
    }
    sizes
}

fn child_rects(orient: Orientation, children: &[Node], weights: &[f64], r: Rect, mins: &Mins, dpi: u32) -> Vec<Rect> {
    let total = if orient == Orientation::Horizontal { r.w } else { r.h };
    let axis_mins: Vec<i32> = children.iter().map(|c| { let m = min_size(c, mins, dpi); if orient == Orientation::Horizontal { m.0 } else { m.1 } }).collect();
    let mut pos = 0;
    zone_sizes(weights, &axis_mins, total)
        .into_iter()
        .map(|s| {
            let cr = if orient == Orientation::Horizontal { Rect::new(r.x + pos, r.y, s, r.h) } else { Rect::new(r.x, r.y + pos, r.w, s) };
            pos += s;
            cr
        })
        .collect()
}

fn layout_node(n: &Node, r: Rect, out: &mut Vec<(Hwnd, Rect)>, mins: &Mins, dpi: u32) {
    match n {
        Node::Leaf(h) => out.push((*h, r)),
        Node::Container { orient, children, weights, .. } => {
            for (c, cr) in children.iter().zip(child_rects(*orient, children, weights, r, mins, dpi)) {
                layout_node(c, cr, out, mins, dpi);
            }
        }
    }
}

#[derive(PartialEq, Eq)]
enum EdgeState {
    NotHere,
    Pending,
    Done,
}

#[allow(clippy::too_many_arguments)] // recursion state of one divider move
fn set_edge_node(n: &mut Node, r: Rect, h: Hwnd, edge: Edge, coord: i32, mins: &Mins, skipped: &HashSet<Hwnd>, dpi: u32) -> EdgeState {
    match n {
        Node::Leaf(id) => {
            if *id == h { EdgeState::Pending } else { EdgeState::NotHere }
        }
        Node::Container { orient, children, weights, auto } => {
            let (indices, visible): (Vec<_>, Vec<_>) = children.iter().enumerate()
                .filter_map(|(i, child)| visible_node(child, skipped).map(|child| (i, child)))
                .unzip();
            let visible_weights: Vec<_> = indices.iter().map(|&i| weights[i]).collect();
            let rects = child_rects(*orient, &visible, &visible_weights, r, mins, dpi);
            for (i, &child) in indices.iter().enumerate() {
                match set_edge_node(&mut children[child], rects[i], h, edge, coord, mins, skipped, dpi) {
                    EdgeState::NotHere => continue,
                    EdgeState::Done => return EdgeState::Done,
                    EdgeState::Pending => {
                        let horizontal_edge = matches!(edge, Edge::Left | Edge::Right);
                        if (*orient == Orientation::Horizontal) != horizontal_edge {
                            return EdgeState::Pending;
                        }
                        // divider between zone `d` and `d + 1`
                        let d = match edge {
                            Edge::Right | Edge::Bottom if i + 1 < visible.len() => i,
                            Edge::Left | Edge::Top if i > 0 => i - 1,
                            _ => return EdgeState::Pending,
                        };
                        let start = if horizontal_edge { rects[d].x } else { rects[d].y };
                        let pair = if horizontal_edge { rects[d].w + rects[d + 1].w } else { rects[d].h + rects[d + 1].h };
                        let axis_min = |child: &Node| {
                            let (w, h) = min_size(child, mins, dpi);
                            if horizontal_edge { w } else { h }
                        };
                        let left_min = axis_min(&visible[d]);
                        let right_min = axis_min(&visible[d + 1]);
                        let left = if i64::from(left_min) + i64::from(right_min) <= i64::from(pair) {
                            (i64::from(coord) - i64::from(start)).clamp(i64::from(left_min), i64::from(pair - right_min)) as i32
                        } else {
                            // The pair is already too small; retain its current split.
                            if horizontal_edge { rects[d].w } else { rects[d].h }
                        };
                        let mut px: Vec<f64> = rects.iter().map(|rc| (if horizontal_edge { rc.w as f64 } else { rc.h as f64 }).max(f64::EPSILON)).collect();
                        px[d] = (left as f64).max(f64::EPSILON);
                        px[d + 1] = ((pair - left) as f64).max(f64::EPSILON);
                        // Keep the total visible weight unchanged so minimized zones retain their share.
                        let scale = visible_weights.iter().sum::<f64>() / px.iter().sum::<f64>();
                        for (&child, size) in indices.iter().zip(px) {
                            weights[child] = size * scale;
                        }
                        *auto = false;
                        return EdgeState::Done;
                    }
                }
            }
            EdgeState::NotHere
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0, 0, 1920, 1080);

    fn rect(t: &Tree, h: Hwnd) -> Rect {
        t.rect_of(SCREEN, h).unwrap_or_else(|| panic!("window {h} not in tree"))
    }

    /// Opens windows one after another; every new window is added next to the previous one.
    fn tree_of(ids: &[Hwnd]) -> Tree {
        let mut t = Tree::new();
        let mut last = None;
        for &i in ids {
            t.add(i, SCREEN, last);
            last = Some(i);
        }
        t
    }

    fn three_column_tree() -> Tree {
        let mut t = tree_of(&[1, 2]);
        t.insert_edge(3, DropZone::Right);
        t
    }

    fn assert_invariants(t: &Tree, area: Rect) {
        fn check_node(node: &Node) {
            if let Node::Container { children, weights, .. } = node {
                assert!((2..=MAX_ZONES).contains(&children.len()));
                assert_eq!(children.len(), weights.len());
                assert!(weights.iter().all(|w| w.is_finite() && *w > 0.0));
                children.iter().for_each(check_node);
            }
        }
        if let Some(root) = &t.root { check_node(root); }
        let leaves = t.leaves();
        let unique: std::collections::HashSet<_> = leaves.iter().collect();
        assert_eq!(unique.len(), leaves.len());
        let layout = t.layout(area);
        assert_eq!(layout.len(), leaves.len());
        for (i, (_, a)) in layout.iter().enumerate() {
            assert!(a.w >= 0 && a.h >= 0);
            assert!(a.x >= area.x && a.y >= area.y && a.right() <= area.right() && a.bottom() <= area.bottom());
            for (_, b) in layout.iter().skip(i + 1) {
                assert!(a.w == 0 || a.h == 0 || b.w == 0 || b.h == 0 || a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y);
            }
        }
        assert_eq!(layout.iter().map(|(_, r)| i64::from(r.w) * i64::from(r.h)).sum::<i64>(),
                   i64::from(area.w) * i64::from(area.h));
    }

    #[test]
    fn normalization_keeps_original_remaining_child_count() {
        let mut t = tree_of(&[1, 2, 3, 4]);
        t.insert(5, 1, DropZone::Right);
        t.insert(6, 2, DropZone::Right);
        t.insert(7, 3, DropZone::Right);
        assert!(t.remove(4));
        assert_invariants(&t, SCREEN);
        assert_eq!(t.leaves(), vec![1, 5, 2, 6, 3, 7]);
    }

    #[test]
    fn deterministic_mutations_preserve_tree_and_layout_invariants() {
        let mut counts = [0; 5];
        for seed in 1..=12_u32 {
            let mut state = seed;
            let mut random = || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as usize
            };
            let mut t = tree_of(&[1]);
            let mut next = 2;
            let area = match seed % 3 {
                0 => Rect::new(-800, -600, 320, 200),
                1 => Rect::new(-800, -600, 16000, 12000),
                _ => Rect::new(0, 0, 640, 360),
            };
            for _ in 0..300 {
                let leaves = t.leaves();
                if leaves.is_empty() { t.add(next, area, None); next += 1; continue; }
                let target = leaves[random() % leaves.len()];
                t.mins.insert(target, ((random() % 900) as i32, (random() % 600) as i32));
                let zones = [DropZone::Left, DropZone::Right, DropZone::Top, DropZone::Bottom];
                let operation = if leaves.len() >= 24 { 1 } else { random() % 5 };
                counts[operation] += 1;
                match operation {
                    0 => { assert!(t.add(next, area, Some(target))); next += 1; }
                    1 => { assert!(t.remove(target)); }
                    2 => { t.swap(target, leaves[random() % leaves.len()]); }
                    3 => { t.insert(next, target, zones[random() % zones.len()]); next += 1; }
                    _ => {
                        let edges = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
                        let edge = edges[random() % edges.len()];
                        let coord = if matches!(edge, Edge::Left | Edge::Right) { area.x + (random() % area.w as usize) as i32 }
                            else { area.y + (random() % area.h as usize) as i32 };
                        t.set_edge(area, target, edge, coord);
                    }
                }
                if !t.is_empty() { assert_invariants(&t, area); }
            }
        }
        assert!(counts.iter().all(|&count| count > 0));
    }

    #[test]
    fn configured_minima_are_isolated_between_test_threads() {
        let first = std::thread::spawn(|| {
            set_min_zone(120, 90);
            (min_w(), min_h())
        });
        let second = std::thread::spawn(|| {
            assert_eq!((min_w(), min_h()), (260, 160));
            set_min_zone(400, 300);
            (min_w(), min_h())
        });
        assert_eq!(first.join().unwrap(), (120, 90));
        assert_eq!(second.join().unwrap(), (400, 300));
    }

    #[test]
    fn divider_respects_adjacent_minimum_without_moving_other_zones() {
        let mut t = three_column_tree();
        t.mins.insert(2, (500, 0));
        assert!(t.set_edge(SCREEN, 1, Edge::Right, 1200));
        assert_eq!([rect(&t, 1).w, rect(&t, 2).w, rect(&t, 3).w], [780, 500, 640]);
    }

    #[test]
    fn divider_respects_minimum_of_adjacent_subtree() {
        let mut t = three_column_tree();
        t.insert(4, 2, DropZone::Bottom);
        t.mins.insert(4, (500, 0));
        assert!(t.set_edge(SCREEN, 1, Edge::Right, 1200));
        assert_eq!([rect(&t, 1).w, rect(&t, 2).w, rect(&t, 3).w], [780, 500, 640]);
        assert_eq!(rect(&t, 4).w, 500);
    }

    #[test]
    fn automatic_placement_uses_existing_slots_before_deeper_splits() {
        let area = Rect::new(0, 0, 4000, 4000);
        let mut t = Tree::new();
        for id in 1..=9 { assert!(t.add(id, area, Some(id - 1))); }
        fn depth(n: &Node) -> usize {
            match n {
                Node::Leaf(_) => 0,
                Node::Container { children, .. } => 1 + children.iter().map(depth).max().unwrap(),
            }
        }
        assert_eq!(depth(t.root.as_ref().unwrap()), 2);
        assert_invariants(&t, area);
    }

    #[test]
    fn full_containers_choose_the_least_violating_leaf_split() {
        // Every existing container is full, so only final-resort leaf splits remain.
        for seed in 1..=80 {
            let mut t = Tree {
                root: Some(Node::Container {
                    orient: Orientation::Horizontal,
                    children: (0..4).map(|column| Node::Container {
                        orient: Orientation::Vertical, children: (1..=4).map(|row| Node::Leaf(column * 4 + row)).collect(),
                        weights: equal(4), auto: true,
                    }).collect(),
                    weights: equal(4), auto: true,
                }),
                mins: HashMap::new(),
                skipped: HashSet::new(),
                dpi: 96,
            };
            for id in 1..=17 { t.mins.insert(id, (260 + (seed * id as i32 * 137) % 1000, 160 + (seed * id as i32 * 91) % 500)); }
            let best = (1..=16).flat_map(|id| [DropZone::Right, DropZone::Bottom, DropZone::Left, DropZone::Top].map(|zone| (id, zone)))
                .map(|(id, zone)| {
                    let mut candidate = t.clone();
                    candidate.apply_cand(17, Cand::Around(id, zone));
                    candidate.violations(SCREEN)
                }).min().unwrap();
            assert!(t.add(17, SCREEN, Some(16)));
            assert_eq!(t.violations(SCREEN), best, "seed {seed}");
        }
    }

    #[test]
    fn automatic_placement_uses_slot_even_when_children_are_containers() {
        let pair = |a, b| Node::Container {
            orient: Orientation::Horizontal, children: vec![Node::Leaf(a), Node::Leaf(b)],
            weights: equal(2), auto: true,
        };
        let mut t = Tree {
            root: Some(Node::Container {
                orient: Orientation::Vertical, children: vec![pair(1, 2), pair(3, 4)],
                weights: equal(2), auto: true,
            }),
            mins: HashMap::new(),
            skipped: HashSet::new(),
            dpi: 96,
        };
        t.mins.insert(5, (3000, 3000));
        assert!(t.add(5, SCREEN, Some(4)));
        match t.root.as_ref().unwrap() {
            Node::Container { children, .. } => {
                assert_eq!(children.len(), 3);
                assert!(matches!(children[2], Node::Leaf(5)));
            }
            _ => panic!("expected root container"),
        }
    }

    #[test]
    fn manual_insert_splits_target_and_preserves_siblings() {
        let mut t = tree_of(&[1, 2]);
        t.insert(3, 1, DropZone::Right);
        assert_eq!([rect(&t, 1).w, rect(&t, 3).w, rect(&t, 2).w], [480, 480, 960]);
    }

    #[test]
    fn reseat_moves_only_the_newest_window() {
        let mut t = three_column_tree();
        for id in 1..=2 { t.mins.insert(id, (900, 300)); }
        assert!(t.violations(SCREEN) > 0);
        assert!(t.reseat(SCREEN, 3));
        assert_eq!(t.violations(SCREEN), 0);
        assert!(rect(&t, 1).x < rect(&t, 2).x, "the old windows stay side by side");
        let mut leaves = t.leaves();
        leaves.sort();
        assert_eq!(leaves, vec![1, 2, 3]);
    }

    #[test]
    fn reseat_keeps_unaffected_manual_subtree_weights() {
        let mut t = three_column_tree();
        t.insert(4, 1, DropZone::Bottom);
        assert!(t.set_edge(SCREEN, 1, Edge::Bottom, 400));
        let before_ratio = rect(&t, 1).h as f64 / rect(&t, 4).h as f64;
        t.mins.insert(2, (1500, 300));
        assert!(t.violations(SCREEN) > 0);
        assert!(t.reseat(SCREEN, 3));
        assert_eq!(t.violations(SCREEN), 0);
        let after_ratio = rect(&t, 1).h as f64 / rect(&t, 4).h as f64;
        assert!((before_ratio - after_ratio).abs() < 0.01);
    }

    #[test]
    fn reseat_keeps_original_layout_without_strict_improvement() {
        let mut t = three_column_tree();
        for id in 1..=3 { t.mins.insert(id, (3000, 2000)); }
        let original = t.layout(SCREEN);
        assert!(!t.reseat(SCREEN, 3));
        assert_eq!(t.layout(SCREEN), original);
    }

    #[test]
    fn extreme_learned_minima_do_not_overflow_nested_layouts() {
        let mut t = tree_of(&[1, 2, 3, 4]);
        t.insert(5, 1, DropZone::Right);
        t.insert(6, 2, DropZone::Bottom);
        for id in 1..=6 { t.mins.insert(id, (i32::MAX, i32::MAX)); }
        assert_invariants(&t, SCREEN);
        assert!(t.set_edge(SCREEN, 1, Edge::Right, i32::MAX));
        assert_invariants(&t, SCREEN);
    }

    #[test]
    fn single_window_fills_the_screen() {
        assert_eq!(rect(&tree_of(&[1]), 1), SCREEN);
    }

    #[test]
    fn two_windows_share_the_screen_in_halves() {
        let t = tree_of(&[1, 2]);
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 1080));
        assert_eq!(rect(&t, 2), Rect::new(960, 0, 960, 1080));
    }

    #[test]
    fn three_windows_split_one_column_vertically() {
        let t = tree_of(&[1, 2, 3]);
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 1080));
        assert_eq!(rect(&t, 2), Rect::new(960, 0, 960, 540));
        assert_eq!(rect(&t, 3), Rect::new(960, 540, 960, 540));
    }

    #[test]
    fn four_windows_become_two_by_two_grid() {
        let t = tree_of(&[1, 2, 3, 4]);
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 540));
        assert_eq!(rect(&t, 4), Rect::new(0, 540, 960, 540));
        assert_eq!(rect(&t, 2), Rect::new(960, 0, 960, 540));
        assert_eq!(rect(&t, 3), Rect::new(960, 540, 960, 540));
    }

    #[test]
    fn fifth_window_creates_third_full_column() {
        let t = tree_of(&[1, 2, 3, 4, 5]);
        assert_eq!(rect(&t, 5), Rect::new(1280, 0, 640, 1080));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 640, 540));
        assert_eq!(rect(&t, 4), Rect::new(0, 540, 640, 540));
        assert_eq!(rect(&t, 2), Rect::new(640, 0, 640, 540));
        assert_eq!(rect(&t, 3), Rect::new(640, 540, 640, 540));
    }

    #[test]
    fn sixth_window_splits_the_third_column() {
        let t = tree_of(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(rect(&t, 5), Rect::new(1280, 0, 640, 540));
        assert_eq!(rect(&t, 6), Rect::new(1280, 540, 640, 540));
    }

    #[test]
    fn seventh_and_eighth_windows_create_and_split_fourth_column() {
        let t7 = tree_of(&[1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(rect(&t7, 7), Rect::new(1440, 0, 480, 1080));
        let t8 = tree_of(&[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(rect(&t8, 7), Rect::new(1440, 0, 480, 540));
        assert_eq!(rect(&t8, 8), Rect::new(1440, 540, 480, 540));
    }

    #[test]
    fn manual_third_column_takes_precedence_over_automatic() {
        let mut t = tree_of(&[1, 2]);
        t.insert_edge(3, DropZone::Right);
        assert_eq!(t.main_columns().len(), 3);
        assert!(t.add(4, SCREEN, Some(3)));
        assert_eq!(t.main_columns().len(), 3);
        assert_eq!(rect(&t, 3), Rect::new(1280, 0, 640, 540));
        assert_eq!(rect(&t, 4), Rect::new(1280, 540, 640, 540));
    }

    #[test]
    fn dropping_on_window_edge_splits_only_that_window_nested() {
        let mut t = tree_of(&[1, 2]);
        t.insert(3, 1, DropZone::Right);
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 480, 1080));
        assert_eq!(rect(&t, 3), Rect::new(480, 0, 480, 1080));
        assert_eq!(rect(&t, 2), Rect::new(960, 0, 960, 1080));
    }

    #[test]
    fn nested_splits_inside_already_split_zones() {
        let mut t = tree_of(&[1, 2, 3]);
        t.insert(4, 2, DropZone::Right);
        assert_eq!(rect(&t, 2), Rect::new(960, 0, 480, 540));
        assert_eq!(rect(&t, 4), Rect::new(1440, 0, 480, 540));
        assert_eq!(rect(&t, 3), Rect::new(960, 540, 960, 540));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 1080));
    }

    #[test]
    fn dropping_on_the_outer_edge_creates_a_full_length_zone() {
        let mut t = tree_of(&[1, 2, 3, 4]);
        assert!(t.move_edge(4, DropZone::Bottom));
        let r = rect(&t, 4);
        assert_eq!((r.x, r.w, r.bottom()), (0, 1920, 1080), "full width strip along the bottom");
    }

    #[test]
    fn a_window_that_fits_nowhere_is_still_tiled_at_the_least_bad_spot() {
        let mut t = tree_of(&[1, 2, 3, 4, 5, 6, 7, 8]);
        t.mins.insert(9, (1000, 0));
        assert!(t.add(9, SCREEN, Some(8)));
        assert_eq!(t.leaves().len(), 9);
        assert!(t.violations(SCREEN) <= 2, "the squeeze stays small");
    }

    #[test]
    fn a_wide_window_finds_a_zone_that_is_big_enough() {
        let mut t = tree_of(&[1, 2]);
        t.mins.insert(3, (700, 0));
        assert!(t.add(3, SCREEN, Some(2)));
        assert!(rect(&t, 3).w >= 700 || t.violations(SCREEN) == 0);
        assert_eq!(t.violations(SCREEN), 0);
    }

    #[test]
    fn a_zone_never_holds_more_than_four_windows() {
        let t = tree_of(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        fn max_children(n: &Node) -> usize {
            match n {
                Node::Leaf(_) => 0,
                Node::Container { children, .. } => children.len().max(children.iter().map(max_children).max().unwrap_or(0)),
            }
        }
        assert!(max_children(t.root.as_ref().unwrap()) <= MAX_ZONES);
        assert_eq!(t.leaves().len(), 9);
    }

    #[test]
    fn closing_a_window_gives_the_space_to_its_neighbours() {
        let mut t = three_column_tree();
        assert!(t.remove(2));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 1080));
        assert_eq!(rect(&t, 3), Rect::new(960, 0, 960, 1080));
        assert!(!t.remove(2));
    }

    #[test]
    fn closing_the_second_window_of_a_nested_zone_lets_the_first_fill_it() {
        let mut t = tree_of(&[1, 2, 3]);
        assert!(t.remove(3));
        assert_eq!(rect(&t, 2), Rect::new(960, 0, 960, 1080));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 1080));
    }

    #[test]
    fn closing_the_last_window_empties_the_tree() {
        let mut t = tree_of(&[1]);
        assert!(t.remove(1));
        assert!(t.is_empty());
    }

    #[test]
    fn dropping_on_the_bottom_edge_of_a_window_splits_only_that_window() {
        let mut t = tree_of(&[1, 2]);
        assert!(t.move_to(1, 2, DropZone::Bottom));
        assert_eq!(rect(&t, 2), Rect::new(0, 0, 1920, 540));
        assert_eq!(rect(&t, 1), Rect::new(0, 540, 1920, 540));
    }

    #[test]
    fn dropping_in_the_centre_swaps_two_windows() {
        let mut t = tree_of(&[1, 2, 3]);
        let (r1, r3) = (rect(&t, 1), rect(&t, 3));
        assert!(t.move_to(1, 3, DropZone::Center));
        assert_eq!(rect(&t, 1), r3);
        assert_eq!(rect(&t, 3), r1);
    }

    #[test]
    fn preview_matches_the_real_result_exactly() {
        let t = tree_of(&[1, 2, 3, 4]);
        let mut compared = 0;
        for target in [1, 2, 3] {
            for zone in [DropZone::Left, DropZone::Right, DropZone::Top, DropZone::Bottom, DropZone::Center] {
                let Some(predicted) = t.preview_layout(SCREEN, 4, target, zone) else { continue };
                let mut real = t.clone();
                real.move_to(4, target, zone);
                assert_eq!(predicted, real.layout(SCREEN), "target {target} zone {zone:?}");
                assert_eq!(t.preview(SCREEN, 4, target, zone), real.rect_of(SCREEN, 4));
                compared += 1;
            }
        }
        assert!(compared >= 5, "only {compared} previews compared");
    }

    #[test]
    fn minimized_leaves_free_space_without_losing_manual_weights() {
        let mut tree = tree_of(&[1, 2]);
        assert!(tree.set_edge(SCREEN, 1, Edge::Right, 700));
        tree.skipped.extend([1, 2]);
        assert!(tree.layout(SCREEN).is_empty());
        assert!(tree.add(3, SCREEN, Some(1)));
        assert_eq!(tree.layout(SCREEN), vec![(3, SCREEN)]);
        tree.skipped.remove(&1);
        let leaves = tree.leaves();
        assert!(leaves.contains(&1) && leaves.contains(&3));
    }

    #[test]
    fn resizing_moves_the_visible_divider_and_preserves_the_minimized_zone_share() {
        let mut tree = three_column_tree();
        tree.skipped.insert(2);
        assert!(tree.set_edge(SCREEN, 1, Edge::Right, 1200));
        assert_eq!(rect(&tree, 1).right(), 1200);
        assert_eq!(rect(&tree, 3).x, 1200);

        tree.skipped.clear();
        assert_eq!([rect(&tree, 1).w, rect(&tree, 2).w, rect(&tree, 3).w], [800, 640, 480]);
    }

    #[test]
    fn invalid_moves_do_nothing() {
        let mut t = tree_of(&[1, 2]);
        assert!(!t.move_to(1, 1, DropZone::Left));
        assert!(!t.move_to(1, 99, DropZone::Left));
        assert!(!t.move_to(99, 1, DropZone::Left));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 960, 1080));
    }

    #[test]
    fn zones_follow_the_cursor_position() {
        let r = Rect::new(0, 0, 1000, 1000);
        assert_eq!(zone_at(r, 500, 500), DropZone::Center);
        assert_eq!(zone_at(r, 20, 500), DropZone::Left);
        assert_eq!(zone_at(r, 980, 500), DropZone::Right);
        assert_eq!(zone_at(r, 500, 20), DropZone::Top);
        assert_eq!(zone_at(r, 500, 980), DropZone::Bottom);
    }

    #[test]
    fn dragging_a_divider_resizes_the_two_neighbouring_zones() {
        let mut t = three_column_tree();
        assert!(t.set_edge(SCREEN, 1, Edge::Right, 400));
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 400, 1080));
        assert_eq!(rect(&t, 2), Rect::new(400, 0, 880, 1080));
        assert_eq!(rect(&t, 3), Rect::new(1280, 0, 640, 1080), "the third zone keeps its size");
    }

    #[test]
    fn the_left_edge_of_a_window_moves_the_divider_to_its_left_neighbour() {
        let mut t = three_column_tree();
        assert!(t.set_edge(SCREEN, 3, Edge::Left, 1000));
        assert_eq!(rect(&t, 2), Rect::new(640, 0, 360, 1080));
        assert_eq!(rect(&t, 3), Rect::new(1000, 0, 920, 1080));
    }

    #[test]
    fn outer_edges_have_no_divider() {
        let mut t = tree_of(&[1, 2]);
        assert!(!t.set_edge(SCREEN, 1, Edge::Left, 100));
        assert!(!t.set_edge(SCREEN, 2, Edge::Right, 1800));
        assert!(!t.set_edge(SCREEN, 1, Edge::Top, 100));
    }

    #[test]
    fn dragging_the_divider_of_a_whole_zone_moves_it_for_all_windows_in_it() {
        let mut t = three_column_tree();
        t.insert(4, 3, DropZone::Bottom);
        t.insert(5, 4, DropZone::Bottom);
        assert!(t.set_edge(SCREEN, 4, Edge::Left, 1250));
        for id in [3, 4, 5] {
            assert_eq!(rect(&t, id).x, 1250);
            assert_eq!(rect(&t, id).w, 670);
        }
        assert_eq!(rect(&t, 2), Rect::new(640, 0, 610, 1080));
    }

    #[test]
    fn inner_dividers_only_move_inside_their_own_zone() {
        let mut t = three_column_tree();
        t.insert(4, 3, DropZone::Bottom);
        t.insert(5, 4, DropZone::Bottom);
        assert!(t.set_edge(SCREEN, 3, Edge::Bottom, 200));
        assert_eq!(rect(&t, 3).h, 200);
        assert_eq!(rect(&t, 4).y, 200);
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 640, 1080));
    }

    #[test]
    fn custom_sizes_are_kept_proportionally_when_a_window_is_added() {
        let mut t = three_column_tree();
        t.set_edge(SCREEN, 1, Edge::Right, 600);
        t.insert_edge(4, DropZone::Right);
        assert_eq!(rect(&t, 1), Rect::new(0, 0, 450, 1080));
    }

    #[test]
    fn equalize_resets_all_zone_sizes() {
        let mut t = three_column_tree();
        t.set_edge(SCREEN, 1, Edge::Right, 300);
        t.equalize();
        assert_eq!(rect(&t, 1).w, 640);
        assert_eq!(rect(&t, 2).w, 640);
    }

    #[test]
    fn adding_the_same_window_twice_is_ignored() {
        let mut t = tree_of(&[1, 2]);
        t.add(2, SCREEN, None);
        assert_eq!(t.leaves().len(), 2);
    }

    #[test]
    fn a_wide_window_gets_the_width_it_needs_and_the_others_share_the_rest() {
        let mut t = three_column_tree();
        t.insert_edge(4, DropZone::Right);
        t.mins.insert(2, (802, 0));
        let r2 = rect(&t, 2);
        assert_eq!(r2.w, 802);
        let others: Vec<i32> = [1, 3, 4].iter().map(|id| rect(&t, *id).w).collect();
        assert_eq!(others.iter().sum::<i32>() + 802, 1920);
        assert!(others.iter().all(|w| (w - 372).abs() <= 1), "the others shrink evenly: {others:?}");
        assert_eq!(t.violations(SCREEN), 0);
    }

    #[test]
    fn a_tall_window_gets_its_height_inside_a_stack() {
        let mut t = tree_of(&[1, 2, 3]);
        t.mins.insert(3, (0, 700));
        assert_eq!(rect(&t, 3).h, 700);
        assert_eq!(rect(&t, 2).h, 380);
    }

    #[test]
    fn previews_show_the_whole_resulting_layout() {
        let t = tree_of(&[1, 2, 3, 4]);
        let l = t.preview_layout(SCREEN, 4, 1, DropZone::Right).unwrap();
        assert_eq!(l.len(), 4);
    }

    #[test]
    fn growing_a_zone_stops_exactly_where_the_neighbour_cannot_shrink_any_more() {
        let mut t = three_column_tree();
        t.mins.insert(2, (500, 0));
        assert!(t.set_edge(SCREEN, 1, Edge::Right, 1200));
        assert_eq!(rect(&t, 2).w, 500, "2 keeps its minimum");
        assert_eq!(rect(&t, 1).right(), rect(&t, 2).x, "no overlap, no gap");
        assert_eq!(t.violations(SCREEN), 0);
        let total: i32 = [1, 2, 3].iter().map(|i| rect(&t, *i).w).sum();
        assert_eq!(total, 1920);
    }

    #[test]
    fn every_window_can_be_resized_in_both_directions_without_overlap() {
        let mut t = three_column_tree();
        t.insert(4, 2, DropZone::Bottom);
        t.insert(5, 3, DropZone::Bottom);
        for (h, edge, coord) in [(1, Edge::Right, 300), (2, Edge::Right, 800), (3, Edge::Left, 900), (2, Edge::Bottom, 300), (5, Edge::Top, 700)] {
            t.set_edge(SCREEN, h, edge, coord);
            let l = t.layout(SCREEN);
            for (i, (a, ra)) in l.iter().enumerate() {
                for (b, rb) in l.iter().skip(i + 1) {
                    let w = ra.right().min(rb.right()) - ra.x.max(rb.x);
                    let hh = ra.bottom().min(rb.bottom()) - ra.y.max(rb.y);
                    assert!(w <= 0 || hh <= 0, "{a} and {b} overlap after resizing {h}");
                }
            }
            assert_eq!(l.iter().map(|(_, r)| r.w as i64 * r.h as i64).sum::<i64>(), 1920 * 1080, "no gaps either");
        }
    }

    #[test]
    fn the_smallest_zone_can_be_configured() {
        set_min_zone(120, 90);
        let mut t = tree_of(&[1, 2]);
        t.set_edge(SCREEN, 1, Edge::Right, 130);
        assert_eq!(rect(&t, 1).w, 130);
        set_min_zone(260, 160);
    }
}

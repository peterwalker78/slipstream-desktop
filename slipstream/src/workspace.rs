//! The workspaces: as many as the settings list, each with an id the list is followed by and a
//! name or none. Each keeps its own tiling layout and gravity weights, and remembers which
//! window had focus, so coming back to a workspace puts you where you left off.
//!
//! Which workspace is being looked at is not kept here: with more than one screen there is one
//! answer per screen, and `screen.rs` holds them. A workspace doesn't know or care where it is
//! drawn, which is what lets a screen go out without a single window moving.
//!
//! Generic over the window type so it's unit-tested without Wayland.

use crate::{
    floating::{Float, Floating},
    gravity::Gravity,
    layout::{Dwindle, Rect, Shape},
};

/// How far a tiled window comes in from its tile's edges when its workspace starts floating, in
/// logical pixels, so it's seen to come loose.
pub const LOOSE: i32 = 12;
/// The least a window is made by coming loose, either way.
const LOOSE_MIN: i32 = 120;

/// A workspace's arrangement, as `Workspace::settled` keeps it. The default is an empty
/// workspace's.
#[derive(Debug, Clone)]
pub struct Settled<T> {
    gravity: Gravity<T>,
    maximised: Option<T>,
    floats: bool,
    tiled: Option<Shape<T>>,
    floating: Floating<T>,
    tiled_before: Option<Shape<T>>,
}

impl<T> Default for Settled<T> {
    fn default() -> Self {
        Self {
            gravity: Gravity::default(),
            maximised: None,
            floats: false,
            tiled: None,
            floating: Floating::default(),
            tiled_before: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Workspace<T> {
    /// The settings file's id for it, which survives renaming and reordering.
    pub id: u32,
    /// Empty when it goes by its number.
    pub name: String,
    /// Which windows tile here, and where.
    pub layout: Dwindle<T>,
    /// The windows floating above the tiling (`floating.rs`).
    pub floating: Floating<T>,
    /// Where they go instead while gravity is on.
    pub gravity: Gravity<T>,
    /// The window to focus when you come back to this workspace.
    pub last_focus: Option<T>,
    /// The window filling the tiling area above its neighbours (Super+F), which keep their tiles
    /// underneath. It lasts until something else on the workspace is wanted, so it isn't
    /// written into the session record.
    pub maximised: Option<T>,
    /// Every window here floats, new ones too (`Rung::Floating`, chosen with Super+T).
    pub floats: bool,
    /// The tiling tree as it was when the workspace started floating, so tiling again puts each
    /// window back where it was.
    tiled_before: Option<Shape<T>>,
    /// Made on the spot rather than read from the settings' list: the workspace a screen is given
    /// when it asks for one of its own, and the one Super+D goes to. It lives at the end of the
    /// list, is never written to `settings.toml`, and goes away again once it is empty and
    /// nothing is looking at it.
    pub scratch: bool,
}

impl<T: Clone + PartialEq> Workspace<T> {
    /// Every window here: the tiled ones, then the floating ones back to front.
    pub fn windows(&self) -> Vec<T> {
        let mut windows = self.layout.windows();
        windows.extend(self.floating.windows());
        windows
    }

    pub fn len(&self) -> usize {
        self.layout.len() + self.floating.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layout.is_empty() && self.floating.is_empty()
    }

    pub fn contains(&self, window: &T) -> bool {
        self.floating.contains(window) || self.layout.contains(window)
    }

    /// Where each window goes in `area`: by gravity when it's on, otherwise tiled.
    pub fn rects(&mut self, area: Rect) -> Vec<(T, Rect)> {
        self.rects_within(area, &|_| (0, 0))
    }

    /// As `rects`, with tiling making room for each window's minimum size (`Dwindle::rects_within`),
    /// and a maximised window given the whole area inside the outer gap.
    pub fn rects_within(&mut self, area: Rect, min: &dyn Fn(&T) -> (i32, i32)) -> Vec<(T, Rect)> {
        let mut rects = self.tiles_within(area, min);
        if let Some(maximised) = &self.maximised {
            let whole = area.inset(self.layout.outer_gap);
            for (window, rect) in rects.iter_mut() {
                if window == maximised {
                    *rect = whole;
                }
            }
        }
        rects
    }

    /// Two windows trade places, in tiling and under gravity alike: their places in the tree swap,
    /// and so do gravity's roles (the centre, the strip), so each takes the other's spot. Whether
    /// they did.
    pub fn swap(&mut self, a: &T, b: &T) -> bool {
        let swapped = self.layout.swap(a, b);
        if swapped {
            self.gravity.swap(a, b);
        }
        swapped
    }

    /// Super+F on `window`: it fills the area, or goes back to its tile. Whether it's maximised
    /// now.
    pub fn toggle_maximised(&mut self, window: &T) -> bool {
        if self.maximised.as_ref() == Some(window) {
            self.maximised = None;
            false
        } else if self.layout.contains(window) {
            self.maximised = Some(window.clone());
            true
        } else {
            false
        }
    }

    /// The workspace floats, every window on it: each tiled window comes loose where it is,
    /// `rects` saying where its tile is, drawn in from the tile's edges by `LOOSE` and at the
    /// top by its title bar's height too (`head`). The tiling tree is kept for tiling again.
    pub fn float_all(&mut self, rects: &[(T, Rect)], area: Rect, head: &dyn Fn(&T) -> i32) {
        self.floats = true;
        self.gravity.off();
        self.maximised = None;
        let tiled = self.layout.windows();
        if tiled.is_empty() {
            return;
        }
        self.tiled_before = self.layout.shape();
        for window in tiled {
            self.layout.remove(&window);
            let tile = rects
                .iter()
                .find(|(tiled, _)| *tiled == window)
                .map(|(_, rect)| *rect)
                .unwrap_or(area);
            let top = LOOSE + head(&window);
            let size = (
                (tile.w - 2 * LOOSE).max(LOOSE_MIN),
                (tile.h - LOOSE - top).max(LOOSE_MIN),
            );
            self.floating
                .add_at(window.clone(), (tile.x + LOOSE, tile.y + top), size, area);
            self.floating.ask(&window, size);
        }
    }

    /// How the workspace is arranged now, for `restore` to put back: what Esc on the Super+T
    /// strip undoes. Each floating window is kept at the size it is (`size_of`), even one that
    /// chose its own: tiled meanwhile, it would keep its tile's size.
    pub fn settled(&self, size_of: &dyn Fn(&T) -> (i32, i32)) -> Settled<T> {
        let mut floating = self.floating.clone();
        for window in floating.windows() {
            if floating
                .get(&window)
                .is_some_and(|float| float.asked.is_none())
            {
                floating.ask(&window, size_of(&window));
            }
        }
        Settled {
            gravity: self.gravity.clone(),
            maximised: self.maximised.clone(),
            floats: self.floats,
            tiled: self.layout.shape(),
            floating,
            tiled_before: self.tiled_before.clone(),
        }
    }

    /// The workspace as it was `settled`: each window where it was, floating or tiled, at the
    /// size it was. A window that closed since is left out, and one that came since tiles.
    pub fn restore(&mut self, settled: Settled<T>, area: Rect) {
        let now = self.windows();
        let here = |window: &T| now.contains(window).then(|| window.clone());
        for window in self.layout.windows() {
            self.layout.remove(&window);
        }
        if let Some(shape) = settled.tiled.and_then(|shape| shape.map(&here)) {
            self.layout.rebuild(&shape);
        }
        self.floating = settled.floating;
        for window in self.floating.windows() {
            if !now.contains(&window) {
                self.floating.remove(&window);
            }
        }
        let placed = self.windows();
        for window in now.into_iter().filter(|window| !placed.contains(window)) {
            self.layout.insert(window, None, area);
        }
        self.gravity = settled.gravity;
        self.maximised = settled.maximised.filter(|window| placed.contains(window));
        self.floats = settled.floats;
        self.tiled_before = settled.tiled_before;
    }

    /// Back to tiling: every floating window that `stays` doesn't keep floating (a dialog does)
    /// goes back into the tiling tree, where it was before the workspace floated if the tree was
    /// kept, after any window tiled by hand meanwhile.
    pub fn tile_all(&mut self, stays: &dyn Fn(&T) -> bool, area: Rect) {
        self.floats = false;
        let going: Vec<T> = self
            .floating
            .windows()
            .into_iter()
            .filter(|window| !stays(window))
            .collect();
        for window in &going {
            self.floating.remove(window);
        }
        let kept = self.tiled_before.take().and_then(|shape| {
            shape.map(&|window: &T| going.contains(window).then(|| window.clone()))
        });
        let Some(shape) = kept else {
            for window in going {
                self.layout.insert(window, None, area);
            }
            return;
        };
        let meanwhile = self.layout.windows();
        let placed = shape.leaves();
        self.layout.rebuild(&shape);
        for window in meanwhile
            .into_iter()
            .chain(going.into_iter().filter(|window| !placed.contains(window)))
        {
            self.layout.insert(window, None, area);
        }
    }

    /// Where each window's own tile is, ignoring a maximise: what the focus and move keys look
    /// for neighbours in.
    pub fn tiles_within(&mut self, area: Rect, min: &dyn Fn(&T) -> (i32, i32)) -> Vec<(T, Rect)> {
        if self.gravity.is_on() {
            let windows = self.layout.windows();
            let placed =
                self.gravity
                    .rects(&windows, area, self.layout.outer_gap, self.layout.inner_gap);
            if !placed.is_empty() {
                return placed;
            }
        }
        self.layout.rects_within(area, min)
    }
}

/// Where a removed window was, the window that took over as gravity's centre, if any, and its
/// floating place if it was floating.
#[derive(Debug, PartialEq)]
pub struct Removed<T> {
    pub workspace: usize,
    pub new_centre: Option<T>,
    pub floated: Option<Float<T>>,
}

#[derive(Debug)]
pub struct Workspaces<T> {
    list: Vec<Workspace<T>>,
    outer_gap: i32,
    inner_gap: i32,
}

impl<T: Clone + PartialEq> Workspaces<T> {
    /// One workspace per entry: an id and a name.
    pub fn new(entries: &[(u32, String)], outer_gap: i32, inner_gap: i32) -> Self {
        let mut workspaces = Self {
            list: Vec::new(),
            outer_gap,
            inner_gap,
        };
        workspaces.list = entries
            .iter()
            .map(|(id, name)| workspaces.fresh(*id, name.clone()))
            .collect();
        if workspaces.list.is_empty() {
            workspaces.list.push(workspaces.fresh(1, String::new()));
        }
        workspaces
    }

    fn fresh(&self, id: u32, name: String) -> Workspace<T> {
        Workspace {
            id,
            name,
            layout: Dwindle::new(self.outer_gap, self.inner_gap),
            floating: Floating::default(),
            gravity: Gravity::default(),
            last_focus: None,
            maximised: None,
            floats: false,
            tiled_before: None,
            scratch: false,
        }
    }

    pub fn count(&self) -> usize {
        self.list.len()
    }

    /// Where the workspace with settings id `id` is now, if it is still here.
    pub fn index_of_id(&self, id: u32) -> Option<usize> {
        self.list.iter().position(|workspace| workspace.id == id)
    }

    /// Whether workspace `index` was made on the spot rather than read from the settings' list.
    pub fn is_scratch(&self, index: usize) -> bool {
        self.list
            .get(index)
            .is_some_and(|workspace| workspace.scratch)
    }

    /// Adds an empty scratch workspace at the end and returns its index: the workspace a screen
    /// gets when it asks for one of its own rather than taking one of the user's.
    pub fn add_scratch(&mut self) -> usize {
        let taken: Vec<u32> = self.list.iter().map(|w| w.id).collect();
        let mut fresh = self.fresh(slipstream_config::unused_id(&taken), String::new());
        fresh.scratch = true;
        self.list.push(fresh);
        self.list.len() - 1
    }

    /// Drops empty scratch workspaces from the end, leaving at least `min` and never touching one
    /// a screen is `shown`. Only trailing ones go, so no surviving workspace changes its number
    /// and nothing that remembers one by index has to be remapped. Returns how many went.
    pub fn prune_scratch(&mut self, shown: &[usize], min: usize) -> usize {
        let mut dropped = 0;
        while self.list.len() > min.max(1) {
            let last = self.list.len() - 1;
            let go =
                self.list[last].scratch && self.list[last].is_empty() && !shown.contains(&last);
            if !go {
                break;
            }
            self.list.pop();
            dropped += 1;
        }
        dropped
    }

    /// What workspace `index` is called on screen: its name, or its number.
    pub fn label(&self, index: usize) -> String {
        slipstream_config::workspace_label(
            self.list.get(index).map_or("", |workspace| &workspace.name),
            index,
        )
    }

    /// The workspace with a name, by that name.
    pub fn named(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        (!name.is_empty())
            .then(|| {
                self.list
                    .iter()
                    .position(|workspace| workspace.name == name)
            })
            .flatten()
    }

    /// Makes the list the settings' list, following each workspace by its id: a renamed or moved
    /// workspace keeps its windows, a new one starts empty, and a deleted one's windows go to the
    /// nearest workspace before it that is still there (or the first). At least `min` workspaces
    /// are kept, unnamed ones added at the end if the list is shorter, so every screen can show
    /// one of its own.
    ///
    /// Scratch workspaces (`Workspace::scratch`) are in no settings list. They keep their place
    /// at the end while they hold windows, and empty ones are dropped and made again as the count
    /// needs them.
    ///
    /// Returns where each old index went, for anything that remembers a workspace by index.
    pub fn reconcile(&mut self, entries: &[(u32, String)], min: usize, area: Rect) -> Vec<usize> {
        let old_ids: Vec<u32> = self.list.iter().map(|w| w.id).collect();
        let mut old: Vec<Option<Workspace<T>>> = std::mem::take(&mut self.list)
            .into_iter()
            .map(Some)
            .collect();
        let mut new: Vec<Workspace<T>> = Vec::new();
        for (id, name) in entries {
            let existing = old
                .iter_mut()
                .find(|slot| slot.as_ref().is_some_and(|w| w.id == *id))
                .and_then(Option::take);
            let mut workspace = existing.unwrap_or_else(|| self.fresh(*id, String::new()));
            workspace.name = name.clone();
            // Named in the list, so it's the user's now however it started.
            workspace.scratch = false;
            new.push(workspace);
        }
        // Scratch workspaces are in no settings list, so the loop above never claimed them. Keep
        // the ones still holding windows, in the order they were in: plugging a screen in, or
        // renaming a workspace, mustn't tip a screen's own workspace into somebody else's. Empty
        // ones are left behind and made again below if they're still wanted.
        for slot in old.iter_mut() {
            if slot.as_ref().is_some_and(|w| w.scratch && !w.is_empty())
                && let Some(kept) = slot.take()
            {
                new.push(kept);
            }
        }
        while new.len() < min.max(1) {
            let taken: Vec<u32> = new.iter().map(|w| w.id).collect();
            let mut fresh = self.fresh(slipstream_config::unused_id(&taken), String::new());
            fresh.scratch = true;
            new.push(fresh);
        }
        let position = |id: u32| new.iter().position(|w| w.id == id);
        // A survivor goes where its id went; a deleted one where the nearest survivor before it
        // went, or to the first workspace.
        let map: Vec<usize> = (0..old_ids.len())
            .map(|index| {
                if old[index].is_none() {
                    return position(old_ids[index]).unwrap_or(0);
                }
                (0..index)
                    .rev()
                    .filter(|before| old[*before].is_none())
                    .find_map(|before| position(old_ids[before]))
                    .unwrap_or(0)
            })
            .collect();
        self.list = new;
        for (index, slot) in old.into_iter().enumerate() {
            if let Some(gone) = slot {
                let to = map[index];
                for window in gone.layout.windows() {
                    self.list[to].layout.insert(window, None, area);
                }
                for window in gone.floating.windows() {
                    if let Some(float) = gone.floating.get(&window) {
                        self.list[to].floating.put(float.clone());
                    }
                }
            }
        }
        map
    }

    pub fn get(&self, index: usize) -> &Workspace<T> {
        &self.list[index]
    }

    pub fn get_mut(&mut self, index: usize) -> &mut Workspace<T> {
        &mut self.list[index]
    }

    /// Every window on every workspace.
    pub fn all_windows(&self) -> Vec<T> {
        self.list.iter().flat_map(|w| w.windows()).collect()
    }

    /// Which workspace holds `id`.
    pub fn find(&self, id: &T) -> Option<usize> {
        self.list.iter().position(|w| w.contains(id))
    }

    /// Whether `id` floats on its workspace.
    pub fn is_floating(&self, id: &T) -> bool {
        self.list.iter().any(|w| w.floating.contains(id))
    }

    /// Adds `id` to workspace `index`, splitting `beside` if it's there. A window maximised there
    /// goes back to its tile, so the new one is seen.
    pub fn insert(&mut self, index: usize, id: T, beside: Option<&T>, area: Rect) {
        let ws = &mut self.list[index];
        ws.maximised = None;
        ws.layout.insert(id, beside, area);
    }

    /// `window` is being focused: a different window maximised on its workspace goes back to its
    /// tile, since the one wanted is underneath it. Whether one did.
    pub fn focused(&mut self, window: &T) -> bool {
        let Some(index) = self.find(window) else {
            return false;
        };
        let ws = &mut self.list[index];
        // A floating window is above a maximised one, so wanting it ends nothing.
        if ws.floating.contains(window) {
            return false;
        }
        if ws.maximised.as_ref().is_some_and(|max| max != window) {
            ws.maximised = None;
            return true;
        }
        false
    }

    /// Removes `id` from whichever workspace holds it. If it was that workspace's remembered
    /// focus, the most recently tiled remaining window takes over; if it was the centre of
    /// gravity, the most recently used one (by `recency`, lower is more recent) does.
    pub fn remove(&mut self, id: &T, recency: impl Fn(&T) -> usize) -> Option<Removed<T>> {
        let index = self.find(id)?;
        let ws = &mut self.list[index];
        if let Some(floated) = ws.floating.remove(id) {
            if ws.last_focus.as_ref() == Some(id) {
                ws.last_focus = ws.windows().last().cloned();
            }
            return Some(Removed {
                workspace: index,
                new_centre: None,
                floated: Some(floated),
            });
        }
        ws.layout.remove(id);
        let mut remaining = ws.layout.windows();
        remaining.sort_by_key(|w| recency(w));
        let new_centre = ws.gravity.remove(id, &remaining);
        if ws.maximised.as_ref() == Some(id) {
            ws.maximised = None;
        }
        if ws.last_focus.as_ref() == Some(id) {
            ws.last_focus = ws.windows().last().cloned();
        }
        Some(Removed {
            workspace: index,
            new_centre,
            floated: None,
        })
    }
}

/// Super+D's workspace: the lowest-numbered one that is empty (`empty`, one flag a workspace)
/// and not on any screen (`shown`, the workspace each screen is showing).
pub fn lowest_empty(empty: &[bool], shown: &[usize]) -> Option<usize> {
    empty
        .iter()
        .enumerate()
        .position(|(index, &empty)| empty && !shown.contains(&index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gravity::Rung;
    use crate::layout::{INNER_GAP, OUTER_GAP};

    #[test]
    fn super_d_picks_the_lowest_empty_workspace() {
        // 1 has windows and is on screen, 2 is on the other screen, 3 and 5 are empty.
        let empty = [false, true, true, false, true];
        assert_eq!(lowest_empty(&empty, &[0, 1]), Some(2));
        assert_eq!(lowest_empty(&empty, &[0]), Some(1));
        assert_eq!(lowest_empty(&empty, &[2, 1, 4]), None);
        assert_eq!(lowest_empty(&[false, false], &[0]), None);
    }

    const AREA: Rect = Rect {
        x: 0,
        y: 0,
        w: 1000,
        h: 600,
    };

    fn five() -> Vec<(u32, String)> {
        (1..=5).map(|id| (id, String::new())).collect()
    }

    /// The five workspaces the settings ask for, nothing on them yet.
    fn workspaces() -> Workspaces<&'static str> {
        Workspaces::new(&five(), OUTER_GAP, INNER_GAP)
    }

    #[test]
    fn an_edited_list_is_followed_by_id_and_a_deleted_workspace_s_windows_go_left() {
        let mut ws = workspaces();
        ws.insert(0, "one", None, AREA);
        ws.insert(2, "three", None, AREA);
        ws.insert(3, "four", None, AREA);
        // Workspace 3 (id 3) is deleted, 4 is renamed and moved to the front, and a new one is
        // added at the end.
        let entries = vec![
            (4, "Mail".to_string()),
            (1, String::new()),
            (2, String::new()),
            (5, String::new()),
            (9, "New".to_string()),
        ];
        let map = ws.reconcile(&entries, 1, AREA);
        assert_eq!(ws.count(), 5);
        assert_eq!(
            map,
            vec![1, 2, 2, 0, 3],
            "id 3's windows went to id 2, before it"
        );
        assert_eq!(
            ws.find(&"four"),
            Some(0),
            "renamed and moved, windows and all"
        );
        assert_eq!(ws.label(0), "Mail");
        assert_eq!(
            ws.find(&"three"),
            Some(2),
            "the deleted workspace's window, one to the left"
        );
        assert_eq!(ws.find(&"one"), Some(1));
        assert_eq!(
            ws.label(1),
            "2",
            "an unnamed workspace goes by where it is now"
        );
        assert_eq!(ws.named("New"), Some(4));
        assert!(ws.get(4).layout.windows().is_empty());
    }

    #[test]
    fn deleting_the_first_workspace_sends_its_windows_to_the_new_first() {
        let mut ws = workspaces();
        ws.insert(0, "a", None, AREA);
        let map = ws.reconcile(&[(2, String::new())], 1, AREA);
        assert_eq!(map[0], 0);
        assert_eq!(ws.find(&"a"), Some(0));
        assert_eq!(ws.count(), 1);
    }

    #[test]
    fn there_are_always_enough_workspaces_for_every_screen_made_as_scratch() {
        let mut ws = workspaces();
        ws.reconcile(&[(1, String::new()), (2, String::new())], 4, AREA);
        assert_eq!(ws.count(), 4);
        let mut ids: Vec<u32> = (0..4).map(|index| ws.get(index).id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4, "each its own id: {ids:?}");
        assert!(!ws.is_scratch(0) && !ws.is_scratch(1), "the user's two");
        assert!(
            ws.is_scratch(2) && ws.is_scratch(3),
            "the two made to fill up"
        );
    }

    #[test]
    fn add_scratch_puts_a_workspace_of_its_own_at_the_end() {
        let mut ws = workspaces();
        let index = ws.add_scratch();
        assert_eq!(index, 5, "after the five the settings asked for");
        assert!(ws.is_scratch(index));
        assert!(ws.get(index).is_empty());
    }

    #[test]
    fn a_screen_s_own_workspace_keeps_its_windows_when_the_list_is_reconciled() {
        let mut ws = workspaces();
        let scratch = ws.add_scratch();
        ws.insert(scratch, "a", None, AREA);
        // Another screen arrives, or a workspace is renamed: either way the list is rebuilt.
        ws.reconcile(&five(), 7, AREA);
        let held = (0..ws.count()).find(|index| ws.get(*index).contains(&"a"));
        assert_eq!(held, Some(5), "still its own, still at the end");
        assert!(ws.is_scratch(5));
        assert_eq!(
            ws.get(0).windows(),
            Vec::<&str>::new(),
            "not tipped into the first"
        );
    }

    #[test]
    fn an_empty_workspace_of_its_own_is_not_kept_across_a_reconcile() {
        let mut ws = workspaces();
        let scratch = ws.add_scratch();
        assert_eq!(ws.count(), 6);
        let id = ws.get(scratch).id;
        ws.reconcile(&five(), 5, AREA);
        assert_eq!(ws.count(), 5, "nothing on it, so nothing to keep");
        assert_eq!(ws.index_of_id(id), None);
    }

    #[test]
    fn pruning_drops_empty_workspaces_of_their_own_from_the_end_only() {
        let mut ws = workspaces();
        let first = ws.add_scratch();
        let second = ws.add_scratch();
        ws.insert(first, "a", None, AREA);
        assert_eq!(ws.count(), 7);
        // The last is empty and nothing is looking at it, so it goes; the one before holds a
        // window, so it stays and the numbers below it never move.
        assert_eq!(ws.prune_scratch(&[0], 5), 1);
        assert_eq!(ws.count(), 6);
        assert!(ws.get(first).contains(&"a"));
        let _ = second;
    }

    #[test]
    fn pruning_leaves_a_workspace_a_screen_is_looking_at() {
        let mut ws = workspaces();
        let scratch = ws.add_scratch();
        assert_eq!(ws.prune_scratch(&[scratch], 5), 0, "a screen is on it");
        assert_eq!(ws.count(), 6);
        assert_eq!(ws.prune_scratch(&[0], 5), 1, "nothing is now");
        assert_eq!(ws.count(), 5);
    }

    #[test]
    fn pruning_never_takes_one_of_the_user_s_workspaces() {
        let mut ws = workspaces();
        assert_eq!(
            ws.prune_scratch(&[], 1),
            0,
            "all five are the settings' own"
        );
        assert_eq!(ws.count(), 5);
    }

    #[test]
    fn a_workspace_added_after_an_id_at_the_top_of_its_range_still_gets_its_own() {
        let mut ws = workspaces();
        ws.reconcile(&[(u32::MAX, "Mail".into())], 3, AREA);
        let ids: Vec<u32> = (0..ws.count()).map(|index| ws.get(index).id).collect();
        assert_eq!(ids, [u32::MAX, 1, 2]);
    }

    #[test]
    fn a_window_lives_on_exactly_one_workspace() {
        let mut ws = workspaces();
        ws.insert(0, "a", None, AREA);
        ws.insert(2, "b", None, AREA);
        assert_eq!(ws.find(&"a"), Some(0));
        assert_eq!(ws.find(&"b"), Some(2));
        assert_eq!(ws.all_windows(), vec!["a", "b"]);
        assert_eq!(
            ws.remove(&"b", |_| 0),
            Some(Removed {
                workspace: 2,
                new_centre: None,
                floated: None,
            })
        );
        assert_eq!(ws.find(&"b"), None);
        assert_eq!(ws.remove(&"missing", |_| 0), None);
    }

    #[test]
    fn remembered_focus_moves_on_when_its_window_leaves() {
        let mut ws = workspaces();
        ws.insert(0, "a", None, AREA);
        ws.insert(0, "b", Some(&"a"), AREA);
        ws.get_mut(0).last_focus = Some("b");
        ws.remove(&"b", |_| 0);
        assert_eq!(ws.get(0).last_focus, Some("a"));
        ws.remove(&"a", |_| 0);
        assert_eq!(ws.get(0).last_focus, None);
    }

    #[test]
    fn a_maximised_window_takes_the_area() {
        let mut ws = workspaces();
        for id in ["a", "b", "c"] {
            ws.insert(0, id, None, AREA);
        }
        let tiled = ws.get_mut(0).rects(AREA);
        assert!(ws.get_mut(0).toggle_maximised(&"b"));
        let maximised = ws.get_mut(0).rects(AREA);
        let rect = |rects: &[(&str, Rect)], id| rects.iter().find(|(w, _)| *w == id).unwrap().1;
        assert_eq!(rect(&maximised, "b"), AREA.inset(OUTER_GAP));
        assert_eq!(
            rect(&maximised, "a"),
            rect(&tiled, "a"),
            "neighbours keep their tiles"
        );
        assert_eq!(
            ws.get_mut(0).tiles_within(AREA, &|_| (0, 0)),
            tiled,
            "the focus keys still see the tiles"
        );
        assert!(!ws.get_mut(0).toggle_maximised(&"b"));
        assert_eq!(ws.get_mut(0).rects(AREA), tiled, "back as before");

        ws.get_mut(0).toggle_maximised(&"c");
        ws.remove(&"c", |_| 0);
        assert_eq!(
            ws.get(0).maximised,
            None,
            "a window leaving takes its maximise"
        );
    }

    #[test]
    fn focus_elsewhere_ends_it() {
        let mut ws = workspaces();
        ws.insert(0, "a", None, AREA);
        ws.insert(0, "b", None, AREA);
        ws.insert(1, "c", None, AREA);
        ws.get_mut(0).toggle_maximised(&"a");
        assert!(!ws.focused(&"a"), "focusing it again changes nothing");
        assert!(!ws.focused(&"c"), "another workspace's window leaves it be");
        assert_eq!(ws.get(0).maximised, Some("a"));
        assert!(ws.focused(&"b"));
        assert_eq!(ws.get(0).maximised, None);
    }

    #[test]
    fn a_new_window_ends_it() {
        let mut ws = workspaces();
        ws.insert(0, "a", None, AREA);
        ws.insert(0, "b", None, AREA);
        ws.get_mut(0).toggle_maximised(&"a");
        ws.insert(0, "c", Some(&"a"), AREA);
        assert_eq!(ws.get(0).maximised, None);
        assert_eq!(ws.get_mut(0).rects(AREA).len(), 3);
    }

    #[test]
    fn gravity_lays_out_until_it_turns_off_and_survives_its_centre_leaving() {
        let mut ws = workspaces();
        for id in ["a", "b", "c"] {
            ws.insert(0, id, None, AREA);
        }
        let tiled = ws.get_mut(0).rects(AREA);
        ws.get_mut(0).gravity.step(&"a", true, &["b", "c"]);
        let heavy = ws.get_mut(0).rects(AREA);
        assert_ne!(tiled, heavy);

        // "c" was used most recently, so it takes the centre when "a" closes.
        let recency = |w: &&str| if *w == "c" { 0 } else { 1 };
        assert_eq!(ws.remove(&"a", recency).unwrap().new_centre, Some("c"));
        assert_eq!(ws.get(0).gravity.rung(&"c"), Rung::Centre);
        assert_eq!(
            ws.remove(&"b", recency).unwrap().new_centre,
            None,
            "an orbit window leaving hands nothing over"
        );

        ws.get_mut(0).gravity.off();
        let back = ws.get_mut(0).rects(AREA);
        assert_eq!(back, ws.get(0).layout.rects(AREA));
    }

    #[test]
    fn a_floating_window_belongs_to_its_workspace_but_not_to_its_tiling() {
        let mut ws = workspaces();
        ws.insert(1, "tiled", None, AREA);
        ws.get_mut(1).floating.add("dialog", (200, 100), None, AREA);
        assert_eq!(ws.find(&"dialog"), Some(1));
        assert!(ws.is_floating(&"dialog") && !ws.is_floating(&"tiled"));
        assert_eq!(ws.get(1).layout.len(), 1);
        assert_eq!(ws.get(1).len(), 2);
        let removed = ws.remove(&"dialog", |_| 0).unwrap();
        assert!(removed.floated.is_some());
        assert_eq!(ws.get(1).windows(), vec!["tiled"]);
    }

    #[test]
    fn a_deleted_workspace_s_floating_windows_float_on_where_its_tiles_go() {
        let mut ws = workspaces();
        ws.get_mut(2).floating.add("dialog", (200, 100), None, AREA);
        let entries: Vec<(u32, String)> =
            [1, 2, 4, 5].iter().map(|id| (*id, String::new())).collect();
        ws.reconcile(&entries, 1, AREA);
        assert_eq!(ws.find(&"dialog"), Some(1));
        assert!(ws.is_floating(&"dialog"));
    }

    #[test]
    fn a_floating_workspace_floats_its_windows_where_they_were_and_tiles_them_back_alike() {
        let mut ws = workspaces();
        for window in ["a", "b", "c"] {
            ws.insert(0, window, None, AREA);
        }
        let workspace = ws.get_mut(0);
        let tiled = workspace.rects(AREA);
        let shape = workspace.layout.shape();
        let head = |window: &&str| if *window == "b" { 30 } else { 0 };
        workspace.float_all(&tiled, AREA, &head);
        assert!(workspace.floats);
        assert!(workspace.layout.is_empty());
        assert_eq!(workspace.floating.len(), 3);
        // Each comes loose inside its own tile, with room above for a title bar where it wears one.
        let floated = workspace.floating.rects_headed(AREA, &|_| (1, 1), &head);
        for (window, rect) in &floated {
            let (_, tile) = tiled.iter().find(|(w, _)| w == window).unwrap();
            assert_eq!(rect.x, tile.x + LOOSE);
            assert_eq!(rect.y, tile.y + LOOSE + head(window));
            assert_eq!(rect.x + rect.w, tile.x + tile.w - LOOSE);
            assert_eq!(rect.y + rect.h, tile.y + tile.h - LOOSE);
        }
        // A dialog stays floating; the rest go back to the tree they left.
        workspace.floating.add("dialog", (200, 100), None, AREA);
        workspace.tile_all(&|window: &&str| *window == "dialog", AREA);
        assert!(!workspace.floats);
        assert_eq!(workspace.layout.shape(), shape);
        assert_eq!(workspace.floating.windows(), vec!["dialog"]);
    }

    #[test]
    fn a_window_tiled_by_hand_while_floating_is_kept_when_the_rest_tile_again() {
        let mut ws = workspaces();
        for window in ["a", "b"] {
            ws.insert(0, window, None, AREA);
        }
        let workspace = ws.get_mut(0);
        let tiled = workspace.rects(AREA);
        workspace.float_all(&tiled, AREA, &|_| 0);
        workspace.floating.remove(&"b");
        workspace.layout.insert("b", None, AREA);
        workspace.tile_all(&|_| false, AREA);
        let mut windows = workspace.layout.windows();
        windows.sort();
        assert_eq!(windows, vec!["a", "b"]);
        assert!(workspace.floating.is_empty());
    }

    #[test]
    fn a_floating_workspace_tiled_and_put_back_keeps_every_window_where_it_was() {
        let mut ws = workspaces();
        for window in ["a", "b", "c"] {
            ws.insert(0, window, None, AREA);
        }
        let workspace = ws.get_mut(0);
        let tiled = workspace.rects(AREA);
        workspace.float_all(&tiled, AREA, &|_| 0);
        // Placed by hand, one tiled again, one maximised.
        workspace.floating.move_to(&"a", (400, 300), AREA);
        workspace.floating.remove(&"b");
        workspace.layout.insert("b", None, AREA);
        workspace
            .floating
            .toggle_maximised(&"c", (300, 200), AREA, 10, 0);
        // And one at the size it chose, which tiling would change.
        workspace.floating.add("d", (200, 100), None, AREA);
        let floated = workspace.floating.rects_headed(AREA, &|_| (1, 1), &|_| 0);
        let settled = workspace.settled(&|_| (1, 1));
        workspace.tile_all(&|_| false, AREA);
        workspace.restore(settled, AREA);
        assert!(workspace.floats);
        assert_eq!(workspace.layout.windows(), vec!["b"]);
        assert_eq!(
            workspace.floating.rects_headed(AREA, &|_| (1, 1), &|_| 0),
            floated
        );
        assert_eq!(workspace.floating.get(&"d").unwrap().asked, Some((1, 1)));
        // Maximised still, so it goes back to the size it was.
        assert!(!workspace.floating.toggle_maximised(
            &"c",
            (AREA.w - 20, AREA.h - 20),
            AREA,
            10,
            0
        ));
    }

    #[test]
    fn a_window_that_closes_or_comes_while_the_strip_is_up_is_not_lost_or_kept() {
        let mut ws = workspaces();
        for window in ["a", "b"] {
            ws.insert(0, window, None, AREA);
        }
        let workspace = ws.get_mut(0);
        let settled = workspace.settled(&|_| (1, 1));
        workspace.layout.remove(&"a");
        workspace.layout.insert("new", None, AREA);
        workspace.restore(settled, AREA);
        let mut windows = workspace.windows();
        windows.sort();
        assert_eq!(windows, vec!["b", "new"]);
    }

    #[test]
    fn floating_picked_on_the_strip_comes_loose_from_where_the_windows_were_before_it() {
        let mut ws = workspaces();
        for window in ["a", "b"] {
            ws.insert(0, window, None, AREA);
        }
        let workspace = ws.get_mut(0);
        let tiled = workspace.rects(AREA);
        let before = workspace.settled(&|_| (1, 1));
        // The strip passes through one of gravity's arrangements on its way to Floating.
        workspace.gravity.arrange(&"b", Rung::Centre);
        assert_ne!(workspace.rects(AREA), tiled);
        workspace.restore(before, AREA);
        let rects = workspace.rects(AREA);
        workspace.float_all(&rects, AREA, &|_| 0);
        for (window, rect) in workspace.floating.rects_headed(AREA, &|_| (1, 1), &|_| 0) {
            let (_, tile) = tiled.iter().find(|(w, _)| *w == window).unwrap();
            assert_eq!((rect.x, rect.y), (tile.x + LOOSE, tile.y + LOOSE));
        }
    }

    #[test]
    fn floating_a_workspace_turns_its_gravity_off() {
        let mut ws = workspaces();
        for window in ["a", "b"] {
            ws.insert(0, window, None, AREA);
        }
        let workspace = ws.get_mut(0);
        workspace.gravity.arrange(&"a", Rung::Centre);
        let tiled = workspace.rects(AREA);
        workspace.float_all(&tiled, AREA, &|_| 0);
        assert!(!workspace.gravity.is_on());
    }
}

//! Every key of the chosen style, and changing any of them. A block pinned above the list holds
//! a find field, the held keys to look at and a keyboard map of what they do; the list below has
//! a row for each thing the desktop does, and a change happens in its row: press the new keys,
//! or pick a free key on the map. A key something else has offers to swap them or take it.

use slipstream_config::{KeyChange, KeyStyle};

use super::key_list::{self, Key, Row, Rows, Verdict, held_label};
use super::keymap::{self, Kind, MapKey};
use super::*;

/// The held keys the map offers first: the ones people reach for.
const TABS: [&str; 4] = ["LOGO", "LOGO+SHIFT", "ALT", "CTRL+ALT"];

/// The held keys a set can move to, besides the one it has.
const SET_HELD: [&str; 3] = ["LOGO", "ALT", "LOGO+CTRL"];

/// A row, by its group and its place in the group.
type At = (usize, usize);

#[derive(Default)]
struct State {
    style: KeyStyle,
    /// The list, or none without the compositor to ask.
    rows: Option<Rows>,
    /// The keys held on the map, as the specification writes them.
    layer: String,
    query: String,
    /// Finding by pressing keys rather than by name, and the keys pressed.
    by_keys: bool,
    found: Option<String>,
    only_mine: bool,
    picked: Option<Picked>,
    changing: Option<Changing>,
    /// The changes before the last one, for Undo.
    undo: Option<Vec<KeyChange>>,
}

#[derive(Clone, PartialEq)]
enum Picked {
    Row(At),
    /// A key on the map, as the specification writes it with its held keys.
    Key(String),
}

#[derive(Clone)]
struct Changing {
    at: At,
    key: Key,
    stage: Stage,
}

#[derive(Clone)]
enum Stage {
    /// Waiting for keys, with why the last ones weren't taken.
    Listen(Option<String>),
    /// The keys pressed belong to something else.
    Clash {
        now: String,
        label: String,
        other_does: String,
        other_id: String,
        other_was: String,
    },
}

pub struct Section {
    /// Itself, for its handlers to hold weakly.
    me: std::rc::Weak<Section>,
    store: Store,
    state: RefCell<State>,
    /// In the page: a place kept for the pinned block, then the list.
    root: gtk::Box,
    place: gtk::Box,
    pinned: gtk::Box,
    list: gtk::Box,
    heading: gtk::Label,
    changed: gtk::Box,
    changed_label: gtk::Label,
    as_came: gtk::Label,
    reset: gtk::Button,
    find: gtk::Entry,
    find_keys: gtk::Button,
    find_toggle: gtk::ToggleButton,
    tabs: gtk::FlowBox,
    readout: gtk::Box,
    map: gtk::Grid,
    toast: gtk::Box,
    toast_text: gtk::Label,
    toast_turn: Cell<u32>,
    scroll: RefCell<Option<gtk::Adjustment>>,
    overlay: RefCell<gtk::glib::WeakRef<gtk::Overlay>>,
    /// Each row in the list, to go to.
    shown: RefCell<Vec<(At, gtk::Widget)>>,
    /// What to focus once the list is built again.
    focus_next: RefCell<Option<gtk::Widget>>,
    /// Whether the list was filtered afresh, so its top should show under the pinned block.
    to_top: Cell<bool>,
    hooks: RefCell<Vec<Box<dyn Fn()>>>,
}

impl Section {
    pub fn new(store: &Store) -> Rc<Self> {
        let style = store.get().keys.style;
        let heading = label("", "group-title");
        heading.set_wrap(false);
        let changed = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        changed.append(&marker());
        let changed_label = label("", "group-title");
        changed_label.set_wrap(false);
        changed_label.add_css_class("changed-note");
        changed.append(&changed_label);
        let as_came = label("EVERY KEY AS IT CAME", "group-title");
        as_came.set_wrap(false);
        let only_mine = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let reset = gtk::Button::with_label("Put every key back");
        let line = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["keys-heading", "row"])
            .build();
        line.append(&heading);
        line.append(&changed);
        line.append(&as_came);
        let mine_label = label("Show only my changes", "mine-label");
        mine_label.set_hexpand(true);
        mine_label.set_xalign(1.0);
        line.append(&mine_label);
        line.append(&only_mine);
        only_mine.update_relation(&[gtk::accessible::Relation::LabelledBy(&[mine_label
            .upcast_ref::<gtk::Accessible>(
        )])]);
        line.append(&reset);

        let find = gtk::Entry::builder()
            .placeholder_text("Find a key by what it does")
            .hexpand(true)
            .css_classes(["find"])
            .build();
        find.update_property(&[gtk::accessible::Property::Label(
            "Find a key by what it does",
        )]);
        let find_keys = gtk::Button::builder()
            .hexpand(true)
            .visible(false)
            .css_classes(["find-keys"])
            .build();
        let toggle_inside = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        toggle_inside.append(&gtk::Image::from_icon_name(
            "slipstream-input-keyboard-symbolic",
        ));
        toggle_inside.append(&gtk::Label::new(Some("Press keys")));
        let find_toggle = gtk::ToggleButton::builder()
            .child(&toggle_inside)
            .focus_on_click(false)
            .css_classes(["cap", "find-toggle"])
            .build();
        find_toggle.set_tooltip_text(Some("Find a key by pressing it"));
        let find_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["findbox"])
            .build();
        find_box.append(&gtk::Image::from_icon_name(
            "slipstream-system-search-symbolic",
        ));
        find_box.append(&find);
        find_box.append(&find_keys);
        find_box.append(&find_toggle);

        let tabs = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(6)
            .row_spacing(6)
            .max_children_per_line(12)
            .valign(gtk::Align::Center)
            .build();
        let readout = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .halign(gtk::Align::End)
            .css_classes(["readout"])
            .build();
        let holding = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["holding"])
            .build();
        let while_holding = label("WHILE HOLDING", "group-title");
        while_holding.set_wrap(false);
        holding.append(&while_holding);
        holding.append(&tabs);
        holding.append(&readout);

        let map = gtk::Grid::builder()
            .column_homogeneous(true)
            .row_homogeneous(true)
            .css_classes(["keymap"])
            .build();
        map.update_property(&[gtk::accessible::Property::Label("Keyboard map")]);

        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .css_classes(["card", "keys-card"])
            .build();
        card.append(&find_box);
        card.append(&holding);
        card.append(&map);
        card.append(&legend());

        let pinned = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["pinned"])
            .build();
        pinned.append(&line);
        pinned.append(&card);

        let place = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        root.append(&place);
        root.append(&list);

        let toast_text = label("", "toast-text");
        let undo = gtk::Button::with_label("Undo");
        let toast = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(14)
            .visible(false)
            .css_classes(["toast"])
            .build();
        toast.append(&toast_text);
        toast.append(&undo);
        toast.update_property(&[gtk::accessible::Property::Label("Key changed")]);

        let section = Rc::new_cyclic(|me| Section {
            me: me.clone(),
            store: store.clone(),
            state: RefCell::new(State {
                style,
                layer: TABS[0].to_string(),
                ..State::default()
            }),
            root,
            place,
            pinned,
            list,
            heading,
            changed,
            changed_label,
            as_came,
            reset: reset.clone(),
            find: find.clone(),
            find_keys: find_keys.clone(),
            find_toggle: find_toggle.clone(),
            tabs,
            readout,
            map,
            toast,
            toast_text,
            toast_turn: Cell::new(0),
            scroll: RefCell::default(),
            overlay: RefCell::default(),
            shown: RefCell::default(),
            focus_next: RefCell::default(),
            to_top: Cell::new(false),
            hooks: RefCell::default(),
        });

        let me = Rc::downgrade(&section);
        only_mine.connect_active_notify(move |switch| {
            if let Some(me) = me.upgrade() {
                me.state.borrow_mut().only_mine = switch.is_active();
                me.to_top.set(true);
                me.render();
            }
        });
        let me = Rc::downgrade(&section);
        reset.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.put_all_back();
            }
        });
        let me = Rc::downgrade(&section);
        find.connect_changed(move |find| {
            if let Some(me) = me.upgrade() {
                me.state.borrow_mut().query = find.text().trim().to_lowercase();
                me.to_top.set(true);
                me.render_list();
            }
        });
        let me = Rc::downgrade(&section);
        find_toggle.connect_toggled(move |toggle| {
            if let Some(me) = me.upgrade() {
                me.find_by_keys(toggle.is_active());
            }
        });
        let me = Rc::downgrade(&section);
        find_keys.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.find_toggle.set_active(false);
            }
        });
        let me = Rc::downgrade(&section);
        undo.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.undo();
            }
        });
        section.reload();
        section.render();
        section
    }

    /// The part of the page in the list's place.
    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Runs `hook` after every change to a key.
    pub fn on_change(&self, hook: impl Fn() + 'static) {
        self.hooks.borrow_mut().push(Box::new(hook));
    }

    /// `page` with the find field and map pinned at the top of the window while the list
    /// scrolls under them, and room for the line that says what changed.
    pub fn hold_in_place(self: &Rc<Self>, page: &gtk::Box) -> gtk::Widget {
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(page));
        overlay.add_overlay(&self.pinned);
        overlay.add_overlay(&self.toast);
        *self.overlay.borrow_mut() = overlay.downgrade();
        let me = Rc::downgrade(self);
        overlay.connect_get_child_position(move |overlay, child| {
            me.upgrade()?.position(overlay, child)
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |controller, key, keycode, state| {
            me.upgrade().map_or(gtk::glib::Propagation::Proceed, |me| {
                me.key_pressed(controller, key, keycode, state)
            })
        });
        overlay.add_controller(keys);

        // Scrolling moves the pinned block along, and focus moving down the list keeps the
        // focused row out from under it.
        let me = Rc::downgrade(self);
        overlay.connect_map(move |overlay| {
            let Some(me) = me.upgrade() else { return };
            if me.scroll.borrow().is_none()
                && let Some(scroller) = overlay
                    .ancestor(gtk::ScrolledWindow::static_type())
                    .and_downcast::<gtk::ScrolledWindow>()
            {
                let adjustment = scroller.vadjustment();
                let weak = overlay.downgrade();
                adjustment.connect_value_changed(move |_| {
                    if let Some(overlay) = weak.upgrade() {
                        overlay.queue_allocate();
                    }
                });
                *me.scroll.borrow_mut() = Some(adjustment);
                if let Some(window) = overlay.root().and_downcast::<gtk::Window>() {
                    let me = Rc::downgrade(&me);
                    window.connect_focus_widget_notify(move |window| {
                        if let (Some(me), Some(focus)) = (me.upgrade(), GtkWindowExt::focus(window))
                            && focus.is_ancestor(&me.list)
                        {
                            // The whole row comes into sight, not just the part focused.
                            let mut row = focus.clone();
                            while !row.has_css_class("krow")
                                && let Some(parent) = row.parent()
                                && parent != *me.list.upcast_ref::<gtk::Widget>()
                            {
                                row = parent;
                            }
                            gtk::glib::idle_add_local_once(move || me.reveal(&row));
                        }
                    });
                }
            }
        });
        // Leaving the page stops any change half made, and gives the window's keys back.
        let me = Rc::downgrade(self);
        overlay.connect_unmap(move |_| {
            if let Some(me) = me.upgrade() {
                me.find_toggle.set_active(false);
                if me.state.borrow().changing.is_some() {
                    me.cancel();
                }
            }
        });
        overlay.upcast()
    }

    /// Where the pinned block and the toast go: the block in its place in the page until the
    /// page scrolls past it, then held at the top until the list ends; the toast at the foot.
    fn position(&self, overlay: &gtk::Overlay, child: &gtk::Widget) -> Option<gtk::gdk::Rectangle> {
        let (top, seen) = self
            .scroll
            .borrow()
            .as_ref()
            .map_or((0.0, overlay.height() as f64), |it| {
                (it.value(), it.page_size())
            });
        if child == self.pinned.upcast_ref::<gtk::Widget>() {
            let place = self.place.compute_bounds(overlay)?;
            let end = self.root.compute_bounds(overlay)?;
            let width = place.width() as i32;
            let (_, height, ..) = self.pinned.measure(gtk::Orientation::Vertical, width);
            if self.place.height_request() != height {
                let place = self.place.downgrade();
                gtk::glib::idle_add_local_once(move || {
                    if let Some(place) = place.upgrade() {
                        place.set_height_request(height);
                    }
                });
            }
            let lowest = (end.y() + end.height()) as f64 - height as f64;
            let y = (top.min(lowest)).max(place.y() as f64);
            return Some(gtk::gdk::Rectangle::new(
                place.x() as i32,
                y as i32,
                width,
                height,
            ));
        }
        let (_, width, ..) = child.measure(gtk::Orientation::Horizontal, -1);
        let width = width.min(overlay.width() - 32);
        let (_, height, ..) = child.measure(gtk::Orientation::Vertical, width);
        let y = (top + seen) as i32 - height - 18;
        Some(gtk::gdk::Rectangle::new(
            (overlay.width() - width) / 2,
            y,
            width,
            height,
        ))
    }

    /// Scrolls so `widget`, in the list, is clear of the pinned block and in sight.
    fn reveal(&self, widget: &gtk::Widget) {
        let Some(overlay) = self.overlay.borrow().upgrade() else {
            return;
        };
        let (Some(adjustment), Some(bounds)) = (
            self.scroll.borrow().clone(),
            widget.compute_bounds(&overlay),
        ) else {
            return;
        };
        let cover = self.pinned.height() as f64 + 8.0;
        let (y, height) = (bounds.y() as f64, bounds.height() as f64);
        let (top, seen) = (adjustment.value(), adjustment.page_size());
        if y < top + cover || y + height > top + seen {
            adjustment.set_value(y - cover);
        }
    }

    fn reload(&self) {
        let style = self.state.borrow().style;
        self.state.borrow_mut().rows = key_list::read(style);
    }

    /// Shows `style`'s keys, after the style changed.
    pub fn show_style(&self, style: KeyStyle) {
        self.find_toggle.set_active(false);
        if self.state.borrow().changing.is_some() {
            self.give_keys_back();
        }
        {
            let mut state = self.state.borrow_mut();
            state.style = style;
            state.changing = None;
            state.picked = None;
            state.found = None;
            state.layer = TABS[0].to_string();
            state.undo = None;
        }
        self.toast.set_visible(false);
        self.reload();
        self.render();
    }

    fn render(&self) {
        self.render_heading();
        self.render_find();
        self.render_tabs();
        self.render_readout();
        self.render_map();
        self.render_list();
    }

    fn render_heading(&self) {
        let style = self.state.borrow().style;
        let count = self.store.get().keys.changes_in(style).count();
        self.heading.set_text(&style.label().to_uppercase());
        self.changed.set_visible(count > 0);
        self.as_came.set_visible(count == 0);
        self.changed_label.set_text(&match count {
            1 => "1 KEY CHANGED".to_string(),
            count => format!("{count} KEYS CHANGED"),
        });
        self.reset.set_sensitive(count > 0);
    }

    fn render_find(&self) {
        let state = self.state.borrow();
        self.find.set_visible(!state.by_keys);
        self.find_keys.set_visible(state.by_keys);
        let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let says = match (&state.found, state.rows.as_ref()) {
            (Some(found), Some(rows)) => {
                inside.append(&cap(&keymap::cap(found), &[]));
                match bind_at(rows, found) {
                    Some(bind) => {
                        row_of(rows, &bind.id).map_or(String::new(), |(_, row)| sentence(&row.does))
                    }
                    None if is_kept(rows, found) => {
                        "is kept for typing, screen readers and games".to_string()
                    }
                    None => "is free".to_string(),
                }
            }
            _ => "Press the keys you want to look up. Esc stops.".to_string(),
        };
        let says = gtk::Label::builder()
            .label(&says)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        inside.append(&says);
        self.find_keys.set_child(Some(&inside));
    }

    fn render_tabs(&self) {
        while let Some(child) = self.tabs.first_child() {
            self.tabs.remove(&child);
        }
        let state = self.state.borrow();
        let mut ids: Vec<String> = TABS.iter().map(|tab| tab.to_string()).collect();
        let mut marked: Vec<String> = Vec::new();
        for row in state
            .rows
            .iter()
            .flat_map(|rows| rows.groups.iter())
            .flat_map(|g| &g.rows)
        {
            for key in row.keys.iter().filter(|key| key.changed && !key.off()) {
                let held = held_of(key);
                if !ids.contains(&held) && !held.is_empty() {
                    ids.push(held.clone());
                }
                marked.push(held);
            }
        }
        if !ids.contains(&state.layer) {
            ids.push(state.layer.clone());
        }
        for id in ids {
            let shown = match held_label(&id) {
                held if held.is_empty() => "No key".to_string(),
                held => held,
            };
            let mut classes = vec!["tab"];
            if id == state.layer {
                classes.push("on");
            }
            if marked.contains(&id) {
                classes.push("moved");
            }
            let tab = cap(&shown, &classes);
            let tab = gtk::Button::builder()
                .child(&tab)
                .css_classes(["tab-button"])
                .halign(gtk::Align::Start)
                .focus_on_click(false)
                .build();
            tab.update_property(&[gtk::accessible::Property::Label(&format!(
                "While holding {shown}"
            ))]);
            let me = self.weak();
            tab.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    let mut state = me.state.borrow_mut();
                    state.layer = id.clone();
                    if matches!(state.picked, Some(Picked::Key(_))) {
                        state.picked = None;
                    }
                    drop(state);
                    me.render_tabs();
                    me.render_readout();
                    me.render_map();
                }
            });
            self.tabs.append(&tab);
            // The tab is the stop for Tab, not the place the list puts it in.
            if let Some(holder) = tab.parent() {
                holder.set_focusable(false);
            }
        }
    }

    fn render_readout(&self) {
        while let Some(child) = self.readout.first_child() {
            self.readout.remove(&child);
        }
        let state = self.state.borrow();
        let (caps, text, class): (Vec<String>, String, &str) =
            match (&state.changing, &state.picked) {
                (Some(changing), _) => match &changing.stage {
                    Stage::Clash { label, .. } => (
                        vec![label.clone()],
                        "is taken. Glowing keys are free.".into(),
                        "clash",
                    ),
                    Stage::Listen(_) if changing.key.set => {
                        (vec![], "Choose the key to hold, in the row.".into(), "lit")
                    }
                    Stage::Listen(_) => (
                        vec![],
                        "Pick a glowing key, or press the new keys.".into(),
                        "lit",
                    ),
                },
                (None, Some(Picked::Key(chord))) => {
                    let rows = state.rows.as_ref();
                    match rows.and_then(|rows| bind_at(rows, chord)) {
                        Some(bind) => (
                            vec![keymap::cap(chord)],
                            rows.and_then(|rows| row_of(rows, &bind.id))
                                .map_or(String::new(), |(_, row)| sentence(&row.does)),
                            "",
                        ),
                        None if rows.is_some_and(|rows| is_kept(rows, chord)) => (
                            vec![],
                            "Kept for typing, screen readers and games.".into(),
                            "muted",
                        ),
                        None => (vec![keymap::cap(chord)], "is free.".into(), "muted"),
                    }
                }
                (None, Some(Picked::Row(at))) => {
                    match state.rows.as_ref().and_then(|rows| row_at(rows, *at)) {
                        Some(row) => (
                            row.keys
                                .iter()
                                .filter(|key| !key.off())
                                .map(|key| key.label.clone())
                                .chain(row.fixed.iter().cloned())
                                .collect(),
                            sentence(&row.does),
                            "",
                        ),
                        None => (vec![], String::new(), "muted"),
                    }
                }
                (None, None) => (vec![], "Pick a key to see what it does.".into(), "muted"),
            };
        for shown in caps {
            self.readout.append(&cap(&shown, &[]));
        }
        let text = label(&text, "readout-text");
        if !class.is_empty() {
            text.add_css_class(class);
        }
        text.set_wrap(false);
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        self.readout.append(&text);
        self.readout
            .update_property(&[gtk::accessible::Property::Label(&text.text())]);
    }

    fn render_map(&self) {
        let me = self.weak();
        let look = {
            let state = self.state.borrow();
            let looks: Vec<keymap::Look> = keymap::ROWS
                .iter()
                .flat_map(|keys| keys.iter())
                .map(|map_key| self.look(&state, map_key))
                .collect();
            let mut looks = looks.into_iter();
            move |_: &'static MapKey| looks.next().unwrap_or_default()
        };
        keymap::fill(&self.map, look, move |map_key| {
            if let Some(me) = me.upgrade() {
                me.map_pressed(map_key);
            }
        });
    }

    /// How `map_key` looks with the held keys on the map.
    fn look(&self, state: &State, map_key: &MapKey) -> keymap::Look {
        let mut look = keymap::Look::default();
        match map_key.kind {
            Kind::Inert => {
                look.classes.push("inert");
                look.says = map_key.legend.to_string();
            }
            Kind::Held => {
                let held = state.layer.split('+').any(|part| part == map_key.name);
                look.classes.push("held-key");
                if held {
                    look.classes.push("held");
                    look.short = "held".to_string();
                }
                look.says = format!(
                    "{}, {}",
                    map_key.legend,
                    if held { "held" } else { "not held" }
                );
            }
            Kind::Key => {
                let Some(rows) = state.rows.as_ref() else {
                    return look;
                };
                let chord = chord(&state.layer, map_key.name);
                let shown = keymap::cap(&chord);
                let changing = state.changing.as_ref();
                if let Some(bind) = bind_at(rows, &chord) {
                    look.classes.push("on");
                    if bind.moved {
                        look.classes.push("moved");
                    }
                    look.short = bind.short.clone();
                    let key = key_for(rows, &bind.id, &chord);
                    look.locked = key.is_some_and(|key| key.locked);
                    let does = row_of(rows, &bind.id)
                        .map_or(String::new(), |(_, row)| sentence(&row.does));
                    look.says = format!(
                        "{shown}, {does}{}{}",
                        if bind.moved { ", changed by you" } else { "" },
                        if look.locked { ", always works" } else { "" }
                    );
                    let ringed = match (changing, &state.picked) {
                        (Some(changing), _) => {
                            bind.id == changing.key.id
                                && (changing.key.set || changing.key.now == chord)
                        }
                        (None, Some(Picked::Row(at))) => row_at(rows, *at)
                            .is_some_and(|row| row.keys.iter().any(|key| key.id == bind.id)),
                        (None, Some(Picked::Key(picked))) => *picked == chord,
                        (None, None) => false,
                    };
                    if ringed {
                        look.classes.push("ring");
                    }
                } else if is_kept(rows, &chord) {
                    look.classes.push("kept");
                    look.says = format!("{shown}, kept for typing, screen readers and games");
                } else {
                    if changing.is_some_and(|changing| !changing.key.set) {
                        look.classes.push("glow");
                    }
                    if state.picked == Some(Picked::Key(chord.clone())) {
                        look.classes.push("ring");
                    }
                    look.says = format!("{shown}, free");
                }
                if let Some(Changing {
                    stage: Stage::Clash { now, .. },
                    ..
                }) = changing
                    && *now == chord
                {
                    look.classes.push("hit");
                }
            }
        }
        look
    }

    fn map_pressed(self: &Rc<Self>, map_key: &'static MapKey) {
        let layer = self.state.borrow().layer.clone();
        if map_key.kind == Kind::Held {
            self.state.borrow_mut().layer = keymap::toggle_held(&layer, map_key.name);
            self.render_tabs();
            self.render_readout();
            self.render_map();
            return;
        }
        let chord = chord(&layer, map_key.name);
        let changing = self.state.borrow().changing.clone();
        match changing {
            Some(changing) if !changing.key.set => self.attempt(&chord),
            Some(_) => {}
            None => {
                self.state.borrow_mut().picked = Some(Picked::Key(chord.clone()));
                self.render_readout();
                self.render_map();
                self.render_list();
                self.go_to_key(&chord);
            }
        }
    }

    /// Scrolls the list to the row of the key `chord`, if it has one.
    fn go_to_key(&self, chord: &str) {
        let at = {
            let state = self.state.borrow();
            let rows = state.rows.as_ref();
            rows.and_then(|rows| bind_at(rows, chord))
                .and_then(|bind| rows.and_then(|rows| row_of(rows, &bind.id)))
                .map(|(at, _)| at)
        };
        let widget = at.and_then(|at| {
            self.shown
                .borrow()
                .iter()
                .find(|(shown, _)| *shown == at)
                .map(|(_, widget)| widget.clone())
        });
        if let Some(widget) = widget {
            let me = self.weak();
            gtk::glib::idle_add_local_once(move || {
                if let Some(me) = me.upgrade() {
                    me.reveal(&widget);
                }
            });
        }
    }

    fn render_list(&self) {
        // The list is built again: the row with focus keeps it, and the list keeps its place.
        let focused = self
            .root
            .root()
            .and_then(|root| root.focus())
            .and_then(|focus| {
                self.shown
                    .borrow()
                    .iter()
                    .find(|(_, widget)| focus.is_ancestor(widget) || focus == *widget)
                    .map(|(at, _)| *at)
            });
        let mut kept = self.scroll.borrow().as_ref().map(|it| it.value());
        // A list filtered afresh starts just under the pinned block, not hidden beneath it.
        if self.to_top.take()
            && let Some(overlay) = self.overlay.borrow().upgrade()
            && let Some(place) = self.place.compute_bounds(&overlay)
        {
            kept = kept.map(|kept| kept.min(place.y() as f64));
        }
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.shown.borrow_mut().clear();
        self.fill_list();
        if let Some(at) = focused
            && self.focus_next.borrow().is_none()
        {
            let pick = self
                .shown
                .borrow()
                .iter()
                .find(|(shown, _)| *shown == at)
                .and_then(|(_, widget)| widget.first_child());
            *self.focus_next.borrow_mut() = pick;
        }
        let focus = self.focus_next.borrow_mut().take();
        let scroll = self.scroll.borrow().clone();
        gtk::glib::idle_add_local_once(move || {
            if let (Some(scroll), Some(kept)) = (scroll, kept) {
                scroll.set_value(kept);
            }
            if let Some(focus) = focus {
                focus.grab_focus();
            }
        });
    }

    fn fill_list(&self) {
        let state = self.state.borrow();
        let Some(rows) = state.rows.as_ref() else {
            let card = group(&self.list, "Keys in this style");
            row(
                &card,
                "The list of keys isn't available",
                Some("Slipstream's own list of keys, Super+/, still shows every one."),
                &gtk::Box::new(gtk::Orientation::Horizontal, 0),
            );
            return;
        };
        let found_id = state
            .found
            .as_ref()
            .filter(|_| state.by_keys)
            .and_then(|found| bind_at(rows, found))
            .map(|bind| bind.id.clone());
        let partner = match &state.changing {
            Some(Changing {
                stage: Stage::Clash { other_id, .. },
                ..
            }) => Some(other_id.clone()),
            _ => None,
        };
        let mut any = false;
        for (g, group_rows) in rows.groups.iter().enumerate() {
            let wanted = |row: &Row, at: At| -> bool {
                let busy = state.changing.as_ref().is_some_and(|c| c.at == at)
                    || partner
                        .as_ref()
                        .is_some_and(|id| row.keys.iter().any(|key| key.id == *id));
                if busy {
                    return true;
                }
                if state.only_mine && !row.keys.iter().any(|key| key.changed) {
                    return false;
                }
                if state.by_keys {
                    return match (&state.found, &found_id) {
                        (_, Some(id)) => row.keys.iter().any(|key| key.id == *id),
                        (Some(_), None) => false,
                        (None, None) => true,
                    };
                }
                state.query.is_empty() || matches(row, &state.query)
            };
            let changeable: Vec<(At, &Row)> = group_rows
                .rows
                .iter()
                .enumerate()
                .map(|(r, row)| ((g, r), row))
                .filter(|(at, row)| !row.keys.is_empty() && wanted(row, *at))
                .collect();
            let fixed: Vec<&Row> = group_rows
                .rows
                .iter()
                .enumerate()
                .filter(|(r, row)| row.keys.is_empty() && wanted(row, (g, *r)))
                .map(|(_, row)| row)
                .collect();
            if changeable.is_empty() && fixed.is_empty() {
                continue;
            }
            any = true;
            let card = group(&self.list, &group_rows.title);
            for (at, row) in changeable {
                let widget = self.row_widget(&state, at, row, partner.as_deref());
                card.append(&widget);
                self.shown.borrow_mut().push((at, widget));
            }
            if !fixed.is_empty() {
                card.append(&fixed_block(&fixed));
            }
        }
        if !any {
            let text = match (&state.found, state.by_keys) {
                (Some(found), true) if is_kept(rows, found) => format!(
                    "{} is kept for typing, screen readers and games.",
                    keymap::cap(found)
                ),
                (Some(found), true) => format!("Nothing uses {}. It's free.", keymap::cap(found)),
                _ if state.only_mine => "You haven't changed any key in this style.".to_string(),
                _ => format!("Nothing here does \u{201c}{}\u{201d}.", state.query),
            };
            let card = gtk::Box::builder().css_classes(["card", "empty"]).build();
            card.append(&label(&text, "row-sub"));
            self.list.append(&card);
        }
    }

    /// The row for what `row` does, at `at`: in the middle of a change, or as it is.
    fn row_widget(&self, state: &State, at: At, row: &Row, partner: Option<&str>) -> gtk::Widget {
        let outer = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["krow"])
            .build();
        match state.changing.as_ref().filter(|changing| changing.at == at) {
            Some(changing) if changing.key.set => self.set_row(&outer, row, changing),
            Some(changing) => match &changing.stage {
                Stage::Listen(refused) => {
                    self.listen_row(&outer, row, changing, refused.as_deref())
                }
                Stage::Clash { .. } => self.clash_row(&outer, row, changing),
            },
            None => {
                let picked = state.picked == Some(Picked::Row(at))
                    || matches!(&state.picked, Some(Picked::Key(chord))
                        if state.rows.as_ref().and_then(|rows| bind_at(rows, chord))
                            .is_some_and(|bind| row.keys.iter().any(|key| key.id == bind.id)));
                if picked {
                    outer.add_css_class("lit");
                }
                let partner = partner.is_some_and(|id| row.keys.iter().any(|key| key.id == id));
                self.plain_row(&outer, at, row, partner);
            }
        }
        fold_when_narrow(&outer)
    }

    fn plain_row(&self, outer: &gtk::Box, at: At, row: &Row, partner: bool) {
        let all_locked = row.keys.iter().all(|key| key.locked);
        let sub = if partner {
            Some(("This is the key in the way.".to_string(), "partner"))
        } else if all_locked {
            Some(("Always works, so you can always get out.".to_string(), ""))
        } else if let Some(locked) = row.keys.iter().find(|key| key.locked) {
            Some((
                format!("{} always works, so you can always get out.", locked.label),
                "",
            ))
        } else if row.does.starts_with("zoom the screen") {
            Some(("Super and the scroll wheel zoom too.".to_string(), ""))
        } else {
            None
        };
        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let title_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if all_locked {
            title_line.append(&lock_icon());
        }
        title_line.append(&label(&sentence(&row.does), "row-title"));
        text.append(&title_line);
        if let Some((sub, class)) = &sub {
            let sub = label(sub, "row-sub");
            if !class.is_empty() {
                sub.add_css_class(class);
            }
            text.append(&sub);
        }
        let pick = gtk::Button::builder()
            .child(&text)
            .hexpand(true)
            .css_classes(["row-pick"])
            .build();
        pick.update_property(&[gtk::accessible::Property::Label(&sentence(&row.does))]);
        let me = self.weak();
        pick.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.pick_row(at);
            }
        });
        outer.append(&pick);

        if let Some(first) = row.keys.iter().find(|key| !key.locked) {
            let change = gtk::Button::with_label("Change");
            change.add_css_class("hov");
            change.update_property(&[gtk::accessible::Property::Label(&format!(
                "Change the keys for {}",
                row.does
            ))]);
            let (me, key) = (self.weak(), first.clone());
            change.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.start(at, &key);
                }
            });
            outer.append(&change);
        }
        let changed: Vec<&Key> = row.keys.iter().filter(|key| key.changed).collect();
        if !changed.is_empty() {
            let was = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let was_label = label("was", "row-sub");
            was_label.set_wrap(false);
            was.append(&was_label);
            for key in &changed {
                was.append(&cap(&key.was_label, &["was"]));
            }
            outer.append(&was);
            let back = gtk::Button::with_label("Put back");
            let (me, keys) = (
                self.weak(),
                changed.iter().map(|k| (*k).clone()).collect::<Vec<_>>(),
            );
            let does = row.does.clone();
            back.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.put_back(&does, &keys);
                }
            });
            outer.append(&back);
        }
        let caps = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["caps"])
            .build();
        for fixed in &row.fixed {
            if fixed == "Super" {
                let tap = label("tap", "row-sub");
                tap.set_wrap(false);
                caps.append(&tap);
            }
            caps.append(&cap(fixed, &[]));
        }
        for key in &row.keys {
            let shown = if key.off() { "Off" } else { &key.label };
            let mut classes = Vec::new();
            if key.changed {
                classes.push("moved");
            }
            if key.off() {
                classes.push("off");
            }
            if key.locked {
                let locked = cap(shown, &classes);
                locked.prepend(&lock_icon());
                caps.append(&locked);
                continue;
            }
            let button = gtk::Button::builder()
                .child(&cap(shown, &classes))
                .css_classes(["cap-button"])
                .build();
            let says = format!("Change {shown}");
            button.set_tooltip_text(Some(&says));
            button.update_property(&[gtk::accessible::Property::Label(&says)]);
            let (me, key) = (self.weak(), key.clone());
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.start(at, &key);
                }
            });
            caps.append(&button);
        }
        outer.append(&caps);
    }

    fn listen_row(&self, outer: &gtk::Box, row: &Row, changing: &Changing, refused: Option<&str>) {
        outer.add_css_class("lit");
        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        let ask = gtk::Button::builder()
            .label(format!("Press the new keys for {}", row.does))
            .css_classes(["listen"])
            .build();
        text.append(&ask);
        text.append(&say_or_refuse("Or pick a glowing key on the map.", refused));
        text.set_hexpand(true);
        outer.append(&text);
        if !changing.key.off() {
            let off = gtk::Button::with_label("Turn it off");
            let me = self.weak();
            off.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.turn_off();
                }
            });
            outer.append(&off);
        }
        outer.append(&self.cancel_button());
        let caps = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        caps.append(&cap(&shown(&changing.key), &[]));
        caps.append(&arrow());
        caps.append(&cap("…", &["new"]));
        outer.append(&caps);
        *self.focus_next.borrow_mut() = Some(ask.upcast());
    }

    fn set_row(&self, outer: &gtk::Box, row: &Row, changing: &Changing) {
        outer.add_css_class("lit");
        let key = &changing.key;
        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        text.set_hexpand(true);
        text.append(&label(
            &format!("Hold which key for {}?", row.does),
            "row-title",
        ));
        let note = if key.was_label.contains("← → ↑ ↓") {
            "The four arrows move together."
        } else if key.was_label.contains("1–9") {
            "All nine numbers move together."
        } else {
            "These keys move together."
        };
        let refused = match &changing.stage {
            Stage::Listen(refused) => refused.as_deref(),
            Stage::Clash { .. } => None,
        };
        text.append(&say_or_refuse(note, refused));
        outer.append(&text);
        outer.append(&self.cancel_button());
        let held = held_of(key);
        let mut offered: Vec<String> = SET_HELD.iter().map(|held| held.to_string()).collect();
        if !key.off() && !offered.contains(&held) {
            offered.push(held.clone());
        }
        let options = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let mut first: Option<gtk::Widget> = None;
        for option in offered {
            let now = !key.off() && option == held;
            let shown = held_label(&option);
            let button = gtk::Button::builder()
                .child(&cap(&shown, if now { &["on"] } else { &[] }))
                .css_classes(["cap-button"])
                .build();
            button.update_property(&[gtk::accessible::Property::Label(&format!("Hold {shown}"))]);
            if now || first.is_none() {
                first = Some(button.clone().upcast());
            }
            let me = self.weak();
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.attempt(&option);
                }
            });
            options.append(&button);
        }
        options.append(&label("+", "row-sub"));
        let together = key
            .was_label
            .replace(&format!("{}+", held_label(&key.was)), "");
        options.append(&cap(&together, &[]));
        outer.append(&options);
        *self.focus_next.borrow_mut() = first;
    }

    fn clash_row(&self, outer: &gtk::Box, row: &Row, changing: &Changing) {
        let Stage::Clash {
            label: taken,
            other_does,
            ..
        } = &changing.stage
        else {
            return;
        };
        outer.add_css_class("clash");
        let other = sentence(other_does);
        let inside = gtk::Box::new(gtk::Orientation::Vertical, 9);
        inside.set_hexpand(true);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label(&sentence(&row.does), "row-title");
        title.set_hexpand(true);
        top.append(&title);
        top.append(&cap(&shown(&changing.key), &[]));
        top.append(&arrow());
        top.append(&cap(taken, &["hit"]));
        inside.append(&top);
        let alert = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(7)
            .css_classes(["alert"])
            .build();
        alert.append(&gtk::Image::from_icon_name(
            "slipstream-dialog-warning-symbolic",
        ));
        let said = gtk::Label::builder()
            .use_markup(true)
            .wrap(true)
            .xalign(0.0)
            .label(format!(
                "{} already belongs to <b>{}</b>.",
                gtk::glib::markup_escape_text(taken),
                gtk::glib::markup_escape_text(&other)
            ))
            .css_classes(["clash-text"])
            .build();
        alert.append(&said);
        alert.update_property(&[gtk::accessible::Property::Label(&format!(
            "{taken} already belongs to {other}."
        ))]);
        inside.append(&alert);
        let choices = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let mut first: Option<gtk::Widget> = None;
        if !changing.key.off() {
            let swap = choice("Swap them", &format!("{other} gets {}", changing.key.label));
            let me = self.weak();
            swap.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.settle(true);
                }
            });
            first.get_or_insert(swap.clone().upcast());
            choices.append(&swap);
        }
        let take = choice("Take it", &format!("{other} has no key"));
        let me = self.weak();
        take.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.settle(false);
            }
        });
        first.get_or_insert(take.clone().upcast());
        choices.append(&take);
        let retry = gtk::Button::with_label("Try other keys");
        let me = self.weak();
        retry.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.listen_again(None);
            }
        });
        choices.append(&retry);
        choices.set_hexpand(true);
        let cancel = self.cancel_button();
        cancel.set_halign(gtk::Align::End);
        inside.append(&row_box::RowBox::new(&choices, &cancel));
        outer.append(&inside);
        *self.focus_next.borrow_mut() = first;
    }

    fn cancel_button(&self) -> gtk::Button {
        let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        inside.append(&gtk::Label::new(Some("Cancel")));
        inside.append(&cap("Esc", &["small"]));
        let cancel = gtk::Button::builder()
            .child(&inside)
            .css_classes(["text-button"])
            .build();
        cancel.update_property(&[gtk::accessible::Property::Label("Cancel")]);
        let me = self.weak();
        cancel.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.cancel();
            }
        });
        cancel
    }

    fn weak(&self) -> std::rc::Weak<Self> {
        self.me.clone()
    }

    fn pick_row(&self, at: At) {
        {
            let mut state = self.state.borrow_mut();
            if let Some(key) = state
                .rows
                .as_ref()
                .and_then(|rows| row_at(rows, at))
                .and_then(|row| row.keys.first())
            {
                let held = held_of(key);
                if !held.is_empty() {
                    state.layer = held;
                }
            }
            state.picked = Some(Picked::Row(at));
        }
        self.render();
    }

    /// Starts changing `key`, in the row at `at`.
    fn start(&self, at: At, key: &Key) {
        if key.locked {
            return;
        }
        self.find_toggle.set_active(false);
        {
            let mut state = self.state.borrow_mut();
            let held = held_of(key);
            if !held.is_empty() {
                state.layer = held;
            }
            state.picked = None;
            state.changing = Some(Changing {
                at,
                key: key.clone(),
                stage: Stage::Listen(None),
            });
        }
        // While keys are pressed for it the window takes every key, Slipstream's own included.
        if !key.set
            && let Some(toplevel) = toplevel(&self.root)
        {
            toplevel.inhibit_system_shortcuts(None::<&gtk::gdk::Event>);
        }
        self.render();
    }

    fn give_keys_back(&self) {
        if let Some(toplevel) = toplevel(&self.root) {
            toplevel.restore_system_shortcuts();
        }
    }

    fn cancel(&self) {
        self.state.borrow_mut().changing = None;
        self.give_keys_back();
        self.render();
    }

    fn listen_again(&self, refused: Option<String>) {
        if let Some(changing) = self.state.borrow_mut().changing.as_mut() {
            changing.stage = Stage::Listen(refused);
        }
        self.render();
    }

    /// Asks the compositor about moving the key being changed onto `now`.
    fn attempt(&self, now: &str) {
        let (style, changing) = {
            let state = self.state.borrow();
            let Some(changing) = state.changing.clone() else {
                return;
            };
            (state.style, changing)
        };
        let key = &changing.key;
        let name = sentence(&self.does_at(changing.at));
        match key_list::check(style, &key.id, &key.was, now) {
            None => self.listen_again(Some(
                "Keys can't be checked, because Slipstream isn't installed.".to_string(),
            )),
            Some(Verdict::Refused(why)) => self.listen_again(Some(why)),
            Some(Verdict::Ok {
                now,
                label,
                warning,
            }) => {
                let said = match warning.is_empty() {
                    true => format!("{name} is now {label}."),
                    false => format!("{name} is now {label}. {warning}"),
                };
                self.commit(&[(key.id.clone(), key.was.clone(), now)], &said);
            }
            Some(Verdict::Clash {
                now,
                label,
                other_does,
                other_id,
                other_was,
            }) => {
                if let Some(changing) = self.state.borrow_mut().changing.as_mut() {
                    changing.stage = Stage::Clash {
                        now,
                        label,
                        other_does,
                        other_id,
                        other_was,
                    };
                }
                self.render();
            }
        }
    }

    /// Settles a clash: the other key gets this one's keys when `swap`, or none.
    fn settle(&self, swap: bool) {
        let Some(changing) = self.state.borrow().changing.clone() else {
            return;
        };
        let Stage::Clash {
            now,
            label,
            other_does,
            other_id,
            other_was,
        } = &changing.stage
        else {
            return;
        };
        let key = &changing.key;
        let name = sentence(&self.does_at(changing.at));
        let other = sentence(other_does);
        let (theirs, said) = match swap {
            true => (
                key.now.clone(),
                format!("Swapped: {name} is {label}, {other} is {}.", key.label),
            ),
            false => (
                String::new(),
                format!("{name} is now {label}. {other} has no key."),
            ),
        };
        self.commit(
            &[
                (key.id.clone(), key.was.clone(), now.clone()),
                (other_id.clone(), other_was.clone(), theirs),
            ],
            &said,
        );
    }

    fn turn_off(&self) {
        let Some(changing) = self.state.borrow().changing.clone() else {
            return;
        };
        let key = &changing.key;
        if key.off() {
            return;
        }
        let name = sentence(&self.does_at(changing.at));
        let said = format!("{name} is off. {} is free for your apps.", key.label);
        self.commit(&[(key.id.clone(), key.was.clone(), String::new())], &said);
    }

    fn put_back(&self, does: &str, keys: &[Key]) {
        let style = self.state.borrow().style;
        let before = self.store.get().keys.changes;
        self.store.change(|settings| {
            for key in keys {
                settings.keys.put_back(style, &key.id, &key.was);
            }
        });
        let was: Vec<&str> = keys.iter().map(|key| key.was_label.as_str()).collect();
        let said = format!("{} is back on {}.", sentence(does), was.join(" and "));
        self.changed(&said, before);
    }

    fn put_all_back(&self) {
        let style = self.state.borrow().style;
        let before = self.store.get().keys.changes;
        self.store
            .change(|settings| settings.keys.put_all_back(style));
        self.changed("Every key is back as it came.", before);
    }

    /// Moves each `(id, was, now)`, then says `said`.
    fn commit(&self, moves: &[(String, String, String)], said: &str) {
        let style = self.state.borrow().style;
        let before = self.store.get().keys.changes;
        self.store.change(|settings| {
            for (id, was, now) in moves {
                settings.keys.change_key(style, id, was, now);
            }
        });
        self.changed(said, before);
    }

    /// After a change: the window's keys back, the list read again, and a toast that can undo
    /// it, back to `before`.
    fn changed(&self, said: &str, before: Vec<KeyChange>) {
        let was_changing = self.state.borrow_mut().changing.take().is_some();
        if was_changing {
            self.give_keys_back();
        }
        self.state.borrow_mut().undo = Some(before);
        self.reload();
        self.render();
        self.show_toast(said);
        for hook in self.hooks.borrow().iter() {
            hook();
        }
    }

    fn undo(&self) {
        let Some(before) = self.state.borrow_mut().undo.take() else {
            return;
        };
        self.store
            .change(move |settings| settings.keys.changes = before);
        self.toast.set_visible(false);
        self.reload();
        self.render();
        for hook in self.hooks.borrow().iter() {
            hook();
        }
    }

    fn show_toast(&self, said: &str) {
        self.toast_text.set_text(said);
        self.toast.set_visible(true);
        self.toast
            .update_property(&[gtk::accessible::Property::Label(said)]);
        let turn = self.toast_turn.get() + 1;
        self.toast_turn.set(turn);
        let me = self.weak();
        let lasts = if said.len() > 60 { 14 } else { 9 };
        gtk::glib::timeout_add_local_once(std::time::Duration::from_secs(lasts), move || {
            if let Some(me) = me.upgrade()
                && me.toast_turn.get() == turn
            {
                me.toast.set_visible(false);
            }
        });
    }

    fn does_at(&self, at: At) -> String {
        self.state
            .borrow()
            .rows
            .as_ref()
            .and_then(|rows| row_at(rows, at))
            .map_or(String::new(), |row| row.does.clone())
    }

    /// Finding by pressing keys, or by name.
    fn find_by_keys(&self, on: bool) {
        if self.state.borrow().by_keys == on {
            return;
        }
        if on && self.state.borrow().changing.is_some() {
            self.cancel();
        }
        {
            let mut state = self.state.borrow_mut();
            state.by_keys = on;
            state.found = None;
            if !on && matches!(state.picked, Some(Picked::Key(_))) {
                state.picked = None;
            }
        }
        if let Some(toplevel) = toplevel(&self.root) {
            match on {
                true => toplevel.inhibit_system_shortcuts(None::<&gtk::gdk::Event>),
                false => toplevel.restore_system_shortcuts(),
            }
        }
        self.render();
        match on {
            true => self.find_keys.grab_focus(),
            false => self.find.grab_focus(),
        };
    }

    fn found(&self, spec: String) {
        {
            let mut state = self.state.borrow_mut();
            state.layer = spec
                .rsplit_once('+')
                .map_or(String::new(), |(held, _)| held.to_string());
            state.picked = Some(Picked::Key(spec.clone()));
            state.found = Some(spec);
        }
        self.to_top.set(true);
        self.render();
    }

    fn key_pressed(
        &self,
        controller: &gtk::EventControllerKey,
        key: gtk::gdk::Key,
        keycode: u32,
        state: gtk::gdk::ModifierType,
    ) -> gtk::glib::Propagation {
        use gtk::gdk::Key as K;
        use gtk::glib::Propagation::{Proceed, Stop};
        let changing = self.state.borrow().changing.clone();
        if let Some(changing) = changing {
            if is_plain(key, K::Escape, state) {
                self.cancel();
                return Stop;
            }
            if changing.key.set {
                return Proceed;
            }
            // While a clash is shown, the keys that move between its choices still do.
            let moving = [
                K::Tab,
                K::ISO_Left_Tab,
                K::Return,
                K::KP_Enter,
                K::space,
                K::Left,
                K::Right,
            ];
            let only_shift = !state.intersects(
                gtk::gdk::ModifierType::CONTROL_MASK
                    | gtk::gdk::ModifierType::ALT_MASK
                    | gtk::gdk::ModifierType::SUPER_MASK,
            );
            if matches!(changing.stage, Stage::Clash { .. }) && only_shift && moving.contains(&key)
            {
                return Proceed;
            }
            if is_plain(key, K::BackSpace, state) {
                self.turn_off();
                return Stop;
            }
            if let Some(spec) = pressed(controller, key, keycode, state) {
                self.attempt(&spec);
            }
            return Stop;
        }
        if self.state.borrow().by_keys && self.find_keys.has_focus() {
            if is_plain(key, K::Escape, state) {
                self.find_toggle.set_active(false);
                return Stop;
            }
            if let Some(spec) = pressed(controller, key, keycode, state) {
                self.found(spec);
            }
            return Stop;
        }
        Proceed
    }
}

/// `outer`'s row laid out to fold in a narrow window. Its first child is its text, its last its
/// keys and any between are buttons: the keys go beside the buttons or below them, and both go
/// beside the text or below it, as the other pages' rows do.
fn fold_when_narrow(outer: &gtk::Box) -> gtk::Widget {
    let mut parts = Vec::new();
    while let Some(child) = outer.first_child() {
        outer.remove(&child);
        parts.push(child);
    }
    let classes = outer.css_classes();
    let Some((text, controls)) = parts.split_first() else {
        return outer.clone().upcast();
    };
    let row: gtk::Widget = match controls.split_last() {
        None => {
            outer.append(text);
            outer.clone().upcast()
        }
        Some((keys, buttons)) => {
            let control: gtk::Widget = match buttons.is_empty() {
                true => keys.clone(),
                false => {
                    let beside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    for button in buttons {
                        beside.append(button);
                    }
                    keys.set_halign(gtk::Align::End);
                    row_box::RowBox::new(&beside, keys).upcast()
                }
            };
            control.set_valign(gtk::Align::Center);
            row_box::RowBox::new(text, &control).upcast()
        }
    };
    for class in classes {
        row.add_css_class(&class);
    }
    row
}

/// A keycap, as in the shortcut sheet.
fn cap(text: &str, classes: &[&str]) -> gtk::Box {
    let cap = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk::Align::Center)
        .css_classes(["cap"])
        .build();
    for class in classes {
        cap.add_css_class(class);
    }
    cap.append(&gtk::Label::new(Some(&text.to_uppercase())));
    cap
}

fn lock_icon() -> gtk::Image {
    let lock = gtk::Image::from_icon_name("slipstream-changes-prevent-symbolic");
    lock.add_css_class("lock");
    lock
}

fn arrow() -> gtk::Image {
    let arrow = gtk::Image::from_icon_name("slipstream-go-next-symbolic");
    arrow.add_css_class("arrow");
    arrow
}

/// A line under a row's title: `calm`, or why the keys pressed weren't taken.
fn say_or_refuse(calm: &str, refused: Option<&str>) -> gtk::Widget {
    match refused {
        None => label(calm, "row-sub").upcast(),
        Some(why) => {
            let line = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(6)
                .css_classes(["alert", "small"])
                .build();
            line.append(&gtk::Image::from_icon_name(
                "slipstream-dialog-warning-symbolic",
            ));
            line.append(&label(why, "row-sub"));
            line.update_property(&[gtk::accessible::Property::Label(why)]);
            line.upcast()
        }
    }
}

/// A button for one way out of a clash, with what it means beside its name.
fn choice(name: &str, means: &str) -> gtk::Button {
    let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let name_label = gtk::Label::new(Some(name));
    name_label.add_css_class("choice-name");
    inside.append(&name_label);
    let means_label = label(means, "choice-means");
    inside.append(&means_label);
    let button = gtk::Button::builder()
        .child(&inside)
        .css_classes(["text-button"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&format!(
        "{name}: {means}"
    ))]);
    button
}

/// The rows whose keys never change, with their keys, after the ones that do.
fn fixed_block(rows: &[&Row]) -> gtk::Widget {
    let block = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .css_classes(["fixed-block"])
        .build();
    block.append(&label("These keys stay as they are.", "row-sub"));
    let columns = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(2)
        .column_spacing(40)
        .build();
    for row in rows {
        let line = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .css_classes(["fixed-row"])
            .build();
        let does = label(&sentence(&row.does), "fixed-does");
        does.set_hexpand(true);
        line.append(&does);
        for fixed in &row.fixed {
            line.append(&cap(fixed, &[]));
        }
        columns.append(&line);
    }
    block.append(&columns);
    block.upcast()
}

/// What the colours and marks on the map mean.
fn legend() -> gtk::Widget {
    let legend = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(20)
        .css_classes(["map-legend"])
        .build();
    let item = |swatch: gtk::Widget, words: &str| {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        line.append(&swatch);
        line.append(&label(words, "row-sub"));
        line
    };
    let swatch = |classes: &[&str]| {
        let swatch = gtk::Box::builder()
            .css_classes(["swatch-key"])
            .valign(gtk::Align::Center)
            .build();
        for class in classes {
            swatch.add_css_class(class);
        }
        swatch
    };
    legend.append(&item(swatch(&["on"]).upcast(), "In use"));
    legend.append(&item(swatch(&["on", "moved"]).upcast(), "Changed by you"));
    legend.append(&item(swatch(&["free"]).upcast(), "Free"));
    legend.append(&item(
        swatch(&["kept"]).upcast(),
        "Kept for typing, screen readers and games",
    ));
    legend.append(&item(lock_icon().upcast(), "Always works"));
    legend.upcast()
}

/// What a key shows when it's being changed: its keys, or that it's off.
fn shown(key: &Key) -> String {
    match key.off() {
        true => "Off".to_string(),
        false => key.label.clone(),
    }
}

/// `held` and `name` together, as the specification writes them.
fn chord(held: &str, name: &str) -> String {
    match held.is_empty() {
        true => name.to_string(),
        false => format!("{held}+{name}"),
    }
}

/// The keys held for `key`, as the specification writes them: all of a set's keys, or those
/// before the key itself.
fn held_of(key: &Key) -> String {
    let keys = if key.off() { &key.was } else { &key.now };
    match key.set {
        true => keys.clone(),
        false => keys
            .rsplit_once('+')
            .map_or(String::new(), |(held, _)| held.to_string()),
    }
}

fn bind_at<'a>(rows: &'a Rows, chord: &str) -> Option<&'a key_list::Bind> {
    let (held, name) = chord.rsplit_once('+').unwrap_or(("", chord));
    rows.binds
        .iter()
        .find(|bind| bind.held == held && bind.key == name)
}

fn is_kept(rows: &Rows, chord: &str) -> bool {
    let (held, name) = chord.rsplit_once('+').unwrap_or(("", chord));
    rows.kept
        .iter()
        .any(|(kept_held, kept_name)| kept_held == held && kept_name == name)
}

fn row_at(rows: &Rows, (g, r): At) -> Option<&Row> {
    rows.groups.get(g).and_then(|group| group.rows.get(r))
}

/// The row with the key `id`.
fn row_of<'a>(rows: &'a Rows, id: &str) -> Option<(At, &'a Row)> {
    rows.groups.iter().enumerate().find_map(|(g, group)| {
        group
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.keys.iter().any(|key| key.id == id))
            .map(|(r, row)| ((g, r), row))
    })
}

/// The key `id` that `chord` belongs to.
fn key_for<'a>(rows: &'a Rows, id: &str, chord: &str) -> Option<&'a Key> {
    rows.groups
        .iter()
        .flat_map(|group| &group.rows)
        .flat_map(|row| &row.keys)
        .find(|key| key.id == id && (key.set || key.now == chord))
}

/// Whether `row` has `query` in what it does or in its keys.
fn matches(row: &Row, query: &str) -> bool {
    row.does.to_lowercase().contains(query)
        || row
            .keys
            .iter()
            .any(|key| key.label.to_lowercase().contains(query))
        || row
            .fixed
            .iter()
            .any(|fixed| fixed.to_lowercase().contains(query))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str, now: &str, set: bool) -> Key {
        Key {
            id: id.into(),
            was: now.into(),
            now: now.into(),
            label: String::new(),
            was_label: String::new(),
            set,
            locked: false,
            changed: false,
        }
    }

    #[test]
    fn a_key_is_shown_on_the_map_under_the_keys_held_for_it() {
        assert_eq!(held_of(&key("close", "ALT+F4", false)), "ALT");
        assert_eq!(held_of(&key("focus", "LOGO+CTRL", true)), "LOGO+CTRL");
        assert_eq!(held_of(&key("screenshot", "Print", false)), "");
        assert_eq!(chord("", "Print"), "Print");
        assert_eq!(chord("LOGO", "f"), "LOGO+f");
    }

    #[test]
    fn finding_by_name_looks_at_what_it_does_and_its_keys() {
        let row = Row {
            does: "close window".into(),
            keys: vec![Key {
                label: "Alt+F4".into(),
                ..key("close", "ALT+F4", false)
            }],
            fixed: vec![],
        };
        assert!(matches(&row, "close"));
        assert!(matches(&row, "f4"));
        assert!(!matches(&row, "zoom"));
    }
}

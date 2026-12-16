//! Every key of the chosen style, and changing any of them where it's listed. Each key is a
//! keycap: click it, or its row, and press the new keys there. A key something else has offers
//! to swap them or take it, and the row then says what changed, with Undo.

use slipstream_config::{
    FUNCTION_KEYS, KeyChange, KeyStyle, NUMBER_KEYS, SUPER_TAP, TAP, WORKSPACE_KEYS,
};

use super::key_list::{self, Key, Row, Rows, Verdict, held_label};
use super::*;

/// The held keys offered for a set, besides the one it has.
const SET_HELD: [&str; 3] = ["LOGO", "ALT", "LOGO+CTRL"];

/// The sets whose keys can be the number keys or F1–F9: going to a workspace, and sending a
/// window there.
const WORKSPACE_SETS: [&str; 2] = ["workspace", "send-to-workspace"];

/// A row, by its group and its place in the group.
type At = (usize, usize);

#[derive(Default)]
struct State {
    style: KeyStyle,
    /// The list, or none without the compositor to ask.
    rows: Option<Rows>,
    query: String,
    /// Finding by pressing keys rather than by name, and the keys pressed.
    by_keys: bool,
    found: Option<String>,
    only_mine: bool,
    changing: Option<Changing>,
    /// What the last change did, said in the rows it changed.
    said: Option<Said>,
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

#[derive(Clone)]
struct Said {
    /// Each key changed, by id, with what its row says; none for every key at once.
    lines: Vec<(String, String)>,
    everything: Option<String>,
    /// The changes before, for Undo.
    before: Vec<KeyChange>,
}

pub struct Section {
    /// Itself, for its handlers to hold weakly.
    me: std::rc::Weak<Section>,
    store: Store,
    state: RefCell<State>,
    root: gtk::Box,
    list: gtk::Box,
    find: gtk::Entry,
    find_keys: gtk::Button,
    find_toggle: gtk::ToggleButton,
    only_mine: gtk::ToggleButton,
    reset: gtk::Button,
    /// Under the bar: what putting every key back did, with Undo.
    all_said: gtk::Box,
    all_said_text: gtk::Label,
    /// The keycap that shows the keys held while new ones are pressed.
    live: RefCell<Option<gtk::Label>>,
    /// The most keys held at once for a set, which it takes when they're let go.
    peak: RefCell<String>,
    /// Whether the change just made should land with a flash.
    landing: Cell<bool>,
    scroll: RefCell<Option<gtk::Adjustment>>,
    /// Each row in the list, by where it is.
    shown: RefCell<Vec<(At, gtk::Widget)>>,
    /// What to focus once the list is built again.
    focus_next: RefCell<Option<gtk::Widget>>,
    /// While the list is built again, focus passing nowhere isn't leaving it.
    rendering: Cell<bool>,
    hooks: RefCell<Vec<Box<dyn Fn()>>>,
}

impl Section {
    pub fn new(store: &Store) -> Rc<Self> {
        let style = store.get().keys.style;
        let find = gtk::Entry::builder()
            .placeholder_text("Find a shortcut")
            .hexpand(true)
            .css_classes(["find"])
            .build();
        find.update_property(&[gtk::accessible::Property::Label("Find a shortcut")]);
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
            .valign(gtk::Align::Center)
            .css_classes(["find-toggle"])
            .build();
        find_toggle.set_tooltip_text(Some("Find a shortcut by pressing it"));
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

        // Clicked while keys are being looked up, it keeps the key found.
        let only_mine = gtk::ToggleButton::builder()
            .label("Only changed")
            .focus_on_click(false)
            .visible(false)
            .css_classes(["only-mine"])
            .build();
        let reset = gtk::Button::builder()
            .label("Put every key back")
            .visible(false)
            .build();
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.append(&only_mine);
        buttons.append(&reset);
        let bar = row_box::RowBox::new(&find_box, &buttons);
        bar.add_css_class("keys-bar");

        let all_said_text = label("", "row-sub");
        let all_undo = gtk::Button::builder()
            .label("Undo")
            .valign(gtk::Align::Center)
            .css_classes(["undo"])
            .build();
        let all_said = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(10)
            .visible(false)
            .css_classes(["all-said"])
            .build();
        all_said.append(&all_said_text);
        all_said.append(&all_undo);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 18);
        let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
        root.append(&bar);
        root.append(&all_said);
        root.append(&list);

        let section = Rc::new_cyclic(|me| Section {
            me: me.clone(),
            store: store.clone(),
            state: RefCell::new(State {
                style,
                ..State::default()
            }),
            root,
            list,
            find: find.clone(),
            find_keys: find_keys.clone(),
            find_toggle: find_toggle.clone(),
            only_mine: only_mine.clone(),
            reset: reset.clone(),
            all_said,
            all_said_text,
            live: RefCell::default(),
            peak: RefCell::default(),
            landing: Cell::new(false),
            scroll: RefCell::default(),
            shown: RefCell::default(),
            focus_next: RefCell::default(),
            rendering: Cell::new(false),
            hooks: RefCell::default(),
        });

        let me = section.weak();
        only_mine.connect_toggled(move |toggle| {
            if let Some(me) = me.upgrade() {
                me.state.borrow_mut().only_mine = toggle.is_active();
                me.render();
            }
        });
        let me = section.weak();
        reset.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.put_all_back();
            }
        });
        let me = section.weak();
        all_undo.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.undo();
            }
        });
        let me = section.weak();
        find.connect_changed(move |find| {
            if let Some(me) = me.upgrade() {
                me.state.borrow_mut().query = find.text().trim().to_lowercase();
                me.render_list();
            }
        });
        let me = section.weak();
        find_toggle.connect_toggled(move |toggle| {
            if let Some(me) = me.upgrade() {
                me.find_by_keys(toggle.is_active());
            }
        });
        let me = section.weak();
        find_keys.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.find_toggle.set_active(false);
            }
        });
        section.listen_for_keys();
        section.reload();
        section.render();
        section
    }

    /// The part of the page with the keys.
    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Runs `hook` after every change to a key.
    pub fn on_change(&self, hook: impl Fn() + 'static) {
        self.hooks.borrow_mut().push(Box::new(hook));
    }

    /// Keys pressed for a change or to find one, and the window's keys given back whenever the
    /// page is left half way through.
    fn listen_for_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let me = self.weak();
        keys.connect_key_pressed(move |controller, key, keycode, state| {
            me.upgrade().map_or(gtk::glib::Propagation::Proceed, |me| {
                me.key_pressed(controller, key, keycode, state)
            })
        });
        let me = self.weak();
        keys.connect_key_released(move |_, key, _, state| {
            if let Some(me) = me.upgrade() {
                me.key_released(key, state);
            }
        });
        self.root.add_controller(keys);

        let me = self.weak();
        self.root.connect_map(move |root| {
            let Some(me) = me.upgrade() else { return };
            if me.scroll.borrow().is_some() {
                return;
            }
            if let Some(scroller) = root
                .ancestor(gtk::ScrolledWindow::static_type())
                .and_downcast::<gtk::ScrolledWindow>()
            {
                *me.scroll.borrow_mut() = Some(scroller.vadjustment());
            }
            // Focus leaving the row being changed, or the field keys are found in, stops them,
            // so the keys typed elsewhere go where they're typed and the window never keeps the
            // desktop's keys.
            if let Some(window) = root.root().and_downcast::<gtk::Window>() {
                let me = Rc::downgrade(&me);
                window.connect_focus_widget_notify(move |window| {
                    let Some(me) = me.upgrade() else { return };
                    let Some(focus) = GtkWindowExt::focus(window) else {
                        return;
                    };
                    if !me.rendering.get() {
                        me.focus_moved(&focus);
                    }
                });
            }
            // The desktop's take-back key ends listening as well: the keys are its again.
            if let Some(toplevel) = toplevel(root) {
                let me = Rc::downgrade(&me);
                toplevel.connect_shortcuts_inhibited_notify(move |toplevel| {
                    let Some(me) = me.upgrade() else { return };
                    let listening = {
                        let state = me.state.borrow();
                        state.changing.is_some() || state.by_keys
                    };
                    if !toplevel.is_shortcuts_inhibited() && listening {
                        me.stop_listening();
                    }
                });
            }
        });
        let me = self.weak();
        self.root.connect_unmap(move |_| {
            if let Some(me) = me.upgrade() {
                me.stop_listening();
            }
        });
    }

    fn focus_moved(&self, focus: &gtk::Widget) {
        let inside = |widget: &gtk::Widget| focus == widget || focus.is_ancestor(widget);
        let changing = self.state.borrow().changing.as_ref().map(|it| it.at);
        let row = changing.and_then(|at| {
            self.shown
                .borrow()
                .iter()
                .find(|(shown, _)| *shown == at)
                .map(|(_, widget)| widget.clone())
        });
        if let Some(row) = row
            && !inside(&row)
        {
            self.cancel();
        }
        if self.state.borrow().by_keys && !inside(self.find_keys.upcast_ref()) {
            self.find_toggle.set_active(false);
        }
    }

    fn stop_listening(&self) {
        self.find_toggle.set_active(false);
        if self.state.borrow().changing.is_some() {
            self.cancel();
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
            state.found = None;
            state.said = None;
        }
        self.reload();
        self.render();
    }

    fn render(&self) {
        self.render_bar();
        self.render_find();
        self.render_list();
    }

    fn render_bar(&self) {
        let state = self.state.borrow();
        let count = self.store.get().keys.changes_in(state.style).count();
        self.only_mine.set_visible(count > 0 || state.only_mine);
        self.reset.set_visible(count > 0);
        // With neither button, the find field takes the whole line.
        if let Some(buttons) = self.reset.parent() {
            buttons.set_visible(count > 0 || state.only_mine);
        }
        let everything = state.said.as_ref().and_then(|said| said.everything.clone());
        self.all_said.set_visible(everything.is_some());
        self.all_said_text
            .set_text(everything.as_deref().unwrap_or_default());
    }

    fn render_find(&self) {
        let state = self.state.borrow();
        self.find.set_visible(!state.by_keys);
        self.find_keys.set_visible(state.by_keys);
        let inside = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let says = match (&state.found, state.rows.as_ref()) {
            (Some(found), Some(rows)) => {
                inside.append(&cap(&key_list::cap(found), &[]));
                match bind_at(rows, found) {
                    Some(bind) => {
                        row_of(rows, &bind.id).map_or(String::new(), |(_, row)| sentence(&row.does))
                    }
                    None => "Free".to_string(),
                }
            }
            _ => "Press the keys to look up. Esc stops.".to_string(),
        };
        let says = gtk::Label::builder()
            .label(&says)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        inside.append(&says);
        self.find_keys.set_child(Some(&inside));
    }

    fn render_list(&self) {
        self.rendering.set(true);
        // The list is built again: the row with focus keeps it, and the list keeps its place.
        let focused = self
            .root
            .root()
            .and_then(|root| root.focus())
            .and_then(|focus| {
                self.shown
                    .borrow()
                    .iter()
                    .find(|(_, widget)| focus.is_ancestor(widget))
                    .map(|(at, _)| *at)
            });
        let kept = self.scroll.borrow().as_ref().map(|it| it.value());
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.shown.borrow_mut().clear();
        *self.live.borrow_mut() = None;
        self.fill_list();
        let landed = self.landing.replace(false);
        if let Some(at) = focused
            && self.focus_next.borrow().is_none()
        {
            let again = self
                .shown
                .borrow()
                .iter()
                .find(|(shown, _)| *shown == at)
                .and_then(|(_, widget)| first_focusable(widget));
            *self.focus_next.borrow_mut() = again;
        }
        let focus = self.focus_next.borrow_mut().take();
        let scroll = self.scroll.borrow().clone();
        // Only as a change starts, goes on, or lands: otherwise the list stays where it was left.
        let acted = self
            .acted_row()
            .filter(|_| landed || self.state.borrow().changing.is_some());
        let page = self
            .root
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .and_then(|scroller| scroller.child())
            .and_then(|child| match child.downcast::<gtk::Viewport>() {
                Ok(viewport) => viewport.child(),
                Err(child) => Some(child),
            });
        let me = self.weak();
        gtk::glib::idle_add_local_once(move || {
            if let (Some(scroll), Some(kept)) = (&scroll, kept) {
                scroll.set_value(kept);
            }
            // The row being changed, or just changed, is shown whole.
            if let (Some(scroll), Some(row), Some(page)) = (&scroll, acted, page)
                && let Some(bounds) = row.compute_bounds(&page)
            {
                let (top, bottom) = (
                    f64::from(bounds.y()),
                    f64::from(bounds.y() + bounds.height()),
                );
                let margin = 16.0;
                if bottom + margin > scroll.value() + scroll.page_size() {
                    scroll.set_value(bottom + margin - scroll.page_size());
                }
                if top - margin < scroll.value() {
                    scroll.set_value((top - margin).max(0.0));
                }
            }
            if let Some(focus) = focus {
                focus.grab_focus();
            }
            if let Some(me) = me.upgrade() {
                me.rendering.set(false);
            }
        });
    }

    /// The row being changed, or else the one a change just acted on.
    fn acted_row(&self) -> Option<gtk::Widget> {
        let state = self.state.borrow();
        let rows = state.rows.as_ref()?;
        let at = state
            .changing
            .as_ref()
            .map(|changing| changing.at)
            .or_else(|| {
                let (id, _) = state.said.as_ref()?.lines.first()?;
                row_of(rows, id).map(|(at, _)| at)
            })?;
        self.shown
            .borrow()
            .iter()
            .find(|(shown, _)| *shown == at)
            .map(|(_, widget)| widget.clone())
    }

    fn fill_list(&self) {
        let state = self.state.borrow();
        let Some(rows) = state.rows.as_ref() else {
            let card = group(&self.list, "Keys in this style");
            row(
                &card,
                "The list of keys isn't available",
                Some("Slipstream's own list of keys, Super+K, still shows every one."),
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
        let mut any = false;
        // Keys typed in full find only the row they belong to, if one does.
        let typed_keys = as_keys(&state.query);
        let exact = typed_keys.as_ref().filter(|keys| {
            rows.groups
                .iter()
                .flat_map(|group| &group.rows)
                .any(|row| has_keys(row, keys))
        });
        for (g, group_rows) in rows.groups.iter().enumerate() {
            let wanted = |row: &Row, at: At| -> bool {
                if state.changing.as_ref().is_some_and(|c| c.at == at) {
                    return true;
                }
                // A row that has just changed stays in sight with what it says, even once it no
                // longer counts as changed.
                let just_changed = state.said.as_ref().is_some_and(|said| {
                    said.lines
                        .iter()
                        .any(|(id, _)| row.keys.iter().any(|key| key.id == *id))
                });
                // Keys looked up are found whether you changed them or not.
                if state.by_keys && state.found.is_some() {
                    return found_id
                        .as_ref()
                        .is_some_and(|id| row.keys.iter().any(|key| key.id == *id));
                }
                if state.only_mine && !just_changed && !row.keys.iter().any(|key| key.changed) {
                    return false;
                }
                if let Some(keys) = exact {
                    return has_keys(row, keys);
                }
                state.query.is_empty()
                    || matches(row, &state.query)
                    || group_rows.title.to_lowercase().contains(&state.query)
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
                let widget = self.row_widget(&state, at, row);
                card.append(&widget);
                self.shown.borrow_mut().push((at, widget));
            }
            if !fixed.is_empty() {
                card.append(&fixed_block(&fixed));
            }
        }
        if !any {
            let free = typed_keys.as_ref().filter(|_| !state.only_mine);
            let text = match (&state.found, state.by_keys, free) {
                (Some(found), true, _) => format!(
                    "Nothing in Slipstream uses {}, so it's free.",
                    key_list::cap(found)
                ),
                _ if state.only_mine && state.query.is_empty() => {
                    "You haven't changed any key in this style.".to_string()
                }
                (_, _, Some(keys)) => format!(
                    "Nothing in Slipstream uses {}, so it's free.",
                    written(keys)
                ),
                _ if state.only_mine => format!(
                    "None of your changes is called \u{201c}{}\u{201d}.",
                    state.query
                ),
                _ => format!(
                    "Nothing is called \u{201c}{}\u{201d}. To look up keys, choose Press keys and \
                     press them.",
                    state.query
                ),
            };
            let card = gtk::Box::builder().css_classes(["card", "empty"]).build();
            card.append(&label(&text, "row-sub"));
            self.list.append(&card);
        }
    }

    /// The row for what `row` does, at `at`: in the middle of a change, or as it is.
    fn row_widget(&self, state: &State, at: At, row: &Row) -> gtk::Widget {
        let (text, controls, classes): (gtk::Box, gtk::Box, &[&str]) =
            match state.changing.as_ref().filter(|changing| changing.at == at) {
                Some(changing) if changing.key.set => {
                    let (text, controls) = self.set_row(row, changing);
                    (text, controls, &["lit"])
                }
                Some(changing) => match &changing.stage {
                    Stage::Listen(refused) => {
                        let (text, controls) = self.listen_row(row, changing, refused.as_deref());
                        (text, controls, &["lit"])
                    }
                    Stage::Clash { .. } => {
                        let (text, controls) = self.clash_row(row, changing);
                        (text, controls, &["clash"])
                    }
                },
                None => {
                    let (text, controls) = self.plain_row(state, at, row);
                    (text, controls, &[])
                }
            };
        text.set_hexpand(true);
        text.set_valign(gtk::Align::Center);
        controls.set_valign(gtk::Align::Center);
        controls.set_halign(gtk::Align::End);
        let widget = row_box::RowBox::new(&text, &controls);
        widget.add_css_class("krow");
        for class in classes {
            widget.add_css_class(class);
        }
        widget.upcast()
    }

    fn plain_row(&self, state: &State, at: At, row: &Row) -> (gtk::Box, gtk::Box) {
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let title_line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let all_locked = row.keys.iter().all(|key| key.locked);
        if all_locked {
            title_line.append(&lock_icon());
        }
        title_line.append(&label(&sentence(&row.does), "row-title"));
        text.append(&title_line);

        // One change can touch several rows; Undo sits on the first, the one acted on.
        let said = state.said.as_ref().and_then(|said| {
            said.lines
                .iter()
                .position(|(id, _)| row.keys.iter().any(|key| key.id == *id))
                .map(|at| (said.lines[at].1.clone(), at == 0))
        });
        let changed: Vec<&Key> = row.keys.iter().filter(|key| key.changed).collect();
        if let Some((said, first)) = said {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let words = label(&said, "row-sub");
            words.add_css_class("said");
            line.append(&words);
            if first {
                line.append(&self.undo_button());
            }
            text.append(&line);
        } else if all_locked {
            text.append(&label(
                "Always works, so you can always get out.",
                "row-sub",
            ));
        } else if let Some(locked) = row.keys.iter().find(|key| key.locked) {
            text.append(&label(
                &format!("{} always works, so you can always get out.", locked.label),
                "row-sub",
            ));
        } else if !changed.is_empty() {
            let was: Vec<&str> = changed.iter().map(|key| key.was_label.as_str()).collect();
            let did = match changed.iter().all(|key| key.off()) {
                true => "You turned it off",
                false => "You changed it",
            };
            // Put back sits with what it puts back, as Undo sits with what it undoes.
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            line.append(&label(
                &format!("{did}. It came as {}.", was.join(" and ")),
                "row-sub",
            ));
            // Clicked while another row listens, it acts at once rather than only ending that.
            let back = gtk::Button::builder()
                .label("Put back")
                .focus_on_click(false)
                .valign(gtk::Align::Center)
                .css_classes(["undo"])
                .build();
            let (me, keys) = (
                self.weak(),
                changed.iter().map(|k| (*k).clone()).collect::<Vec<_>>(),
            );
            back.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.put_back(&keys);
                }
            });
            line.append(&back);
            text.append(&line);
        } else if row.does.starts_with("zoom the screen") {
            text.append(&label("Super and the scroll wheel zoom too.", "row-sub"));
        }

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let caps = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for fixed in &row.fixed {
            if fixed == "Super" {
                let tap = label("tap", "row-sub");
                tap.set_wrap(false);
                caps.append(&tap);
            }
            caps.append(&cap(fixed, &["locked"]));
        }
        let landed = self.landing.get()
            && state
                .said
                .as_ref()
                .and_then(|said| said.lines.first())
                .is_some_and(|(id, _)| row.keys.iter().any(|key| key.id == *id));
        for key in &row.keys {
            let shown = shown(key);
            let mut classes = Vec::new();
            if key.changed {
                classes.push("moved");
            }
            if key.off() {
                classes.push("off");
            }
            if landed && key.changed {
                classes.push("landed");
            }
            if key.locked {
                classes.push("locked");
                let locked = cap(&shown, &classes);
                locked.prepend(&lock_icon());
                caps.append(&locked);
                continue;
            }
            // A tapped Super has no other keys to move to: a click turns it off, or back on.
            if key.id == SUPER_TAP {
                let tap = label("tap", "row-sub");
                tap.set_wrap(false);
                caps.append(&tap);
                let button = gtk::Button::builder()
                    .child(&cap("Super", &classes))
                    .valign(gtk::Align::Center)
                    .focus_on_click(false)
                    .css_classes(["cap-button"])
                    .build();
                let (tip, says) = match key.off() {
                    true => ("Click to turn it back on", "Turn tapping Super back on"),
                    false => ("Click to turn it off", "Turn tapping Super off"),
                };
                button.set_tooltip_text(Some(tip));
                button.update_property(&[gtk::accessible::Property::Label(says)]);
                let explorer = row
                    .keys
                    .iter()
                    .find(|other| other.id != SUPER_TAP && !other.off())
                    .map(|other| other.label.clone());
                let (me, off) = (self.weak(), key.off());
                button.connect_clicked(move |_| {
                    if let Some(me) = me.upgrade() {
                        me.switch_super_tap(off, explorer.as_deref());
                    }
                });
                caps.append(&button);
                continue;
            }
            // Clicking another key while one listens moves to it, rather than leaving the row.
            let button = gtk::Button::builder()
                .child(&caps_of(&shown, &classes))
                .valign(gtk::Align::Center)
                .focus_on_click(false)
                .css_classes(["cap-button"])
                .build();
            let says = format!("Change {shown}, {}", row.does);
            button.set_tooltip_text(Some("Click, then press the new keys"));
            button.update_property(&[gtk::accessible::Property::Label(&says)]);
            let (me, key) = (self.weak(), key.clone());
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.start(at, &key);
                }
            });
            caps.append(&button);
        }
        controls.append(&caps);

        // A click anywhere on the row changes its first key, as its keycap does.
        if let Some(first) = row
            .keys
            .iter()
            .find(|key| !key.locked && key.id != SUPER_TAP)
        {
            let click = gtk::GestureClick::new();
            let (me, key) = (self.weak(), first.clone());
            click.connect_released(move |click, _, _, _| {
                if let Some(me) = me.upgrade() {
                    click.set_state(gtk::EventSequenceState::Claimed);
                    me.start(at, &key);
                }
            });
            text.add_controller(click);
            text.set_cursor_from_name(Some("pointer"));
        }
        (text, controls)
    }

    fn listen_row(
        &self,
        row: &Row,
        changing: &Changing,
        refused: Option<&str>,
    ) -> (gtk::Box, gtk::Box) {
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.append(&label(&sentence(&row.does), "row-title"));
        let hint = if changing.key.off() {
            "Press the new keys."
        } else {
            "Press the new keys, or Backspace to turn it off."
        };
        text.append(&say_or_refuse(hint, refused));
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls.append(&self.cancel_button());
        let (button, live) = listening_cap("Press keys…");
        let me = self.weak();
        button.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.cancel();
            }
        });
        button.update_property(&[gtk::accessible::Property::Label(&format!(
            "Press the new keys for {}",
            row.does
        ))]);
        controls.append(&button);
        *self.live.borrow_mut() = Some(live);
        *self.focus_next.borrow_mut() = Some(button.upcast());
        (text, controls)
    }

    fn set_row(&self, row: &Row, changing: &Changing) -> (gtk::Box, gtk::Box) {
        let key = &changing.key;
        let together = together(key);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.append(&label(&sentence(&row.does), "row-title"));
        let hint =
            format!("Hold the keys you'd like with {together} and let go, or click one here.");
        let refused = match &changing.stage {
            Stage::Listen(refused) => refused.as_deref(),
            Stage::Clash { .. } => None,
        };
        text.append(&say_or_refuse(&hint, refused));
        let style = self.state.borrow().style;
        if WORKSPACE_SETS.contains(&key.id.as_str()) {
            text.append(&self.workspace_row_choice(style));
        }
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        controls.append(&self.cancel_button());
        let held = held_of(key);
        // Only choices Slipstream would take are offered.
        let mut offered: Vec<String> = SET_HELD
            .iter()
            .map(|held| held.to_string())
            .filter(|option| {
                !matches!(
                    key_list::check(style, &key.id, &key.was, option),
                    Some(Verdict::Refused(_))
                )
            })
            .collect();
        if !key.off() && !offered.contains(&held) {
            offered.push(held.clone());
        }
        for option in offered {
            let now = !key.off() && option == held;
            let shown = held_label(&option);
            let button = gtk::Button::builder()
                .child(&cap(&shown, if now { &["on"] } else { &[] }))
                .valign(gtk::Align::Center)
                .css_classes(["cap-button"])
                .build();
            button.update_property(&[gtk::accessible::Property::Label(&format!(
                "Hold {shown} with {together}"
            ))]);
            let me = self.weak();
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.attempt(&option);
                }
            });
            controls.append(&button);
        }
        let (button, live) = listening_cap(&with_held("…", &together));
        let me = self.weak();
        button.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.cancel();
            }
        });
        button.update_property(&[gtk::accessible::Property::Label(&format!(
            "Hold the new keys for {}",
            row.does
        ))]);
        controls.append(&button);
        *self.live.borrow_mut() = Some(live);
        *self.focus_next.borrow_mut() = Some(button.upcast());
        (text, controls)
    }

    /// The keyboard row the workspace keys are on, the number keys or F1–F9, for going to a
    /// workspace and sending a window there alike.
    fn workspace_row_choice(&self, style: KeyStyle) -> gtk::Box {
        let on_function_keys = self.store.get().keys.workspaces_on_function_keys(style);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let said = label("Number keys or F-keys:", "row-sub");
        said.set_valign(gtk::Align::Center);
        line.append(&said);
        for (keys, shown) in [(NUMBER_KEYS, "1–9"), (FUNCTION_KEYS, "F1–F9")] {
            let now = (keys == FUNCTION_KEYS) == on_function_keys;
            let button = gtk::Button::builder()
                .child(&cap(shown, if now { &["on"] } else { &[] }))
                .valign(gtk::Align::Center)
                .css_classes(["cap-button"])
                .build();
            button.update_property(&[gtk::accessible::Property::Label(&format!(
                "Workspace keys on {shown}"
            ))]);
            let me = self.weak();
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.choose_workspace_row(keys, shown);
                }
            });
            line.append(&button);
        }
        line
    }

    /// Puts the workspace keys on `keys`, shown as `shown`, if Slipstream would take them there.
    /// Turns tapping Super back on when it's `off`, or off, saying which key still opens the
    /// explorer.
    fn switch_super_tap(&self, off: bool, explorer: Option<&str>) {
        self.cancel();
        let (now, said) = match (off, explorer) {
            (true, _) => (TAP, "Tapping Super opens the explorer again.".to_string()),
            (false, Some(explorer)) => (
                "",
                format!("Tapping Super doesn't open the explorer now. {explorer} still does."),
            ),
            (false, None) => (
                "",
                "Tapping Super doesn't open the explorer now.".to_string(),
            ),
        };
        self.commit(
            &[(SUPER_TAP.to_string(), TAP.to_string(), now.to_string())],
            vec![(SUPER_TAP.to_string(), said)],
        );
    }

    fn choose_workspace_row(&self, keys: &str, shown: &str) {
        let style = self.state.borrow().style;
        if self.store.get().keys.workspaces_on_function_keys(style) == (keys == FUNCTION_KEYS) {
            self.cancel();
            return;
        }
        match key_list::check(style, WORKSPACE_KEYS, NUMBER_KEYS, keys) {
            None => self.listen_again(Some(
                "Keys can't be checked, because Slipstream isn't installed.".to_string(),
            )),
            Some(Verdict::Refused(why)) => self.listen_again(Some(why)),
            Some(verdict) => {
                let mut said = format!("Going to and sending to a workspace are on {shown} now.");
                if let Verdict::Ok { warning, .. } = verdict
                    && !warning.is_empty()
                {
                    said = format!("{said} {warning}");
                }
                self.commit(
                    &[(
                        WORKSPACE_KEYS.to_string(),
                        NUMBER_KEYS.to_string(),
                        keys.to_string(),
                    )],
                    WORKSPACE_SETS
                        .iter()
                        .map(|id| (id.to_string(), said.clone()))
                        .collect(),
                );
            }
        }
    }

    fn clash_row(&self, row: &Row, changing: &Changing) -> (gtk::Box, gtk::Box) {
        let text = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let Stage::Clash {
            label: taken,
            other_does,
            ..
        } = &changing.stage
        else {
            return (text, controls);
        };
        let other = sentence(other_does);
        text.append(&label(&sentence(&row.does), "row-title"));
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
                "{} already does <b>{}</b>.",
                gtk::glib::markup_escape_text(taken),
                gtk::glib::markup_escape_text(&other)
            ))
            .css_classes(["clash-text"])
            .build();
        alert.append(&said);
        alert.update_property(&[gtk::accessible::Property::Label(&format!(
            "{taken} already does {other}."
        ))]);
        text.append(&alert);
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
        let retry = gtk::Button::builder()
            .label("Try other keys")
            .valign(gtk::Align::Center)
            .build();
        let me = self.weak();
        retry.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.listen_again(None);
            }
        });
        choices.append(&retry);
        choices.append(&self.cancel_button());
        text.append(&choices);
        controls.set_valign(gtk::Align::Start);
        controls.append(&caps_of(&shown(&changing.key), &[]));
        controls.append(&arrow());
        controls.append(&cap(taken, &["hit"]));
        *self.focus_next.borrow_mut() = first;
        (text, controls)
    }

    fn undo_button(&self) -> gtk::Button {
        let undo = gtk::Button::builder()
            .label("Undo")
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .css_classes(["undo"])
            .build();
        let me = self.weak();
        undo.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.undo();
            }
        });
        undo
    }

    fn cancel_button(&self) -> gtk::Button {
        let cancel = gtk::Button::builder()
            .label("Cancel")
            .valign(gtk::Align::Center)
            .build();
        cancel.set_tooltip_text(Some("Esc"));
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

    /// Starts changing `key`, in the row at `at`.
    fn start(&self, at: At, key: &Key) {
        if key.locked {
            return;
        }
        self.find_toggle.set_active(false);
        let was_changing = self.state.borrow().changing.is_some();
        {
            let mut state = self.state.borrow_mut();
            state.changing = Some(Changing {
                at,
                key: key.clone(),
                stage: Stage::Listen(None),
            });
        }
        self.peak.borrow_mut().clear();
        if !was_changing {
            self.hold_keys(true);
        }
        self.render();
    }

    fn give_keys_back(&self) {
        self.hold_keys(false);
    }

    fn hold_keys(&self, on: bool) {
        super::hold_keys(&self.root, on);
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
        self.peak.borrow_mut().clear();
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
        match key_list::check(style, &key.id, &key.was, now) {
            None => self.listen_again(Some(
                "Keys can't be checked, because Slipstream isn't installed.".to_string(),
            )),
            Some(Verdict::Refused(why)) => self.listen_again(Some(why)),
            // The keys it already has: nothing changes.
            Some(Verdict::Ok { now, .. }) if now == key.now => self.cancel(),
            Some(Verdict::Ok { now, warning, .. }) => {
                let mut said = match key.off() {
                    true => format!("Back on, now {}.", key_list::cap(&now)),
                    false => format!("It was {}.", key.label),
                };
                if !warning.is_empty() {
                    said = format!("{said} {warning}");
                }
                self.commit(
                    &[(key.id.clone(), key.was.clone(), now)],
                    vec![(key.id.clone(), said)],
                );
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
        let (theirs, lines) = match swap {
            true => (
                key.now.clone(),
                vec![
                    (
                        key.id.clone(),
                        format!("Swapped with {other}, which is {} now.", key.label),
                    ),
                    (
                        other_id.clone(),
                        format!("Swapped with {name}, which is {label} now."),
                    ),
                ],
            ),
            false => (
                String::new(),
                vec![
                    (
                        key.id.clone(),
                        format!("Taken from {other}, which has no key now."),
                    ),
                    (
                        other_id.clone(),
                        format!("{name} took {label}, so this has no key."),
                    ),
                ],
            ),
        };
        self.commit(
            &[
                (key.id.clone(), key.was.clone(), now.clone()),
                (other_id.clone(), other_was.clone(), theirs),
            ],
            lines,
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
        let said = format!("Turned off. {} reaches your apps now.", key.label);
        self.commit(
            &[(key.id.clone(), key.was.clone(), String::new())],
            vec![(key.id.clone(), said)],
        );
    }

    /// Puts `keys` back, and with them any key a swap or a take moved for them.
    fn put_back(&self, keys: &[Key]) {
        let style = self.state.borrow().style;
        let before = self.store.get().keys.changes;
        let mut back: Vec<(String, String)> = Vec::new();
        let mut also: Vec<String> = Vec::new();
        for key in keys {
            back.push((key.id.clone(), key.was.clone()));
            for (other, was) in key_list::put_back_together(style, &key.id, &key.was) {
                // The workspace keys' row of the keyboard goes back with them, unannounced: it
                // has no row of its own.
                if other != WORKSPACE_KEYS
                    && !keys.iter().any(|key| key.id == other)
                    && !also.contains(&other)
                {
                    also.push(other.clone());
                }
                back.push((other, was));
            }
        }
        self.store.change(|settings| {
            for (id, was) in &back {
                settings.keys.put_back(style, id, was);
            }
        });
        let Some(first) = keys.first() else { return };
        let name = sentence(&self.does_at_key(&first.id));
        let was: Vec<&str> = keys.iter().map(|key| key.was_label.as_str()).collect();
        let others: Vec<String> = also
            .iter()
            .map(|other| sentence(&self.does_at_key(other)))
            .collect();
        let mut said = format!("Back on {}.", was.join(" and "));
        if !others.is_empty() {
            let others: Vec<String> = others
                .iter()
                .map(|other| format!("\u{201c}{other}\u{201d}"))
                .collect();
            said = format!("{said} {} is as it came, too.", others.join(" and "));
        }
        // Back on its keys, it wins them from any shortcut of your own there.
        let apps = self.store.get().keys.apps;
        if let Some(app) = keys
            .iter()
            .find(|key| apps.iter().any(|app| app.keys == key.was))
        {
            said = format!(
                "{said} Your own shortcut on {} won't work now.",
                app.was_label
            );
        }
        let mut lines = vec![(first.id.clone(), said)];
        lines.extend(
            also.iter()
                .map(|other| (other.clone(), format!("Back as it came, with {name}."))),
        );
        self.changed(lines, None, before);
    }

    /// What the row with the key `id` does.
    fn does_at_key(&self, id: &str) -> String {
        self.state
            .borrow()
            .rows
            .as_ref()
            .and_then(|rows| row_of(rows, id))
            .map_or(String::new(), |(_, row)| row.does.clone())
    }

    fn put_all_back(&self) {
        let style = self.state.borrow().style;
        let before = self.store.get().keys.changes;
        self.store
            .change(|settings| settings.keys.put_all_back(style));
        // Nothing is left to show only the changed keys of.
        self.only_mine.set_active(false);
        self.changed(
            Vec::new(),
            Some("Every key is back as it came.".to_string()),
            before,
        );
    }

    /// Moves each `(id, was, now)`, and says `lines` in the rows changed.
    fn commit(&self, moves: &[(String, String, String)], lines: Vec<(String, String)>) {
        let style = self.state.borrow().style;
        let before = self.store.get().keys.changes;
        self.store.change(|settings| {
            for (id, was, now) in moves {
                settings.keys.change_key(style, id, was, now);
            }
        });
        self.changed(lines, None, before);
    }

    /// After a change: the window's keys back, the list read again, and what changed said where
    /// it happened, with Undo back to `before`.
    fn changed(
        &self,
        lines: Vec<(String, String)>,
        everything: Option<String>,
        before: Vec<KeyChange>,
    ) {
        let was_changing = self.state.borrow_mut().changing.take();
        if was_changing.is_some() {
            self.give_keys_back();
        }
        let announced = everything
            .clone()
            .or_else(|| lines.first().map(|(_, text)| text.clone()));
        self.state.borrow_mut().said = Some(Said {
            lines,
            everything,
            before,
        });
        self.landing.set(true);
        self.reload();
        self.render();
        if let Some(announced) = announced {
            self.root
                .announce(&announced, gtk::AccessibleAnnouncementPriority::Medium);
        }
        for hook in self.hooks.borrow().iter() {
            hook();
        }
    }

    fn undo(&self) {
        let Some(said) = self.state.borrow_mut().said.take() else {
            return;
        };
        if self.state.borrow_mut().changing.take().is_some() {
            self.give_keys_back();
        }
        self.store
            .change(move |settings| settings.keys.changes = said.before);
        self.reload();
        self.render();
        self.root
            .announce("Undone.", gtk::AccessibleAnnouncementPriority::Medium);
        for hook in self.hooks.borrow().iter() {
            hook();
        }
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
        }
        self.hold_keys(on);
        // Focus goes to the find bar once the list is built again, which would otherwise hand it
        // back to the row that had it; unless it has already gone somewhere else.
        let in_bar = self
            .root
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| {
                [
                    self.find_keys.upcast_ref::<gtk::Widget>(),
                    self.find_toggle.upcast_ref(),
                ]
                .iter()
                .any(|bar| focus == **bar || focus.is_ancestor(*bar))
            });
        let bar: Option<gtk::Widget> = match on {
            true => Some(self.find_keys.clone().upcast()),
            false if in_bar => Some(self.find.clone().upcast()),
            false => None,
        };
        *self.focus_next.borrow_mut() = bar.clone();
        self.render();
        if let Some(bar) = bar {
            bar.grab_focus();
        }
    }

    /// Shows the keys held while new ones are pressed for a change.
    fn show_held(&self, held: &str) {
        let Some(live) = self.live.borrow().clone() else {
            return;
        };
        let set = self
            .state
            .borrow()
            .changing
            .as_ref()
            .filter(|changing| changing.key.set)
            .map(|changing| together(&changing.key));
        let text = match (held.is_empty(), set) {
            (true, Some(together)) => with_held("…", &together),
            (true, None) => "Press keys…".to_string(),
            (false, Some(together)) => with_held(&held_label(held), &together),
            (false, None) => format!("{}+…", held_label(held)),
        };
        live.set_text(&listening_text(&text));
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
            // While a clash is shown, or a set's keys are offered, the keys that move between the
            // choices still do.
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
            let choosing = matches!(changing.stage, Stage::Clash { .. }) || changing.key.set;
            if choosing && only_shift && moving.contains(&key) {
                self.peak.borrow_mut().clear();
                return Proceed;
            }
            let held = held_with(key, state, true);
            if changing.key.set {
                if held.is_empty() {
                    return Stop;
                }
                if is_modifier_key(key) {
                    let peak = union(&self.peak.borrow(), &held);
                    *self.peak.borrow_mut() = peak;
                    self.show_held(&held);
                } else if self.is_set_key(&changing.key.id, key) {
                    // A set's own key pressed with the held keys: those are the ones.
                    self.peak.borrow_mut().clear();
                    self.attempt(&held);
                }
                return Stop;
            }
            if is_plain(key, K::BackSpace, state) {
                self.turn_off();
                return Stop;
            }
            match pressed(controller, key, keycode, state) {
                Some(spec) => self.attempt(&spec),
                None => self.show_held(&held),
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

    fn key_released(&self, key: gtk::gdk::Key, state: gtk::gdk::ModifierType) {
        let Some(changing) = self.state.borrow().changing.clone() else {
            return;
        };
        if !matches!(changing.stage, Stage::Listen(_)) || !is_modifier_key(key) {
            return;
        }
        let held = held_with(key, state, false);
        self.show_held(&held);
        // A set takes the keys held once they're all let go.
        if changing.key.set && held.is_empty() {
            let peak = std::mem::take(&mut *self.peak.borrow_mut());
            // Shift alone moves between the choices rather than choosing.
            if peak.split('+').any(|held| held != "SHIFT") {
                self.attempt(&peak);
            }
        }
    }

    /// Whether `key` is one of the set `id`'s own keys, as the arrows are Move focus's.
    fn is_set_key(&self, id: &str, key: gtk::gdk::Key) -> bool {
        let names: Vec<String> = [Some(key), Some(key.to_lower())]
            .into_iter()
            .flatten()
            .filter_map(|key| key.name().map(|name| name.to_string()))
            .map(|name| match name.as_str() {
                "ISO_Left_Tab" => "Tab".to_string(),
                _ => name,
            })
            .collect();
        self.state.borrow().rows.as_ref().is_some_and(|rows| {
            rows.binds
                .iter()
                .any(|bind| bind.id == id && names.contains(&bind.key))
        })
    }

    fn found(&self, spec: String) {
        self.state.borrow_mut().found = Some(spec);
        self.render_find();
        self.render_list();
    }
}

/// A keycap that listens: it shows the keys held as they're pressed.
fn listening_cap(text: &str) -> (gtk::Button, gtk::Label) {
    let live = gtk::Label::new(Some(&listening_text(text)));
    live.set_xalign(0.5);
    live.set_hexpand(true);
    let face = gtk::Box::builder()
        .valign(gtk::Align::Center)
        .css_classes(["cap", "listening"])
        .build();
    face.append(&live);
    let button = gtk::Button::builder()
        .child(&face)
        .valign(gtk::Align::Center)
        .css_classes(["cap-button"])
        .build();
    (button, live)
}

/// The keycap to focus in a row built again, or its first button: focus stays where it was.
fn first_focusable(widget: &gtk::Widget) -> Option<gtk::Widget> {
    find_button(widget, true).or_else(|| find_button(widget, false))
}

fn find_button(widget: &gtk::Widget, keycap: bool) -> Option<gtk::Widget> {
    if widget.is::<gtk::Button>() && (!keycap || widget.has_css_class("cap-button")) {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(inside) = child {
        if let Some(found) = find_button(&inside, keycap) {
            return Some(found);
        }
        child = inside.next_sibling();
    }
    None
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

/// Keycaps for `text`, one for each shortcut in it: a set such as `Alt+Tab  Alt+Shift+Tab`
/// lists two, which read as two keys.
fn caps_of(text: &str, classes: &[&str]) -> gtk::Box {
    let parts: Vec<&str> = text.split("  ").filter(|part| !part.is_empty()).collect();
    if parts.len() < 2 {
        return cap(text, classes);
    }
    let caps = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();
    for part in parts {
        caps.append(&cap(part, classes));
    }
    caps
}

/// The listening keycap's text: keys held so far in capitals, the prompt as written.
fn listening_text(text: &str) -> String {
    match text {
        "Press keys…" => text.to_string(),
        keys => keys.to_uppercase(),
    }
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

/// A button for one way out of a clash, with what it means under its name.
fn choice(name: &str, means: &str) -> gtk::Button {
    let inside = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let name_label = gtk::Label::builder().label(name).xalign(0.0).build();
    name_label.add_css_class("choice-name");
    inside.append(&name_label);
    inside.append(&label(means, "choice-means"));
    let button = gtk::Button::builder()
        .child(&inside)
        .css_classes(["choice"])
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
    block.append(&label("These can't be changed.", "row-sub"));
    let lines = gtk::Box::new(gtk::Orientation::Vertical, 0);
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
            line.append(&cap(fixed, &["locked"]));
        }
        lines.append(&line);
    }
    block.append(&lines);
    block.upcast()
}

/// What a key shows: its keys, or that it's off.
fn shown(key: &Key) -> String {
    match key.off() {
        true => "Off".to_string(),
        false => key.label.clone(),
    }
}

/// A set's keys with `held` before each shortcut in it: `Super+Tab  Super+Shift+Tab`.
fn with_held(held: &str, together: &str) -> String {
    together
        .split("  ")
        .map(|part| format!("{held}+{part}"))
        .collect::<Vec<_>>()
        .join("  ")
}

/// The keys of a set that stay as they are, such as `← → ↑ ↓` or `1–9`: as they are now, which
/// for the workspace keys may be F1–F9.
fn together(key: &Key) -> String {
    match key.off() {
        true => key
            .was_label
            .replace(&format!("{}+", held_label(&key.was)), ""),
        false => key.label.replace(&format!("{}+", held_label(&key.now)), ""),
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

/// The held keys as the specification writes them, as they are once `key` is pressed, or let go
/// when not `down`.
fn held_with(key: gtk::gdk::Key, state: gtk::gdk::ModifierType, down: bool) -> String {
    use gtk::gdk::ModifierType as M;
    let mut mask = state;
    let own = match key.name().as_deref().unwrap_or_default() {
        name if name.starts_with("Super") || name.starts_with("Hyper") => M::SUPER_MASK,
        name if name.starts_with("Control") => M::CONTROL_MASK,
        name if name.starts_with("Alt") || name.starts_with("Meta") => M::ALT_MASK,
        name if name.starts_with("Shift") => M::SHIFT_MASK,
        _ => M::empty(),
    };
    match down {
        true => mask.insert(own),
        false => mask.remove(own),
    }
    let parts: Vec<&str> = [
        (M::SUPER_MASK, "LOGO"),
        (M::CONTROL_MASK, "CTRL"),
        (M::ALT_MASK, "ALT"),
        (M::SHIFT_MASK, "SHIFT"),
    ]
    .into_iter()
    .filter(|(bit, _)| mask.contains(*bit))
    .map(|(_, part)| part)
    .collect();
    parts.join("+")
}

/// Both sets of held keys together, in the specification's order.
fn union(one: &str, other: &str) -> String {
    ["LOGO", "CTRL", "ALT", "SHIFT"]
        .into_iter()
        .filter(|part| one.split('+').chain(other.split('+')).any(|it| it == *part))
        .collect::<Vec<_>>()
        .join("+")
}

fn is_modifier_key(key: gtk::gdk::Key) -> bool {
    key.name().is_some_and(|name| is_modifier(&name))
}

fn bind_at<'a>(rows: &'a Rows, chord: &str) -> Option<&'a key_list::Bind> {
    let (held, name) = chord.rsplit_once('+').unwrap_or(("", chord));
    rows.binds
        .iter()
        .find(|bind| bind.held == held && bind.key == name)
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

/// The keys `query` names, when it reads as keys: held keys, then one more, as in `super h` or
/// `alt+f4`. Each is lower case, the held ones sorted, so two ways of writing them compare.
fn as_keys(query: &str) -> Option<Vec<String>> {
    let named: Vec<String> = query
        .split(|c: char| c.is_whitespace() || c == '+')
        .filter(|word| !word.is_empty())
        .map(|word| match word.to_lowercase().as_str() {
            "win" | "windows" | "logo" | "meta" | "cmd" => "super".to_string(),
            "control" => "ctrl".to_string(),
            word => word.to_string(),
        })
        .collect();
    let (last, held) = named.split_last()?;
    let held_keys = ["super", "ctrl", "alt", "shift"];
    if held.is_empty() || !held.iter().all(|word| held_keys.contains(&word.as_str())) {
        return None;
    }
    let mut held = held.to_vec();
    held.sort();
    held.push(last.clone());
    Some(held)
}

/// `keys` as a person would write them: `Alt+F4`.
fn written(keys: &[String]) -> String {
    keys.iter()
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Whether one of `row`'s keys is exactly `keys`.
fn has_keys(row: &Row, keys: &[String]) -> bool {
    row.keys
        .iter()
        .map(|key| &key.label)
        .chain(&row.fixed)
        .flat_map(|label| label.split("  "))
        .any(|label| as_keys(label).as_deref() == Some(keys))
}

/// Whether `row` is what `query` looks for: words in what it does, or its keys written with or
/// without the plus signs, as in `super h`.
fn matches(row: &Row, query: &str) -> bool {
    let bare = |text: &str| -> String {
        text.to_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '+')
            .collect()
    };
    let keys = bare(query);
    row.does.to_lowercase().contains(query)
        || row
            .keys
            .iter()
            .map(|key| &key.label)
            .chain(&row.fixed)
            .any(|label| !keys.is_empty() && bare(label).contains(&keys))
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
    fn a_set_offers_the_keys_held_with_it_and_keeps_the_rest() {
        assert_eq!(held_of(&key("focus", "LOGO+CTRL", true)), "LOGO+CTRL");
        assert_eq!(held_of(&key("close", "ALT+F4", false)), "ALT");
        assert_eq!(held_of(&key("screenshot", "Print", false)), "");
        let focus = Key {
            label: "Super+← → ↑ ↓".into(),
            was_label: "Super+← → ↑ ↓".into(),
            ..key("focus", "LOGO", true)
        };
        assert_eq!(together(&focus), "← → ↑ ↓");
    }

    #[test]
    fn a_set_moved_to_the_f_keys_names_them() {
        let workspaces = Key {
            now: "ALT".into(),
            label: "Alt+F1–F9".into(),
            was_label: "Super+1–9".into(),
            ..key("workspace", "LOGO", true)
        };
        assert_eq!(together(&workspaces), "F1–F9");
        let off = Key {
            now: String::new(),
            ..workspaces
        };
        assert_eq!(together(&off), "1–9");
    }

    #[test]
    fn keys_held_together_are_counted_once_in_order() {
        assert_eq!(union("CTRL", "LOGO"), "LOGO+CTRL");
        assert_eq!(union("LOGO+ALT", "ALT"), "LOGO+ALT");
        assert_eq!(union("", "SHIFT"), "SHIFT");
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
        assert!(matches(&row, "alt f4"), "keys typed with a space");
        assert!(matches(&row, "alt+f4"));
        assert!(!matches(&row, "zoom"));
    }

    #[test]
    fn keys_typed_in_full_find_the_row_they_belong_to() {
        let row = |label: &str| Row {
            does: "x".into(),
            keys: vec![Key {
                label: label.into(),
                ..key("x", "LOGO+e", false)
            }],
            fixed: vec![],
        };
        let typed = as_keys("super e").expect("keys");
        assert!(has_keys(&row("Super+E"), &typed));
        assert!(!has_keys(&row("Super+Esc"), &typed));
        assert_eq!(as_keys("shift+ctrl q"), as_keys("Ctrl+Shift+Q"));
        assert!(has_keys(
            &row("Alt+Tab  Alt+Shift+Tab"),
            &as_keys("alt shift tab").unwrap()
        ));
        assert!(as_keys("close window").is_none());
        assert_eq!(written(&as_keys("alt f4").unwrap()), "Alt+F4");
    }
}

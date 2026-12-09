//! The shortcut sheet (Super+/): every key, and the touchpad's swipes, in four groups.
//!
//! It is generated rather than written out: the bindings' rows come from the bindings themselves
//! and each action's own description, bullet time's from the table its key handling reads, so a
//! key added or changed shows up here without anyone remembering to list it.

use smithay::{
    backend::renderer::gles::GlesRenderer,
    input::keyboard::Keysym,
    utils::{Logical, Point, Rectangle, Size},
};

use slipstream_config::{Effects, KeyStyle};

use crate::{
    Slipstream, bullet, icons,
    keynames::KeyNames,
    keys::{self, Action, Binding, Group, Mods},
    miniature,
    paint::{self, Painted, Painter},
    panel::{self, DESIGN_PX},
    shortcuts::own::OwnKey,
    text::{self, Face, Style},
    tour::{self, CHAPTERS, LESSONS},
};

// The card's measurements, in design pixels: the explorer's frame.
const WIDTH: f32 = 1040.0;
const TOP: f32 = 130.0;
const MARGIN: f32 = 64.0;
const PADDING: f32 = panel::HEAD_INSET;
const HEAD_H: f32 = 64.0;
const COLUMN_GAP: f32 = 40.0;
const TITLE_H: f32 = 34.0;
const GROUP_GAP: f32 = 14.0;
/// A row's pitch, and the least it's squeezed to on a short screen.
const ROW: f32 = 30.0;
const ROW_MIN: f32 = 22.0;
const KEY_GAP: f32 = 6.0;
/// The foot, which says where keys are changed.
const FOOT_H: f32 = 44.0;
/// The corner folded over a key the person changed.
const FOLD: f32 = 7.0;
/// The tour's card is wider than the key list, so the miniature desktop on its left is big enough
/// to read: it takes this share of the card, at the screen's own shape, and what the lesson says
/// sits on the right.
const TOUR_WIDTH: f32 = 1400.0;
const TOUR_STAGE: f32 = 0.64;
const TOUR_ASPECT: f32 = 10.0 / 16.0;
const TOUR_GAP: f32 = 24.0;
const TOUR_COLUMN_GAP: f32 = 32.0;
const TOUR_FOOT_H: f32 = 52.0;
/// How often the moving miniature is repainted: often enough for its moves to read as smooth, and
/// only the miniature, since the words around it don't change.
const TOUR_FPS: f64 = 30.0;

/// One line of the sheet: its keycaps, what they do, and the bindings it stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub keys: Vec<String>,
    pub does: String,
    pub bindings: Vec<(Mods, Keysym)>,
}

/// A titled group of rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub group: Group,
    pub rows: Vec<Row>,
}

/// Keys that read as one set when they share modifiers: the arrows, the brackets and the digits.
/// Their order within the set.
fn set_rank(key: Keysym) -> Option<u32> {
    let rank = match key {
        Keysym::Left => 0,
        Keysym::Right => 1,
        Keysym::Up => 2,
        Keysym::Down => 3,
        Keysym::bracketleft | Keysym::braceleft => 4,
        Keysym::bracketright | Keysym::braceright => 5,
        Keysym::minus | Keysym::underscore => 6,
        Keysym::equal | Keysym::plus => 7,
        _ => 10 + keys::DIGITS.iter().position(|digit| *digit == key)? as u32,
    };
    Some(rank)
}

/// The keycaps for a row's bindings: one per modifier combination when its keys form a set
/// (`Super+← → ↑ ↓`, `Super+1–9`), otherwise one per key.
pub fn keycaps(bindings: &[(Mods, Keysym)]) -> Vec<String> {
    let mut by_mods: Vec<(Mods, Vec<Keysym>)> = Vec::new();
    for (mods, key) in bindings {
        match by_mods.iter_mut().find(|(held, _)| held == mods) {
            Some((_, keys)) => keys.push(*key),
            None => by_mods.push((*mods, vec![*key])),
        }
    }
    let mut caps: Vec<String> = Vec::new();
    for (mods, mut group) in by_mods {
        let mut names: Vec<String> = Vec::new();
        if group.len() > 1 && group.iter().all(|key| set_rank(*key).is_some()) {
            group.sort_by_key(|key| set_rank(*key));
            for key in &group {
                let name = keys::key_name(*key);
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            let digits: Vec<u32> = names.iter().filter_map(|name| name.parse().ok()).collect();
            let run = digits.len() == names.len()
                && digits.len() > 2
                && digits.windows(2).all(|pair| pair[1] == pair[0] + 1);
            let joined = if run {
                format!("{}–{}", digits[0], digits[digits.len() - 1])
            } else {
                names.join(" ")
            };
            caps.push(keys::mods_prefix(mods) + &joined);
        } else {
            for key in group {
                // Enter is drawn as its symbol on every keycap.
                let cap = match key {
                    Keysym::Return | Keysym::KP_Enter => keys::mods_prefix(mods) + "⏎",
                    _ => keys::label(mods, key),
                };
                if !caps.contains(&cap) {
                    caps.push(cap);
                }
            }
        }
    }
    caps
}

/// The three-finger swipes' keycaps (`input/swipe.rs`).
const SWIPE_SIDEWAYS: &str = "3 fingers ← →";
const SWIPE_UP_DOWN: &str = "3 fingers ↑ ↓";

/// The sheet's sections for `bindings`, in `Group::ALL`'s order: each group's bindings merged by
/// what they do, bullet time's keys after its own binding, and the panels' shared keys last.
/// `tap` is whether a tapped Super opens the explorer.
pub fn sections(bindings: &[Binding], tap: bool) -> Vec<Section> {
    let mut sections: Vec<Section> = Group::ALL
        .iter()
        .map(|group| Section {
            group: *group,
            rows: Vec::new(),
        })
        .collect();
    for binding in bindings {
        // The laptop's own keys are left out: play, volume, mute and brightness have pictures on
        // them and work the same on every machine anyone has used. Listing them fills a column
        // with things nobody came here to look up. Print stays — that it saves a screenshot to
        // Pictures and copies it is not written on the key.
        if keys::is_hardware_key(binding.key) {
            continue;
        }
        let group = binding.action.group();
        let does = binding.action.describe();
        let Some(section) = sections.iter_mut().find(|section| section.group == group) else {
            continue;
        };
        match section.rows.iter_mut().find(|row| row.does == does) {
            Some(row) => row.bindings.push((binding.mods, binding.key)),
            None => section.rows.push(Row {
                keys: Vec::new(),
                does: does.to_string(),
                bindings: vec![(binding.mods, binding.key)],
            }),
        }
    }
    for section in &mut sections {
        for row in &mut section.rows {
            row.keys = keycaps(&row.bindings);
        }
        let fixed = |keys: &[&str], does: &str| Row {
            keys: keys.iter().map(|key| key.to_string()).collect(),
            does: does.to_string(),
            bindings: Vec::new(),
        };
        match section.group {
            // The explorer's row goes at the top, where the key that opens most things belongs,
            // and the keys that open one app each come next, ahead of the keys for windows.
            // A tapped Super is no binding — nothing is held with it — so the sheet adds it.
            Group::AppsAndWindows => {
                let launches = |row: &Row| {
                    bindings.iter().any(|binding| {
                        matches!(binding.action, Action::Launch(_))
                            && row.bindings.contains(&(binding.mods, binding.key))
                    })
                };
                section.rows.sort_by_key(|row| !launches(row));
                let apps = Action::Explorer.describe();
                let mut row = match section.rows.iter().position(|row| row.does == apps) {
                    Some(at) => section.rows.remove(at),
                    None => fixed(&[], apps),
                };
                if tap {
                    row.keys.insert(0, "Super".to_string());
                }
                if !row.keys.is_empty() {
                    section.rows.insert(0, row);
                }
            }
            // Fingers move the workspaces as they'd move a page, so ← is the next one.
            Group::WorkspacesAndArranging => section.rows.push(fixed(
                &[SWIPE_SIDEWAYS],
                "touchpad: next, previous workspace",
            )),
            // Inside bullet time the sideways swipe still moves along the workspaces, as on the
            // desktop, so it isn't listed twice.
            Group::BulletTime => {
                section
                    .rows
                    .push(fixed(&[SWIPE_UP_DOWN], "touchpad: open, and back out"));
                section
                    .rows
                    .extend(bullet::KEYS.iter().map(|row| fixed(&[row.keys], row.does)));
            }
            // The panels' own keys (Esc, Tab, the arrows, Enter) are the ones every list answers
            // to, so they aren't listed. A held Caps Lock is nobody's habit.
            Group::PanelsAndSystem => section
                .rows
                .push(fixed(&["Caps Lock"], "hold: keep the screen on, or stop")),
        }
    }
    sections
}

/// Every row of `style`'s sheet as text, for the Settings app: each group's title on a line of
/// its own, then a line per row, starting with a tab, of what it does and its keycaps, separated
/// by tabs.
pub fn listing(style: KeyStyle, bindings: &[Binding]) -> String {
    let mut text = String::new();
    for section in sections(bindings, keys::taps_super(style)) {
        if section.rows.is_empty() {
            continue;
        }
        text.push_str(section.group.title());
        text.push('\n');
        for row in section.rows {
            text.push('\t');
            text.push_str(&row.does);
            for key in &row.keys {
                text.push('\t');
                text.push_str(key);
            }
            text.push('\n');
        }
    }
    text
}

/// The bindings worth listing with `screens` screens: the ones that move between screens only
/// once there is a second.
fn for_screens(bindings: &[Binding], screens: usize) -> Vec<Binding> {
    bindings
        .iter()
        .filter(|binding| {
            screens > 1
                || !matches!(
                    binding.action,
                    Action::NextScreen | Action::MoveToNextScreen | Action::SwapScreens
                )
        })
        .copied()
        .collect()
}

/// The rows of `sections` that match `query` by what they do or by their keys, and the sections
/// left with any.
fn filtered(sections: Vec<Section>, query: &str) -> Vec<Section> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return sections;
    }
    sections
        .into_iter()
        .map(|mut section| {
            section.rows.retain(|row| {
                row.does.to_lowercase().contains(&query)
                    || row
                        .keys
                        .iter()
                        .any(|key| key.to_lowercase().replace('⏎', "enter").contains(&query))
            });
            section
        })
        .filter(|section| !section.rows.is_empty())
        .collect()
}

pub enum Outcome {
    Nothing,
    Close,
    /// The keys are to follow this style from now on.
    KeyStyle(KeyStyle),
}

/// Everything the painted sheet depends on.
#[derive(Clone, PartialEq)]
struct Look {
    query: String,
    /// The tour's lesson, and whether one of its keys has been tried. The moving miniature is
    /// painted apart from the card, so the card is only repainted when these change.
    tour: Option<(usize, bool)>,
    screen: Size<i32, Logical>,
    scale: f64,
    ring: u32,
    accent: u32,
    style: KeyStyle,
    /// How many screens there are: with one, the keys between screens have nothing to do.
    screens: usize,
    own: Vec<OwnKey>,
    moved: Vec<(Mods, Keysym)>,
    /// The key that opens Settings, where keys are changed; empty when it has none.
    settings_key: String,
}

/// Everything the tour's miniature depends on: the lesson, the moment in its loop and the rain's
/// clock, both in steps of `TOUR_FPS`, and what it copies from the real desktop.
#[derive(Clone, PartialEq)]
struct StageLook {
    step: usize,
    moment: u64,
    clock: u64,
    screen: Size<i32, Logical>,
    scale: f64,
    ring: u32,
    bullet: u32,
    effects: Effects,
    style: KeyStyle,
    /// The bar is a floating strip.
    strip: bool,
}

/// Where the tour is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Touring {
    step: usize,
    /// When the lesson's loop started.
    since: f64,
    /// Whether one of the lesson's keys has been tried on it.
    tried: bool,
    /// A point in the loop the miniature is held at, for the debug steps that record it.
    held: Option<f32>,
}

impl Touring {
    fn at(step: usize, now: f64) -> Self {
        Self {
            step,
            since: now,
            tried: false,
            held: None,
        }
    }
}

/// The tour card's measurements, in design pixels from its frame's corner: its size, and where
/// the miniature sits in it.
struct TourLayout {
    width: f32,
    height: f32,
    stage: (f32, f32, f32, f32),
}

fn tour_layout(screen: Size<i32, Logical>) -> TourLayout {
    let (screen_w, screen_h) = (screen.w as f32 / DESIGN_PX, screen.h as f32 / DESIGN_PX);
    let around = HEAD_H + 2.0 * TOUR_GAP + TOUR_FOOT_H;
    // As wide as it can be, short of running off the bottom of a short screen.
    let tallest = (screen_h - TOP - 40.0 - around).max(160.0);
    let width = TOUR_WIDTH
        .min(screen_w - 80.0)
        .min(tallest / TOUR_ASPECT / TOUR_STAGE + 2.0 * PADDING)
        .max(560.0);
    let sw = ((width - 2.0 * PADDING) * TOUR_STAGE).round();
    let sh = (sw * TOUR_ASPECT).round();
    TourLayout {
        width,
        height: HEAD_H + TOUR_GAP + sh + TOUR_GAP + TOUR_FOOT_H,
        stage: (PADDING, HEAD_H + TOUR_GAP, sw, sh),
    }
}

#[derive(Default)]
pub struct Sheet {
    open: bool,
    opened_at: f64,
    /// Its way in and out.
    pub(crate) drawer: crate::panel::Drawer,
    /// Where the card's corner settles, and the miniature's while the tour shows it.
    at: (Point<f64, Logical>, Option<Point<f64, Logical>>),
    /// The tour's lesson, or `None` for the key list.
    tour: Option<Touring>,
    query: String,
    pub reduced_motion: bool,
    shown: Option<Look>,
    painted: Option<Painted>,
    stage_shown: Option<StageLook>,
    stage: Option<Painted>,
    /// The card, in logical pixels on the screen.
    frame: Rectangle<f64, Logical>,
    /// The tour's keys, named in the style the keys follow.
    names: KeyNames,
}

/// What the key list lists: the bindings in force, written in a keyboard style, with the screen
/// keys only when there is more than one screen, and the person's own shortcuts that work.
#[derive(Clone, Copy)]
pub struct Listing<'a> {
    pub bindings: &'a [Binding],
    /// The keys the person moved, marked on their keycaps.
    pub moved: &'a [(Mods, Keysym)],
    pub style: KeyStyle,
    pub screens: usize,
    pub own: &'a [OwnKey],
}

/// `sections` with the person's own shortcuts at the end of the apps' group, each as "open" and
/// the app's name.
fn with_own(mut sections: Vec<Section>, own: &[OwnKey]) -> Vec<Section> {
    if let Some(section) = sections
        .iter_mut()
        .find(|section| section.group == Group::AppsAndWindows)
    {
        section.rows.extend(own.iter().map(|own| Row {
            keys: vec![own.trigger.label()],
            does: own.says(),
            bindings: vec![(own.trigger.mods, own.trigger.key)],
        }));
    }
    sections
}

impl Sheet {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, now: f64) {
        self.open = true;
        self.opened_at = now;
        self.drawer.open(now);
        self.tour = None;
        self.query.clear();
        self.shown = None;
    }

    /// Starts the tour, from the sheet or straight from the wallpaper's prompt.
    pub fn start_tour(&mut self, now: f64) {
        self.open = true;
        self.opened_at = now;
        self.drawer.open(now);
        self.tour = Some(Touring::at(0, now));
        self.query.clear();
        self.shown = None;
    }

    /// Opens the tour at lesson `step`, its miniature held at `t` of the way through its loop if
    /// given: what the debug steps record frames with.
    pub fn hold_tour(&mut self, step: usize, t: Option<f32>, now: f64) {
        self.start_tour(now);
        self.tour = Some(Touring {
            held: t,
            ..Touring::at(step.min(LESSONS.len() - 1), now)
        });
    }

    /// Back from the tour to the key list.
    pub fn leave_tour(&mut self) {
        self.tour = None;
        self.shown = None;
    }

    /// A binding pressed on the tour. One the lesson teaches plays its move on the miniature at
    /// once, rather than on the real windows, and the lesson marks it tried. Returns whether the
    /// tour took it.
    pub fn practise(&mut self, action: &Action, now: f64) -> bool {
        let Some(touring) = self.tour.as_mut() else {
            return false;
        };
        let length = tour::loop_secs(touring.step);
        let at = touring
            .held
            .unwrap_or_else(|| ((now - touring.since).rem_euclid(length) / length) as f32);
        let Some(t) = tour::practise(touring.step, action, at) else {
            return false;
        };
        touring.since = now - t as f64 * tour::loop_secs(touring.step);
        touring.tried = true;
        touring.held = None;
        true
    }

    pub fn touring(&self) -> bool {
        self.tour.is_some()
    }

    pub fn close(&mut self) {
        self.open = false;
        self.tour = None;
        self.shown = None;
        let (at, stage_at) = self.at;
        let stage = self
            .stage
            .take()
            .zip(stage_at)
            .map(|(stage, at)| crate::flow::Layer::new(stage, at));
        let picture = self
            .painted
            .take()
            .map(|painted| crate::flow::Layer::new(painted, at));
        self.drawer
            .close(stage.into_iter().chain(picture).collect());
        self.stage_shown = None;
    }

    /// Paints its text again next frame: a face for characters it lacked has landed.
    pub fn forget_painted_text(&mut self) {
        self.shown = None;
    }

    /// A key while it's open. On the tour, Enter and the arrows step through the lessons and Esc
    /// goes back to the list. Otherwise typing filters the rows; Esc clears the filter, then
    /// closes.
    pub fn key(&mut self, sym: Keysym, ch: Option<char>, now: f64) -> Outcome {
        if let Some(Touring { step, .. }) = self.tour {
            let chosen = tour::STYLE_KEYS
                .iter()
                .find(|(key, ..)| step == tour::CHOOSE_KEYS && *key == sym);
            if let Some((_, _, style)) = chosen {
                if let Some(touring) = self.tour.as_mut() {
                    touring.tried = true;
                }
                self.shown = None;
                return Outcome::KeyStyle(*style);
            }
            match sym {
                Keysym::Escape => self.tour = None,
                Keysym::Return | Keysym::KP_Enter | Keysym::Right | Keysym::Down => {
                    match step + 1 < LESSONS.len() {
                        // Past the last lesson it goes back to the list it came from.
                        false => self.tour = None,
                        true => self.tour = Some(Touring::at(step + 1, now)),
                    }
                }
                Keysym::Left | Keysym::Up => {
                    self.tour = Some(Touring::at(step.saturating_sub(1), now));
                }
                Keysym::Home => self.tour = Some(Touring::at(0, now)),
                _ => return Outcome::Nothing,
            }
            self.shown = None;
            return Outcome::Nothing;
        }
        // The first row of the list starts it.
        if matches!(sym, Keysym::Return | Keysym::KP_Enter) {
            self.start_tour(now);
            return Outcome::Nothing;
        }
        match sym {
            Keysym::Escape if !self.query.is_empty() => self.query.clear(),
            Keysym::Escape => return Outcome::Close,
            Keysym::BackSpace => {
                self.query.pop();
            }
            _ => {
                if let Some(ch) = ch.filter(|ch| !ch.is_control()) {
                    self.query.push(ch);
                }
            }
        }
        Outcome::Nothing
    }

    /// Whether a point in logical pixels on the screen is on the card.
    pub fn contains(&self, pos: Point<f64, Logical>) -> bool {
        self.frame.contains(pos)
    }

    pub fn element(
        &mut self,
        renderer: &mut GlesRenderer,
        frame: crate::panel::Frame,
        listing: Listing,
        (ring, bullet): (u32, u32),
        effects: Effects,
        out: &mut impl Extend<crate::flow::FlowElement>,
    ) -> Option<crate::flow::Reveal> {
        let Listing {
            bindings,
            moved,
            style,
            screens,
            own,
        } = listing;
        let (screen, scale, now) = (frame.size, frame.scale, frame.time);
        if !self.open {
            return None;
        }
        if !self.names.follows(style, bindings) {
            self.names = KeyNames::new(style, bindings);
        }
        let look = Look {
            query: self.query.clone(),
            tour: self.tour.map(|touring| (touring.step, touring.tried)),
            screen,
            scale,
            ring,
            accent: frame.accent,
            style,
            screens,
            own: own.to_vec(),
            moved: moved.to_vec(),
            settings_key: keys::binding_for(bindings, Action::Launch(keys::App::Settings))
                .map(|binding| keys::label(binding.mods, binding.key))
                .unwrap_or_default(),
        };
        if self.shown.as_ref() != Some(&look) {
            self.painted = match self.tour {
                Some(touring) => paint_tour(&look, touring.step, touring.tried, &self.names),
                None => {
                    let tap = keys::taps_super(style);
                    let bindings = for_screens(bindings, screens);
                    let sections = with_own(sections(&bindings, tap), own);
                    let sections = filtered(sections, &look.query);
                    paint(&look, &sections)
                }
            };
            self.shown = Some(look);
        }
        // The miniature moves, so it is repainted as its loop turns, in steps of `TOUR_FPS`;
        // reduced motion holds it on what the lesson is about, without the moving.
        let stage_look = self.tour.map(|touring| {
            let length = tour::loop_secs(touring.step);
            let running = now - touring.since;
            let t = match touring.held {
                Some(t) => t,
                None if self.reduced_motion => LESSONS[touring.step].still,
                None => (running / length).rem_euclid(1.0) as f32,
            };
            let clock = match touring.held {
                Some(t) => t as f64 * length,
                None if self.reduced_motion => 0.0,
                None => running,
            };
            StageLook {
                step: touring.step,
                moment: (t as f64 * length * TOUR_FPS).round() as u64,
                clock: (clock * TOUR_FPS) as u64,
                screen,
                scale,
                ring,
                bullet,
                effects,
                style,
                strip: frame.bar.floating,
            }
        });
        if self.stage_shown != stage_look {
            let names = &self.names;
            self.stage = stage_look
                .as_ref()
                .and_then(|look| paint_stage(look, names));
            self.stage_shown = stage_look;
        }
        let painted = self.painted.as_ref()?;
        let at = Point::<f64, Logical>::from((
            ((screen.w - painted.logical.w) / 2) as f64,
            ((TOP - MARGIN) * DESIGN_PX) as f64,
        ));
        self.frame = crate::flow::card_in(at, painted.logical, MARGIN, 0.0);
        // The miniature rides in front of the card, in the place the card leaves for it.
        let stage_at = self
            .stage
            .as_ref()
            .filter(|_| self.tour.is_some())
            .map(|_| {
                let (sx, sy, ..) = tour_layout(screen).stage;
                at + Point::<f64, Logical>::from((
                    (((MARGIN + sx) * DESIGN_PX) as f64).round(),
                    (((MARGIN + sy) * DESIGN_PX) as f64).round(),
                ))
            });
        self.at = (at, stage_at);
        let stage = self.stage.as_ref().zip(stage_at);
        let shown = crate::flow::Layers::new(
            crate::flow::Shown::new(painted, at),
            stage.map(|(stage, at)| crate::flow::Shown::new(stage, at)),
        );
        Some(
            self.drawer
                .show(renderer, frame, self.frame, shown.as_slice(), out),
        )
    }
}

/// How tall a column of sections is at a row pitch of `pitch`.
fn column_height(sections: &[&Section], pitch: f32) -> f32 {
    sections
        .iter()
        .map(|section| TITLE_H + section.rows.len() as f32 * pitch)
        .sum::<f32>()
        + sections.len().saturating_sub(1) as f32 * GROUP_GAP
}

/// The tour's card: the chapters across the top, a place for the miniature, why the lesson's
/// move works the way it does, what it's like for hands that know Windows, its keys to try, and
/// how far through the tour this is.
fn paint_tour(look: &Look, step: usize, tried: bool, names: &KeyNames) -> Option<Painted> {
    let lesson = LESSONS.get(step)?;
    let layout = tour_layout(look.screen);
    let (width, height) = (layout.width, layout.height);
    let logical = Size::<i32, Logical>::from((
        ((width + 2.0 * MARGIN) * DESIGN_PX).ceil() as i32,
        ((height + 2.0 * MARGIN) * DESIGN_PX).ceil() as i32,
    ));
    let device = (
        (logical.w as f64 * look.scale).round().max(1.0) as i32,
        (logical.h as f64 * look.scale).round().max(1.0) as i32,
    );
    let f = look.scale as f32 * DESIGN_PX;
    let mut p = Painter::new(device.0 as u32, device.1 as u32, f)?;
    let (fx, fy) = (MARGIN, MARGIN);
    panel::glass(&mut p, fx, fy, width, height);

    // The head: the chapters, this one lit, and the way out. The marks along the foot say how
    // far along.
    let centre = fy + HEAD_H / 2.0;
    let mut x = fx + PADDING;
    for (n, chapter) in CHAPTERS.iter().enumerate() {
        let (face, ink) = match n.cmp(&lesson.chapter) {
            std::cmp::Ordering::Equal => (Face::BodyBold, panel::INK),
            std::cmp::Ordering::Less => (Face::Body, panel::SECONDARY),
            std::cmp::Ordering::Greater => (Face::Body, panel::PLACEHOLDER),
        };
        let w = p.text(chapter, x, centre, &Style::new(face, 15.0, ink));
        if n == lesson.chapter {
            p.fill(x, fy + HEAD_H - 2.0, w, 2.0, 1.0, look.accent);
        }
        x += w + 26.0;
    }
    panel::key_hint(&mut p, fx + width - PADDING, centre, &["Esc"], "every key");
    p.fill(fx, fy + HEAD_H, width, 1.0, 0.0, panel::DIVIDER);
    p.piece(fx, fy, width, HEAD_H);

    // The miniature's place, filled in case a frame shows before it's painted.
    let (sx, sy, sw, sh) = layout.stage;
    let (sx, sy) = (fx + sx, fy + sy);
    p.border(sx - 1.0, sy - 1.0, sw + 2.0, sh + 2.0, 9.0, 1.0, 0xffffff1f);
    p.fill(sx, sy, sw, sh, 8.0, 0x0b0d12ff);
    panel::piece(&mut p, sx, sy, sw, sh);

    // The words, beside it.
    let cx = sx + sw + TOUR_COLUMN_GAP;
    let cw = fx + width - PADDING - cx;
    let mut y = sy + 12.0;
    panel::piece(&mut p, cx, sy, cw, fy + height - PADDING - sy);
    let title = Style::new(Face::BodyBold, 26.0, panel::BRIGHT);
    for line in text::wrap(lesson.title, &title, cw) {
        p.text(&line, cx, y, &title);
        y += 32.0;
    }
    y += 8.0;
    let why = Style::new(Face::Body, 16.0, panel::PROSE);
    for line in text::wrap(&names.fill(lesson.why), &why, cw) {
        p.text(&line, cx, y, &why);
        y += 24.0;
    }
    // What it's like coming from Windows, for hands that follow Windows' keys.
    if let Some(habit) = lesson.habit.filter(|_| names.style() == KeyStyle::Windows) {
        y += 14.0;
        p.text("FROM WINDOWS", cx, y, &panel::section_style());
        y += 22.0;
        let words = Style::new(Face::Body, 15.0, panel::SECONDARY);
        for line in text::wrap(habit, &words, cw) {
            p.text(&line, cx, y, &words);
            y += 22.0;
        }
    }

    // Its keys, along the miniature's foot: to try now, on the miniature.
    let keys_y = sy + sh - paint::KEYCAP_H / 2.0 - 2.0;
    if !lesson.keys.is_empty() {
        p.text("TRY IT", cx, keys_y - 26.0, &panel::section_style());
    }
    let mut key_x = cx;
    for key in lesson.keys {
        key_x += p.keycap(&names.cap(key), key_x, keys_y) + KEY_GAP;
    }
    // The lesson that chooses the keys has the three choices there instead, the one in force lit.
    if step == tour::CHOOSE_KEYS {
        p.text("CHOOSE", cx, keys_y - 26.0, &panel::section_style());
        let ring = look.ring | 0xff;
        for (_, cap, style) in tour::STYLE_KEYS {
            key_x += p.keycap(cap, key_x, keys_y) + 8.0;
            let name = style.label().trim_end_matches(" style");
            let (face, ink) = match style == names.style() {
                true => (Face::BodyBold, ring),
                false => (Face::Body, panel::SECONDARY),
            };
            key_x += p.text(name, key_x, keys_y, &Style::new(face, 15.0, ink)) + 22.0;
        }
    }
    if tried && step != tour::CHOOSE_KEYS {
        let ring = look.ring | 0xff;
        p.icon(icons::TICK, key_x + 6.0, keys_y - 8.0, 16.0, Some(ring));
        p.text(
            "Got it",
            key_x + 26.0,
            keys_y,
            &Style::new(Face::BodyBold, 14.0, ring),
        );
    }

    // The foot: a mark for every lesson, grouped by chapter, and the keys that move on.
    let foot = fy + height - TOUR_FOOT_H;
    p.fill(fx, foot, width, 1.0, 0.0, panel::DIVIDER);
    let centre = foot + TOUR_FOOT_H / 2.0;
    let mut mark_x = fx + PADDING;
    for (n, each) in LESSONS.iter().enumerate() {
        if n > 0 && each.chapter != LESSONS[n - 1].chapter {
            mark_x += 10.0;
        }
        let shade = match n.cmp(&step) {
            std::cmp::Ordering::Less => 0xffffff59,
            std::cmp::Ordering::Equal => look.accent,
            std::cmp::Ordering::Greater => 0xffffff1f,
        };
        p.fill(mark_x, centre - 1.5, 16.0, 3.0, 1.5, shade);
        mark_x += 20.0;
    }
    let next = if step + 1 < LESSONS.len() {
        "next"
    } else {
        "every key"
    };
    let start = panel::key_hint(&mut p, fx + width - PADDING, centre, &["⏎"], next);
    if step > 0 {
        panel::key_hint(&mut p, start - panel::HINT_GAP, centre, &["←"], "back");
    }
    Some(Painted::from_painter(p, logical, look.scale))
}

/// The tour's miniature at one moment, painted at the screen's scale to sit in the card's place
/// for it.
fn paint_stage(look: &StageLook, names: &KeyNames) -> Option<Painted> {
    let layout = tour_layout(look.screen);
    let (_, _, sw, sh) = layout.stage;
    let logical = Size::<i32, Logical>::from((
        (sw * DESIGN_PX).round() as i32,
        (sh * DESIGN_PX).round() as i32,
    ));
    let length = tour::loop_secs(look.step);
    let t = (look.moment as f64 / TOUR_FPS / length) as f32;
    let scene = tour::scene(look.step, t.min(1.0));
    let mini = miniature::Look {
        ring: look.ring,
        bullet: look.bullet,
        effects: look.effects,
        strip: look.strip,
        secs: (look.clock as f64 / TOUR_FPS) as f32,
        keys: names,
    };
    Painted::new(logical, look.scale, |p| {
        // Laid out on the miniature's own grid and scaled to fill its place, so everything in it
        // grows with the card.
        p.f = look.scale as f32 * DESIGN_PX * sw / miniature::WIDTH;
        // Its shadows move with its windows every frame; keeping them would only crowd the
        // panels' cards out of the shared cache.
        p.cache_layers = false;
        miniature::paint(p, &scene, &mini);
        p.round_corners(7.0);
    })
}

/// What Esc does on the list, for its hint: it clears a filter first, then closes.
fn escape_does(query: &str) -> &'static str {
    if query.is_empty() { "close" } else { "clear" }
}

fn paint(look: &Look, sections: &[Section]) -> Option<Painted> {
    let screen_w = look.screen.w as f32 / DESIGN_PX;
    let screen_h = look.screen.h as f32 / DESIGN_PX;
    let width = WIDTH.min(screen_w - 40.0).max(480.0);
    // Left: apps, windows and workspaces; right: bullet time, the panels and the system.
    let left: Vec<&Section> = sections
        .iter()
        .filter(|section| {
            matches!(
                section.group,
                Group::AppsAndWindows | Group::WorkspacesAndArranging
            )
        })
        .collect();
    let right: Vec<&Section> = sections
        .iter()
        .filter(|section| !left.contains(section))
        .collect();
    // Rows close up on a screen too short for them at full pitch.
    let room = screen_h - TOP - 24.0 - HEAD_H - 16.0 - PADDING - FOOT_H;
    let pitch = [&left, &right]
        .iter()
        .filter(|column| !column.is_empty())
        .map(|column| {
            let rows: usize = column.iter().map(|section| section.rows.len()).sum();
            let fixed = column_height(column, 0.0);
            ((room - fixed) / rows.max(1) as f32).clamp(ROW_MIN, ROW)
        })
        .fold(ROW, f32::min);
    let body_h = column_height(&left, pitch)
        .max(column_height(&right, pitch))
        .max(40.0);
    let height = HEAD_H + 16.0 + body_h + PADDING + FOOT_H;
    let logical = Size::<i32, Logical>::from((
        ((width + 2.0 * MARGIN) * DESIGN_PX).ceil() as i32,
        ((height + 2.0 * MARGIN) * DESIGN_PX).ceil() as i32,
    ));
    let device = (
        (logical.w as f64 * look.scale).round().max(1.0) as i32,
        (logical.h as f64 * look.scale).round().max(1.0) as i32,
    );
    let f = look.scale as f32 * DESIGN_PX;
    let mut p = Painter::new(device.0 as u32, device.1 as u32, f)?;
    let (fx, fy) = (MARGIN, MARGIN);
    panel::glass(&mut p, fx, fy, width, height);

    // The head: the filter, and the keys that close it.
    let centre = fy + HEAD_H / 2.0;
    let x = fx + PADDING;
    if look.query.is_empty() {
        p.text(
            "Keyboard shortcuts",
            x,
            centre,
            &Style::new(Face::Body, 22.0, panel::INK),
        );
        let title_w = text::width(
            "Keyboard shortcuts",
            &Style::new(Face::Body, 22.0, panel::INK),
        );
        p.text(
            "type to filter",
            x + title_w + 16.0,
            centre + 1.0,
            &Style::new(Face::Body, 15.0, panel::PLACEHOLDER),
        );
    } else {
        let typed = p.text(
            &look.query,
            x,
            centre,
            &Style::new(Face::Body, 22.0, panel::BRIGHT),
        );
        p.fill(x + typed + 2.0, centre - 11.0, 3.0, 22.0, 0.0, look.accent);
    }
    let start = panel::key_hint(
        &mut p,
        fx + width - PADDING,
        centre,
        &["Esc"],
        escape_does(&look.query),
    );
    // The way into the tour, to the left of the key that closes the sheet, on the key already
    // under a finger.
    if look.query.is_empty() {
        panel::key_hint(
            &mut p,
            start - panel::HINT_GAP,
            centre,
            &["⏎"],
            "take the tour",
        );
    }
    p.fill(fx, fy + HEAD_H, width, 1.0, 0.0, panel::DIVIDER);
    p.piece(fx, fy, width, HEAD_H);

    let column_w = (width - 2.0 * PADDING - COLUMN_GAP) / 2.0;
    let title = panel::section_style();
    let does = Style::new(Face::Body, 15.0, 0xcdd6f4ff);
    let top = fy + HEAD_H + 16.0;
    if sections.is_empty() {
        p.text(
            &format!("No keys match “{}”.", look.query.trim()),
            fx + PADDING,
            top + 20.0,
            &Style::new(Face::Body, 16.0, panel::HINT),
        );
    }
    for (column, list) in [left, right].iter().enumerate() {
        let x0 = fx + PADDING + column as f32 * (column_w + COLUMN_GAP);
        // The keycaps take as much of the column as the widest row's need, and no more than half.
        let keys_w = list
            .iter()
            .flat_map(|section| &section.rows)
            .map(|row| {
                row.keys
                    .iter()
                    .map(|key| paint::keycap_width(key) + KEY_GAP)
                    .sum::<f32>()
            })
            .fold(0.0, f32::max)
            .min(column_w / 2.0);
        let mut y = top;
        for section in list {
            let section_top = y;
            p.text(
                &section.group.title().to_uppercase(),
                x0,
                y + TITLE_H / 2.0,
                &title,
            );
            y += TITLE_H;
            for row in &section.rows {
                let centre = y + pitch / 2.0;
                let moved: Vec<(Mods, Keysym)> = row
                    .bindings
                    .iter()
                    .filter(|binding| look.moved.contains(binding))
                    .copied()
                    .collect();
                let marked = keycaps(&moved);
                // The first keys are the row's own; any that would run into the words are left
                // to the search, which still finds the row by them.
                let mut key_x = x0;
                for key in &row.keys {
                    let width = paint::keycap_width(key);
                    if key_x + width > x0 + keys_w {
                        break;
                    }
                    let drawn = p.keycap(key, key_x, centre);
                    if marked.contains(key) {
                        let top = centre - paint::KEYCAP_H / 2.0;
                        p.corner_fold(key_x + drawn, top, FOLD, panel::INK);
                    }
                    key_x += drawn + KEY_GAP;
                }
                let does_x = x0 + keys_w + 10.0;
                let room = x0 + column_w - does_x;
                p.text(
                    &text::ellipsize(&row.does, &does, room),
                    does_x,
                    centre,
                    &does,
                );
                y += pitch;
            }
            panel::piece(&mut p, x0, section_top, column_w, y - section_top);
            y += GROUP_GAP;
        }
    }
    paint_foot(&mut p, look, (fx, fy + height - FOOT_H, width));
    Some(Painted::from_painter(p, logical, look.scale))
}

/// The foot: what the folded corner means, when a key has one, and where keys are changed.
fn paint_foot(p: &mut Painter, look: &Look, (x, y, width): (f32, f32, f32)) {
    p.fill(x, y, width, 1.0, 0.0, panel::DIVIDER);
    let centre = y + FOOT_H / 2.0;
    let words = Style::new(Face::Body, 13.0, panel::HINT);
    if !look.moved.is_empty() {
        let left = x + PADDING;
        let blank = p.keycap("", left, centre);
        p.corner_fold(
            left + blank,
            centre - paint::KEYCAP_H / 2.0,
            FOLD,
            panel::INK,
        );
        p.text("a key you changed", left + blank + 8.0, centre, &words);
    }
    let says = "Change any key in Settings › Shortcuts";
    let mut right = x + width - PADDING - text::width(says, &words);
    p.text(says, right, centre, &words);
    if !look.settings_key.is_empty() {
        right -= paint::keycap_width(&look.settings_key) + 8.0;
        p.keycap(&look.settings_key, right, centre);
    }
    p.piece(x, y, width, FOOT_H);
}

impl Slipstream {
    /// Super+/: the shortcut sheet opens, or closes.
    pub fn toggle_sheet(&mut self) {
        // From the tour, Super+/ goes to the key list, which is what the last lesson says it does.
        if self.sheet.touring() {
            self.sheet.leave_tour();
            return;
        }
        if self.sheet.is_open() {
            self.sheet.close();
            return;
        }
        self.close_panels();
        let now = self.clock.tick();
        self.sheet.reduced_motion = self.clock.reduced_motion;
        self.sheet.open(now);
    }

    pub fn sheet_key(&mut self, sym: Keysym, ch: Option<char>) {
        let now = self.clock.tick();
        match self.sheet.key(sym, ch, now) {
            Outcome::Nothing => {}
            Outcome::Close => self.sheet.close(),
            Outcome::KeyStyle(style) => {
                self.change_settings(|settings| settings.keys.style = style)
            }
        }
    }

    /// A click while the sheet is open, in logical pixels from the output's corner: outside the
    /// card it closes, and on a bar button that button then does its own thing.
    pub fn sheet_click(&mut self, x: f64, y: f64) {
        if self.sheet.contains(Point::from((x, y))) {
            return;
        }
        self.sheet.close();
        let target = (!self.fullscreen_on_screen())
            .then(|| self.focused_bar_target(x, y))
            .flatten();
        if let Some(target) = target {
            self.bar_clicked(target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bindings_for(style: KeyStyle) -> Vec<Binding> {
        keys::checked(keys::defaults(style), style)
    }

    #[test]
    fn the_settings_apps_listing_has_every_row_of_the_sheet() {
        for style in KeyStyle::ALL {
            let sections = sections(&bindings_for(style), keys::taps_super(style));
            let listing = listing(style, &bindings_for(style));
            let rows: Vec<&str> = listing
                .lines()
                .filter_map(|line| line.strip_prefix('\t'))
                .collect();
            let sheet: Vec<String> = sections
                .iter()
                .flat_map(|section| &section.rows)
                .map(|row| {
                    [row.does.clone()]
                        .into_iter()
                        .chain(row.keys.clone())
                        .collect::<Vec<_>>()
                        .join("\t")
                })
                .collect();
            assert_eq!(rows, sheet, "{style:?}");
            assert!(listing.starts_with(Group::AppsAndWindows.title()));
        }
    }

    #[test]
    fn every_binding_appears_once_but_the_laptops_own_keys() {
        for style in KeyStyle::ALL {
            let bindings = bindings_for(style);
            let sections = sections(&bindings, keys::taps_super(style));
            for binding in &bindings {
                let rows = sections
                    .iter()
                    .flat_map(|section| &section.rows)
                    .filter(|row| row.bindings.contains(&(binding.mods, binding.key)))
                    .count();
                // Play, volume, mute and brightness have pictures on them and are the same on
                // every machine; the sheet is for the keys that aren't written on the keyboard.
                let want = usize::from(!keys::is_hardware_key(binding.key));
                assert_eq!(rows, want, "{style:?}: {binding:?}");
            }
            let apps = sections
                .iter()
                .flat_map(|section| &section.rows)
                .filter(|row| row.does == "search apps and files")
                .count();
            assert_eq!(apps, 1, "{style:?}: the explorer's keys share one row");
        }
        let bindings = bindings_for(KeyStyle::Windows);
        let sections = sections(&bindings, true);
        // And at least one of each, so this is testing something.
        assert!(bindings.iter().any(|b| keys::is_hardware_key(b.key)));
        assert!(bindings.iter().any(|b| !keys::is_hardware_key(b.key)));
        // Print is not one of them: that it saves to Pictures and copies isn't on the key.
        assert!(
            sections
                .iter()
                .flat_map(|section| &section.rows)
                .any(|row| row.does == "screenshot"),
            "Print still belongs on the sheet"
        );
        let groups: Vec<Group> = sections.iter().map(|section| section.group).collect();
        assert_eq!(groups, Group::ALL);
        let row = |does: &str| {
            sections
                .iter()
                .flat_map(|section| &section.rows)
                .find(|row| row.does == does)
                .unwrap_or_else(|| panic!("no row for {does}"))
                .keys
                .clone()
        };
        assert_eq!(row("move focus"), ["Super+← → ↑ ↓"]);
        assert_eq!(row("go to a workspace"), ["Super+1–9"]);
        assert_eq!(row("narrower, wider"), ["Super+[ ]"]);
        assert_eq!(row("shorter, taller"), ["Super+Shift+[ ]"]);
        assert_eq!(row("switch window"), ["Alt+Tab", "Alt+Shift+Tab"]);
        assert_eq!(row("search apps and files"), ["Super", "Super+S"]);
        let turn = row("turn the layout a quarter, either way");
        assert_eq!(
            turn.first().map(String::as_str),
            Some("Super+R"),
            "{turn:?}"
        );
        assert!(turn.len() <= 2, "both ways on one row: {turn:?}");
        assert_eq!(row("fill the space, and back"), ["Super+F"]);
        assert_eq!(row("every key"), ["Super+/"]);
        assert_eq!(row("go to a window by its letter"), ["J K L…"]);
    }

    #[test]
    fn other_styles_list_their_own_keys() {
        let row = |style: KeyStyle, does: &str| {
            sections(&bindings_for(style), keys::taps_super(style))
                .iter()
                .flat_map(|section| &section.rows)
                .find(|row| row.does == does)
                .unwrap_or_else(|| panic!("{style:?}: no row for {does}"))
                .keys
                .clone()
        };
        assert_eq!(row(KeyStyle::Mac, "search apps and files"), ["Super+Space"]);
        assert_eq!(
            row(KeyStyle::Mac, "send window to a workspace"),
            ["Super+Alt+1–9"]
        );
        assert_eq!(
            row(KeyStyle::Omarchy, "search apps and files"),
            ["Super+Space"]
        );
        assert_eq!(
            row(KeyStyle::Omarchy, "move the window"),
            ["Super+Shift+← → ↑ ↓"]
        );
        assert_eq!(row(KeyStyle::Omarchy, "narrower, wider"), ["Super+- ="]);
        assert_eq!(row(KeyStyle::Omarchy, "every key"), ["Super+K"]);
    }

    #[test]
    fn esc_does_what_its_hints_say() {
        let mut sheet = Sheet::default();
        sheet.open(0.0);
        sheet.key(Keysym::w, Some('w'), 0.0);
        assert_eq!(escape_does(&sheet.query), "clear");
        assert!(matches!(
            sheet.key(Keysym::Escape, None, 0.0),
            Outcome::Nothing
        ));
        assert_eq!(escape_does(&sheet.query), "close");
        // On the tour, Esc goes back to every key.
        sheet.start_tour(0.0);
        sheet.key(Keysym::Escape, None, 0.0);
        assert!(sheet.tour.is_none());
        assert!(matches!(
            sheet.key(Keysym::Escape, None, 0.0),
            Outcome::Close
        ));
    }

    #[test]
    fn the_tour_starts_by_choosing_whose_keys_to_follow() {
        let mut sheet = Sheet::default();
        sheet.open(0.0);
        sheet.start_tour(0.0);
        assert!(matches!(
            sheet.key(Keysym::m, Some('m'), 0.0),
            Outcome::KeyStyle(KeyStyle::Mac)
        ));
        assert!(matches!(
            sheet.key(Keysym::o, Some('o'), 0.0),
            Outcome::KeyStyle(KeyStyle::Omarchy)
        ));
        // On any later lesson the same letters choose nothing.
        sheet.key(Keysym::Return, None, 0.0);
        assert!(matches!(
            sheet.key(Keysym::m, Some('m'), 0.0),
            Outcome::Nothing
        ));
    }

    #[test]
    fn the_keys_between_screens_show_once_there_is_a_second() {
        let bindings = bindings_for(KeyStyle::Windows);
        let listed = |screens: usize| {
            sections(&for_screens(&bindings, screens), true)
                .iter()
                .flat_map(|section| &section.rows)
                .any(|row| row.does == Action::NextScreen.describe())
        };
        assert!(!listed(1));
        assert!(listed(2));
    }

    #[test]
    fn typing_filters_the_rows() {
        let bindings = bindings_for(KeyStyle::Windows);
        let found = filtered(sections(&bindings, true), "minim");
        let rows: Vec<&str> = found
            .iter()
            .flat_map(|section| &section.rows)
            .map(|row| row.does.as_str())
            .collect();
        assert_eq!(
            rows,
            [
                "minimise to a stream",
                "bring back the last minimised",
                "minimise"
            ]
        );
        assert!(filtered(sections(&bindings, true), "nothing like this").is_empty());
        let mut sheet = Sheet::default();
        sheet.open(0.0);
        sheet.key(Keysym::k, Some('k'), 0.0);
        assert_eq!(sheet.query, "k");
    }
}

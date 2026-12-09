//! Slipstream's Settings app (Super+I), laid out as the desktop's own panels are: pages in a
//! sidebar, and groups of rows on each page. A change is saved to the settings file straight
//! away, and Slipstream applies it as soon as the file changes. Only settings Slipstream actually
//! follows are shown.
//!
//! `--screenshot PATH` draws the window into a PNG and quits (`--page ID` picks the page), to
//! check how it looks without opening it on screen; GTK's Broadway backend works for that.

mod fonts;
mod harmony;
mod pages;
mod picker;
mod picture_file;
mod power;
mod previews;

use std::{
    cell::RefCell,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gtk::{gdk, gio, glib, gsk, prelude::*};
use gtk4 as gtk;
use slipstream_config::Settings;

const APP_ID: &str = "io.github.peterwalker78.SlipstreamSettings";

/// Where the app's own icons are, as build.rs packs them.
const ICONS: &str = "/io/github/peterwalker78/SlipstreamSettings/icons";

fn main() -> glib::ExitCode {
    let mut screenshot = None;
    let mut page = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--screenshot", Some(path)) => screenshot = Some(PathBuf::from(path)),
            ("--page", Some(id)) => page = Some(id),
            _ => {
                eprintln!(
                    "usage: slipstream-settings [--screenshot PATH] [--page {}]",
                    pages::ids().join("|")
                );
                return glib::ExitCode::FAILURE;
            }
        }
    }

    let app = gtk::Application::builder().application_id(APP_ID).build();
    if screenshot.is_some() {
        // A screenshot never hands over to a Settings window that's already open.
        app.set_flags(gio::ApplicationFlags::NON_UNIQUE);
    }
    app.connect_startup(|app| {
        fonts::register();
        style();
        app.set_accels_for_action("window.close", &["<Control>w", "<Control>q"]);
        // Asked for by a later launch with `--page`, while this window is already open.
        let action = gio::SimpleAction::new("show-page", Some(glib::VariantTy::STRING));
        action.connect_activate(|_, id| {
            if let Some(id) = id.and_then(|id| id.str()) {
                show_page(id);
            }
        });
        app.add_action(&action);
    });
    // Settings is a single window: a launch while it's open hands its page to that window.
    if screenshot.is_none()
        && let Some(id) = &page
        && app.register(None::<&gio::Cancellable>).is_ok()
        && app.is_remote()
    {
        app.activate_action("show-page", Some(&id.to_variant()));
    }
    app.connect_activate(move |app| activate(app, page.as_deref(), screenshot.clone()));
    app.run_with_args::<&str>(&[])
}

/// The settings as shown, saved to the file after every change.
#[derive(Clone)]
pub struct Store {
    settings: Rc<RefCell<Settings>>,
    path: Rc<PathBuf>,
    /// Shown under the page when the file can't be read or saved.
    note: Note,
}

impl Store {
    pub fn get(&self) -> Settings {
        self.settings.borrow().clone()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Changes the settings and saves them. Slipstream picks the change up from the file.
    ///
    /// The file is read again first, under the settings file's lock until the write, so a change
    /// made elsewhere (in quick settings, say) isn't written back over. A file that can't be read
    /// isn't written at all, as quick settings refuses too: saving would replace everything in
    /// it with the defaults. The note says so, and goes as soon as a change finds the file
    /// readable again.
    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        self.apply(change, false);
    }

    /// As `change`, but the file is written even when nothing in it changed, so Slipstream looks
    /// again at what it points to: a picture of your own chosen afresh after it was edited.
    pub fn change_and_resave(&self, change: impl FnOnce(&mut Settings)) {
        self.apply(change, true);
    }

    fn apply(&self, change: impl FnOnce(&mut Settings), always: bool) {
        let _lock = slipstream_config::lock(&self.path);
        let on_disk = match slipstream_config::read(&self.path) {
            Ok(on_disk) => on_disk,
            Err(err) => {
                self.note.unreadable(&self.path, &err);
                return;
            }
        };
        let mut settings = self.settings.borrow_mut();
        *settings = on_disk;
        let before = settings.clone();
        change(&mut settings);
        if *settings == before && !always {
            self.note.hide();
            return;
        }
        match slipstream_config::write(&self.path, &settings) {
            Ok(()) => self.note.hide(),
            Err(err) => self.note.say(
                &format!("Couldn't save {}: {err}", self.path.display()),
                "error",
            ),
        }
    }
}

/// The note under the page: what's wrong with the settings file, and for a file that can't be
/// read, the way to start again without losing it.
#[derive(Clone)]
struct Note {
    bar: gtk::Box,
    text: gtk::Label,
    move_aside: gtk::Button,
}

impl Note {
    fn new() -> Self {
        let text = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .hexpand(true)
            .build();
        let move_aside = gtk::Button::builder()
            .label("Move it aside")
            .valign(gtk::Align::Center)
            .tooltip_text("Keeps the file beside the new one, and starts again from the defaults")
            .visible(false)
            .build();
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(16)
            .css_classes(["note"])
            .visible(false)
            .build();
        bar.append(&text);
        bar.append(&move_aside);
        Self {
            bar,
            text,
            move_aside,
        }
    }

    /// `message`, in the style `class` names (`error`, or `told` for news that isn't a problem).
    fn say(&self, message: &str, class: &str) {
        self.text.set_label(message);
        self.text.set_css_classes(&[class]);
        self.move_aside.set_visible(false);
        self.bar.set_visible(true);
    }

    fn unreadable(&self, path: &Path, err: &io::Error) {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        self.say(
            &format!(
                "{name} can't be read ({}). Slipstream is still using the settings it last \
                 read. Fix the file, or move it aside to start again.",
                brief(err)
            ),
            "error",
        );
        self.move_aside.set_visible(true);
    }

    fn hide(&self) {
        self.bar.set_visible(false);
    }
}

/// An error in a line: TOML's parse errors quote the offending line with markers under it, which
/// a note has no room for, so only the lines that say something are kept.
fn brief(err: &io::Error) -> String {
    err.to_string()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains('|'))
        .collect::<Vec<_>>()
        .join(": ")
}

thread_local! {
    /// The stylesheet holding Slipstream's three colours, reloaded when they change.
    static COLOURS: gtk::CssProvider = gtk::CssProvider::new();
}

/// The Settings window's own controls in Slipstream's three colours, each channel 0–1: the
/// primary for the keyboard's outline and what's selected, the secondary for what needs reading,
/// and the tertiary for what's on, as on the desktop.
fn colours_css([primary, secondary, tertiary]: [[f32; 3]; 3]) -> String {
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    let hex = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(byte);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let faint = |rgb: [f32; 3], alpha: f32| {
        let [r, g, b] = rgb.map(byte);
        format!("rgba({r}, {g}, {b}, {alpha})")
    };
    let lighter = |rgb: [f32; 3], share: f32| hex(rgb.map(|c| c + (1.0 - c) * share));
    // Dark ink on a light colour, light ink on a dark one.
    let ink_on = |[r, g, b]: [f32; 3]| {
        if 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.45 {
            "#10141c"
        } else {
            "#f2f4f8"
        }
    };
    let (p, s, t) = (hex(primary), hex(secondary), hex(tertiary));
    let charge = format!("{p}, {}", lighter(primary, 0.45));
    let shine = lighter(primary, 0.85);
    format!(
        ".side > row:focus-visible, .row switch:focus-visible, .row checkbutton:focus-visible, \
         window.slipstream-settings button:focus-visible, \
         .variations > row:focus-visible {{ outline-color: {p}; }}
         .variations > row:selected {{ background: {}; }}
         .row entry:focus-within {{ border-color: {p}; }}
         .batt progressbar progress {{ background-image: linear-gradient(90deg, {charge}); }}
         .batt progressbar.charging progress {{ background-image: linear-gradient(90deg, \
         {p} 0%, {p} 35%, {shine} 50%, {p} 65%, {} 100%); }}
         .row-sub.needed, .abilities image.needed, .notice image.needed, .verdict.needed {{ color: {s}; }}
         .side > row:selected {{ background: {}; color: {}; }}
         .row switch:checked, .row checkbutton check:checked, .variation checkbutton check:checked, \
         .row checkbutton radio:checked {{ border-color: {t}; background: {t}; color: {}; }}
         .row switch:checked slider {{ background: {}; }}
         .row checkbutton check:indeterminate {{ border-color: {t}; color: {t}; }}
         .row scale highlight {{ background: {t}; }}
         window.slipstream-settings button.text-button.suggested-action {{ background: {t}; \
         color: {}; }}
         window.slipstream-settings button.text-button.suggested-action:hover {{ background: {}; }}
         {}",
        faint(primary, 0.10),
        lighter(primary, 0.45),
        faint(tertiary, 0.12),
        lighter(tertiary, 0.36),
        ink_on(tertiary),
        ink_on(tertiary),
        ink_on(tertiary),
        lighter(tertiary, 0.15),
        keys_css(primary, secondary, tertiary),
    )
}

/// The Shortcuts page's keys in the three colours: the tertiary for a key in use, the primary
/// for a free key while you change one and for what's picked, the secondary for a key in the way.
fn keys_css(primary: [f32; 3], secondary: [f32; 3], tertiary: [f32; 3]) -> String {
    let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    let hex = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(byte);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let faint = |rgb: [f32; 3], alpha: f32| {
        let [r, g, b] = rgb.map(byte);
        format!("rgba({r}, {g}, {b}, {alpha})")
    };
    let (p, s, t) = (hex(primary), hex(secondary), hex(tertiary));
    // Dark ink on a light tertiary, light ink on a dark one.
    let [r, g, b] = tertiary;
    let ink = if 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.45 {
        "#10141c"
    } else {
        "#f2f4f8"
    };
    let (glow, edge) = (faint(primary, 0.22), faint(primary, 0.65));
    let (lit, clash, hit) = (
        faint(primary, 0.10),
        faint(secondary, 0.08),
        faint(secondary, 0.2),
    );
    format!(
        "window.slipstream-settings .keymap button.key.on {{ background-color: {t}; \
         border-color: rgba(255, 255, 255, 0.12); color: {ink}; }}
         window.slipstream-settings .keymap button.key.glow {{ background-color: {}; \
         border-color: {edge}; color: {p}; box-shadow: 0 0 10px {glow}; }}
         window.slipstream-settings .keymap button.key.ring {{ border-color: {p}; \
         box-shadow: 0 0 0 1px {p}; }}
         window.slipstream-settings .keymap button.key.hit {{ background-color: {hit}; \
         border-color: {s}; color: {s}; box-shadow: 0 0 0 1px {s}; }}
         .swatch-key.on, .cap.on, .cap.tab.on {{ background-color: {t}; border-color: {t}; \
         color: {ink}; }}
         .cap.hit {{ background-color: {hit}; border-color: {s}; color: {s}; }}
         .style-pick:checked .dot {{ border-color: {t}; background: {t}; }}
         .style-pick:checked .dot-ink {{ background: {ink}; }}
         .findbox:focus-within {{ border-color: {p}; }}
         window.slipstream-settings button.find-toggle:checked {{ border-color: {p}; color: {p}; }}
         .krow.lit {{ background: {lit}; }}
         .krow.clash {{ background: {clash}; }}
         .alert, .alert .row-sub, .row-sub.partner, .readout-text.clash {{ color: {s}; }}
         .readout-text.lit {{ color: {p}; }}
         .toast {{ background: {t}; color: {ink}; }}",
        faint(primary, 0.07),
    )
}

/// Shows `three`, Slipstream's primary, secondary and tertiary colours, on the window's own
/// controls.
pub fn restyle(three: [[f32; 3]; 3]) {
    COLOURS.with(|provider| provider.load_from_string(&colours_css(three)));
}

/// The rainbow the focus ring is picked from: the colour wheel in steps of 30°.
fn hue_css() -> String {
    let stops: Vec<String> = (0..=12)
        .map(|step| harmony::hex(harmony::on_wheel(step as f64 * 30.0)))
        .collect();
    format!(
        ".row scale.hue trough {{ min-height: 10px; border-radius: 5px; \
         background-image: linear-gradient(to right, {}); }} \
         .row scale.hue highlight {{ background: none; }}",
        stops.join(", ")
    )
}

/// Slipstream's colours, spacing, fonts and icons, over GTK's dark theme.
fn style() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    // The app's own icons, carried inside it and named for it, so no icon theme lacks one or
    // swaps in its own.
    let icons = gio::Resource::from_data(&glib::Bytes::from_static(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/icons.gresource"
    ))))
    .expect("build.rs packs the icons");
    gio::resources_register(&icons);
    gtk::IconTheme::for_display(&display).add_resource_path(ICONS);
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    // The controls take Slipstream's three colours, as the desktop does.
    let borders = slipstream_config::read(&slipstream_config::path())
        .unwrap_or_default()
        .borders;
    restyle([
        borders.selected_tile_rgb(),
        borders.bullet_time_rgb(),
        borders.accent_rgb(),
    ]);
    let rainbow = gtk::CssProvider::new();
    rainbow.load_from_string(&hue_css());
    COLOURS.with(|colours| {
        for provider in [colours, &rainbow] {
            gtk::style_context_add_provider_for_display(
                &display,
                provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    });
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(true);
    }
}

fn activate(app: &gtk::Application, page: Option<&str>, screenshot: Option<PathBuf>) {
    // Super+I again brings back the window that's already open.
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }
    if screenshot.is_some() {
        previews::hold();
    }
    let window = open_window(app, page, None);
    if let Some(path) = screenshot {
        let app = app.clone();
        // Taken once the window has drawn, which on a slow start takes longer than the first
        // try: asked again every so often, for ten seconds at most.
        let mut tries = 0;
        glib::timeout_add_local(Duration::from_millis(800), move || {
            tries += 1;
            match save_png(&window, &path) {
                Ok(()) => println!("saved {}", path.display()),
                Err(_) if tries < 12 => return glib::ControlFlow::Continue,
                Err(err) => eprintln!("slipstream-settings: screenshot failed: {err}"),
            }
            app.quit();
            glib::ControlFlow::Break
        });
    }
}

thread_local! {
    /// The open window's sidebar, for turning to a page asked for later.
    static SIDEBAR: RefCell<glib::WeakRef<gtk::ListBox>> = RefCell::default();
}

/// Turns the open window to the page with the id `id`.
fn show_page(id: &str) {
    let Some(side) = SIDEBAR.with(|side| side.borrow().upgrade()) else {
        return;
    };
    if let Some(index) = pages::PAGES.iter().position(|page| page.id == id) {
        side.select_row(side.row_at_index(index as i32).as_ref());
    }
}

/// Builds and shows the window on `page`, with `told` in the note if there's news to give.
fn open_window(
    app: &gtk::Application,
    page: Option<&str>,
    told: Option<String>,
) -> gtk::ApplicationWindow {
    let path = slipstream_config::path();
    let note = Note::new();
    if let Some(told) = told {
        note.say(&told, "told");
    }
    let settings = slipstream_config::read(&path).unwrap_or_else(|err| {
        note.unreadable(&path, &err);
        Settings::default()
    });
    // The app keeps its own motion quiet too.
    if settings.motion.reduced
        && let Some(gtk_settings) = gtk::Settings::default()
    {
        gtk_settings.set_gtk_enable_animations(false);
    }
    let store = Store {
        settings: Rc::new(RefCell::new(settings)),
        path: Rc::new(path),
        note: note.clone(),
    };

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(120)
        .hexpand(true)
        .vexpand(true)
        .build();
    let side = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::Browse)
        .width_request(230)
        .css_classes(["side"])
        .build();
    // Each page scrolls on its own, so a long page left scrolled down doesn't carry its offset to a
    // short one and show it blank.
    for page in &pages::PAGES {
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&(page.build)(&store))
            .build();
        stack.add_named(&scroller, Some(page.id));
        side.append(&sidebar_item(page));
    }
    side.connect_row_selected({
        let stack = stack.clone();
        move |_, row| {
            if let Some(page) = row.and_then(|row| pages::PAGES.get(row.index() as usize)) {
                stack.set_visible_child_name(page.id);
            }
        }
    });
    let first = page
        .and_then(|id| pages::PAGES.iter().position(|page| page.id == id))
        .unwrap_or(0);
    side.select_row(side.row_at_index(first as i32).as_ref());
    SIDEBAR.with(|sidebar| sidebar.borrow().set(Some(&side)));

    let main = gtk::Box::new(gtk::Orientation::Vertical, 0);
    main.append(&stack);
    main.append(&note.bar);
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.append(&side);
    body.append(&main);

    // A tiling desktop has no use for minimise and maximise buttons; the window has only ✕.
    let header = gtk::HeaderBar::new();
    header.set_decoration_layout(Some(":close"));
    header.set_title_widget(Some(
        &gtk::Label::builder()
            .label("Settings")
            .css_classes(["title"])
            .build(),
    ));

    // The sidebar is one stop for Tab, as any list is: the arrow keys move through the pages, and
    // Tab and Shift+Tab leave it for the page and the title bar, in the window's own order.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed({
        let main = main.clone();
        let header = header.clone();
        move |_, key, _, state| {
            let held = gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            if state.intersects(held) {
                return glib::Propagation::Proceed;
            }
            let main = main.upcast_ref::<gtk::Widget>();
            let header = header.upcast_ref::<gtk::Widget>();
            let (direction, order) = match key {
                gdk::Key::Tab | gdk::Key::KP_Tab
                    if !state.contains(gdk::ModifierType::SHIFT_MASK) =>
                {
                    (gtk::DirectionType::TabForward, [main, header])
                }
                gdk::Key::Tab | gdk::Key::KP_Tab | gdk::Key::ISO_Left_Tab => {
                    (gtk::DirectionType::TabBackward, [header, main])
                }
                _ => return glib::Propagation::Proceed,
            };
            if order.iter().any(|widget| widget.child_focus(direction)) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        }
    });
    side.add_controller(keys);

    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Settings")
        .default_width(900)
        .default_height(620)
        .child(&body)
        .build();
    window.add_css_class("slipstream-settings");
    window.set_titlebar(Some(&header));
    window.present();

    // The unreadable file goes beside itself and the defaults take its place. The window is built
    // again from them, on the same page, so every row shows what the file now says.
    note.move_aside.connect_clicked({
        let app = app.clone();
        let window = window.downgrade();
        let store = store.clone();
        let stack = stack.clone();
        move |_| match slipstream_config::move_aside(store.path()) {
            Ok(aside) => {
                let told = format!(
                    "The file that couldn't be read is kept as {}. These are the defaults.",
                    aside.file_name().map_or_else(
                        || aside.display().to_string(),
                        |name| { name.to_string_lossy().into_owned() }
                    )
                );
                let page = stack.visible_child_name().map(|name| name.to_string());
                let app = app.clone();
                let window = window.clone();
                glib::idle_add_local_once(move || {
                    // Held, so the app doesn't quit in the moment between the two windows.
                    let _hold = app.hold();
                    if let Some(window) = window.upgrade() {
                        window.destroy();
                    }
                    open_window(&app, page.as_deref(), Some(told));
                });
            }
            Err(err) => store.note.say(
                &format!("Couldn't move {} aside: {err}", store.path().display()),
                "error",
            ),
        }
    });
    window
}

fn sidebar_item(page: &pages::Page) -> gtk::Box {
    let item = gtk::Box::new(gtk::Orientation::Horizontal, 11);
    item.append(&gtk::Image::from_icon_name(page.icon));
    item.append(&gtk::Label::new(Some(page.title)));
    item
}

/// Draws `window` with GTK's software renderer and saves it as a PNG.
fn save_png(window: &gtk::ApplicationWindow, path: &Path) -> Result<(), String> {
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, window.width() as f64, window.height() as f64);
    let node = snapshot.to_node().ok_or("the window drew nothing")?;
    let renderer = gsk::CairoRenderer::new();
    renderer
        .realize_for_display(&WidgetExt::display(window))
        .map_err(|err| err.to_string())?;
    let texture = renderer.render_texture(node, None);
    renderer.unrealize();
    texture.save_to_png(path).map_err(|err| err.to_string())
}

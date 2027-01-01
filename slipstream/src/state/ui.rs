//! The desktop's own surfaces: the fade to the wallpaper, toasts and the on-screen display, volume,
//! brightness and media keys, settings arriving, and the app explorer and what it starts.

use super::*;

impl Slipstream {
    /// Any input. Returns true if the UI was faded out, so the input only brings it back.
    pub fn wake_ui(&mut self) -> bool {
        // Other programs waiting on `ext-idle-notify` hear about the same input we do, from the
        // one place every input path already passes through, once the pass is done.
        self.input_since_notified = true;
        if self.screens_off {
            self.set_screens_off(false);
        }
        self.scope.touched();
        let now = self.clock.tick();
        self.idle.input(now)
    }

    /// Reads which agents say they are working, once a second.
    pub fn tick_agents(&mut self) {
        let now = std::time::Instant::now();
        if self
            .agents_read
            .is_some_and(|read| now.duration_since(read) < std::time::Duration::from_secs(1))
        {
            return;
        }
        self.agents_read = Some(now);
        self.scope.follow(&crate::working::at_work());
        crate::resume::sweep_notes();
    }

    /// Tells `ext-idle-notify` about the input this pass brought, if any.
    pub fn notify_idle_listeners(&mut self) {
        if std::mem::take(&mut self.input_since_notified) {
            let seat = self.seat.clone();
            self.protocols.idle_notifier_state.notify_activity(&seat);
        }
    }

    /// Keeps `ext-idle-notify` in step with the idle inhibitors an app holds: while one is held
    /// nothing may be told the seat has gone quiet, which is what the inhibitor is for. Only an
    /// inhibitor on a screen holds: a video paused in a minimised browser, or one on a workspace
    /// no screen is showing, doesn't keep the screens on. Inhibitors whose surfaces have gone are
    /// forgotten on the way. A hold through the inhibit portal goes by its app's windows in the
    /// same way.
    ///
    /// Called on whatever can change that: an inhibitor made or let go, a hold on the session
    /// bus or through the portal, a window mapped, unmapped or moved by the tiling (which covers
    /// a workspace switch, a minimise and a window filling the screen), and the installed apps
    /// read again (`follow_app_catalog`).
    pub fn follow_idle_inhibitors(&mut self) {
        self.idle.inhibitors.retain(|surface| surface.alive());
        let holds = self.holds();
        let explorer = &self.explorer;
        // Who is holding it, named again only when that changes, not each time it's drawn.
        self.idle.set_holds(holds, |id| {
            explorer.app_name(id).unwrap_or_else(|| pretty_name(id))
        });
        let inhibited = self.awake || self.idle.apps_hold();
        self.protocols
            .idle_notifier_state
            .set_is_inhibited(inhibited);
    }

    /// A pass of the event loop: once the installed apps have been read again, the apps keeping
    /// the screen awake are named afresh. Nothing else is looked at here.
    pub fn follow_app_catalog(&mut self) {
        if self.explorer.catalog_version() != self.idle.holds().catalog {
            self.follow_idle_inhibitors();
        }
    }

    /// Whether an idle hold through the portal counts: one of its app's windows is on a screen,
    /// or the app has none. A window is the app's when its app ID or X11 class is the app's, or
    /// leads to the same desktop entry: an X11 app's class is rarely its Flatpak ID.
    fn portal_hold_counts(&self, hold: &crate::portal_inhibit::Hold) -> bool {
        crate::portal_inhibit::counts(
            self.open_windows()
                .into_iter()
                .filter(|(window, _)| {
                    window_app_id(window).is_some_and(|id| {
                        id == hold.app
                            || self
                                .explorer
                                .app_for(&id)
                                .is_some_and(|app| app.id == hold.app)
                    })
                })
                .map(|(window, _)| self.space.elements().any(|shown| *shown == window)),
        )
    }

    /// Everything holding the screen awake now, other than Awake: each inhibitor by its
    /// window's app ID or X11 class and whether that window is on a screen or fills it, the
    /// holds on the session bus, and the apps whose portal holds count.
    fn holds(&self) -> crate::idle::Holds {
        let inhibitors = self
            .idle
            .inhibitors
            .iter()
            .map(|surface| {
                let root = crate::takeback::root_of(surface);
                let window = self
                    .space
                    .elements()
                    .find(|window| window.wl_surface().as_deref() == Some(&root));
                crate::idle::Inhibitor {
                    app: window.and_then(window_app_id),
                    on_screen: self.surface_on_screen(surface),
                    fullscreen: window.is_some_and(|window| self.is_fullscreen(window)),
                }
            })
            .collect();
        crate::idle::Holds {
            inhibitors,
            bus: self.idle.bus_holds.clone(),
            portal: self
                .idle
                .portal
                .iter()
                .filter(|hold| hold.idle && self.portal_hold_counts(hold))
                .map(|hold| hold.app.clone())
                .collect(),
            catalog: self.explorer.catalog_version(),
        }
    }

    /// Whether `surface` can be seen: a window's only while it is in the space, so not minimised
    /// to a stream or on a workspace no screen is showing; anything else, such as a layer
    /// surface, whenever it exists.
    fn surface_on_screen(&self, surface: &WlSurface) -> bool {
        use smithay::wayland::{
            compositor::get_role, shell::xdg::XDG_TOPLEVEL_ROLE,
            xwayland_shell::XWAYLAND_SHELL_ROLE,
        };
        let root = crate::takeback::root_of(surface);
        let window = matches!(
            get_role(&root),
            Some(XDG_TOPLEVEL_ROLE | XWAYLAND_SHELL_ROLE)
        );
        !window
            || self
                .space
                .elements()
                .any(|window| window.wl_surface().as_deref() == Some(&root))
    }

    /// Faces for characters the embedded fonts lack have landed: everything painted with text
    /// is painted again, now that those characters can be drawn.
    pub fn fallback_fonts_landed(&mut self) {
        if !crate::fallback::take_landed() {
            return;
        }
        for chrome in self.drawn.chromes.values_mut() {
            chrome.forget_painted_text();
        }
        for panel in self.panels_mut() {
            panel.forget_painted_text();
        }
        self.notices.forget_painted_text();
        self.toast.forget_painted_text();
        self.rain.forget_painted_text();
        if let Some(exit) = self.exit.as_mut() {
            exit.forget_painted_text();
        }
        if let Some(offer) = self.offer.as_mut() {
            offer.forget_painted_text();
        }
        if let Some(share) = self.share.as_mut() {
            share.forget_painted_text();
        }
        if let Some(prompt) = self.polkit.prompt.as_mut() {
            prompt.forget_painted_text();
        }
        if let Some(ask) = self.shortcuts.ask_mut() {
            ask.forget_painted_text();
        }
    }

    /// How visible the UI is now. It fades after a while with no input, unless Awake is on,
    /// a window fills the screen, or a panel is open.
    pub fn ui_opacity(&mut self, now: f64) -> f32 {
        let keep_up = self.awake
            || self.fullscreen_on_screen()
            // A launcher or picker drawn by another program, while it has the keyboard.
            || self.keyboard_layer().is_some()
            || self.panel_open()
            || self.bullet.is_some()
            // The ask card waits as long as it takes; the wallpaper mustn't swallow it. The
            // offer at login is the same, and so is a layout still coming back.
            || self.exit.is_some()
            || self.offer.is_some()
            || self.share.is_some()
            || self.polkit.is_up()
            || self.shots.snip.is_some()
            || self.battery.card.is_some()
            || self.restoring.is_some()
            || self.lock.is_some()
            || self.unlocking.is_some()
            // Nobody touches anything while dancing.
            || self.rave.is_some();
        let opacity = self.idle.update(now, keep_up) as f32;
        crate::screensaver::set_active(self.idle.is_faded() || self.lock.is_some());
        // Pop-ups that arrived while it was faded show now it's coming back, and ones that
        // arrived while you typed show at the pause.
        self.show_waiting_popups(now);
        opacity
    }

    pub fn show_toast(&mut self, title: &str, body: &str) {
        let now = self.clock.tick();
        // The toast and the volume and brightness display share a place: the newer one shows.
        self.osd.hide();
        self.toast.show(title, body, now);
    }

    /// The volume keys. The level is set outright rather than stepped, so what the display says
    /// and what the machine does can't drift apart, and the new level is shown at once — the
    /// reading catches up when the change has been made. `step` gives the direction; how far it
    /// goes is the sound settings' step.
    pub fn change_volume(&mut self, step: i8) {
        let step = step.signum() as i16 * self.settings.sound.volume_step() as i16;
        let (level, muted) = {
            let mut reading = self.status.lock().unwrap();
            let level = (reading.volume as i16 + step).clamp(0, 100) as u8;
            reading.volume = level;
            (level, reading.muted)
        };
        status::change(status::set_volume(level));
        self.show_osd(osd::Kind::Volume { muted }, level);
        // The click is played through the speakers after the change, so it sounds at the level
        // that was just set. Muted, there would be nothing to hear.
        if self.settings.sound.volume_blip && !muted {
            crate::sound::blip(&self.settings.sound.click);
        }
    }

    /// The mute keys, for the speakers or the microphone.
    pub fn toggle_mute(&mut self, microphone: bool) {
        let (muted, level) = {
            let mut reading = self.status.lock().unwrap();
            let muted = if microphone {
                reading.mic_muted = !reading.mic_muted;
                reading.mic_muted
            } else {
                reading.muted = !reading.muted;
                reading.muted
            };
            (muted, reading.volume)
        };
        status::change(status::set_mute_on(microphone, muted));
        let kind = if microphone {
            osd::Kind::Microphone { muted }
        } else {
            osd::Kind::Volume { muted }
        };
        self.show_osd(kind, level);
    }

    /// The brightness keys. Without a backlight there is nothing to show, so a toast says so.
    pub fn change_brightness(&mut self, step: i8) {
        let Some((command, level)) = crate::launch::brightness(step) else {
            self.show_toast(
                "No brightness control",
                "This screen’s brightness can’t be set from here.",
            );
            return;
        };
        self.status.lock().unwrap().brightness = Some(level);
        status::change(command);
        self.show_osd(osd::Kind::Brightness, level);
    }

    /// A media key: to whichever player is playing, and what it's doing afterwards on the display.
    /// Nested, the players belong to the desktop around this window, so the key is only logged.
    pub fn media_key(&mut self, transport: crate::media::Transport) {
        if launch::machine_commands_held() {
            tracing::info!(?transport, "nested: media key logged, not sent");
            return;
        }
        if let Some(reply) = self.media_replies.clone() {
            crate::media::send(transport, reply);
        }
    }

    /// What a player is doing after a media key.
    pub fn media_played(&mut self, playing: crate::media::Playing) {
        match playing {
            crate::media::Playing::Nobody => self.show_toast(
                "Nothing to play",
                "No music or video app is open to take the media keys.",
            ),
            crate::media::Playing::Track { playing, title } => {
                if self.quick.is_open() {
                    return;
                }
                let now = self.clock.tick();
                self.toast.clear();
                self.osd.show_with(osd::Kind::Media { playing }, title, now);
            }
        }
    }

    /// The display for a key that changed the volume or the brightness, unless quick settings is
    /// open: it shows the same levels on its own sliders, and two displays of one thing is one
    /// too many.
    pub fn show_osd(&mut self, kind: osd::Kind, level: u8) {
        if self.quick.is_open() {
            self.osd.hide();
            return;
        }
        let now = self.clock.tick();
        self.toast.clear();
        self.osd.show(kind, level, now);
    }

    /// Turns Awake on or off, and says so on a card.
    pub fn set_awake(&mut self, on: bool) {
        tracing::info!("Awake {}", if on { "on" } else { "off" });
        self.awake = on;
        self.follow_idle_inhibitors();
        self.show_osd_with(osd::Kind::Awake { on }, osd::awake_note(on));
    }

    /// Awake ends with the sitting: locking on purpose, suspending, or shutting the lid. No
    /// card; the pill going is enough, and there may be no screen to show one on.
    pub fn end_awake(&mut self) {
        if self.awake {
            tracing::info!("Awake off");
            self.awake = false;
            self.follow_idle_inhibitors();
        }
    }

    /// As `show_osd`, with a line under the label.
    pub fn show_osd_with(&mut self, kind: osd::Kind, detail: &str) {
        if self.quick.is_open() {
            self.osd.hide();
            return;
        }
        let now = self.clock.tick();
        self.toast.clear();
        self.osd.show_with(kind, detail.to_string(), now);
    }

    /// The keyboard's ring inside a panel: the window ring's colour at the same four fifths'
    /// opacity it is drawn with, packed as `0xrrggbbaa` for the painter.
    pub fn panel_ring(&self) -> u32 {
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
        let [r, g, b] = self.ring_rgb;
        (channel(r) << 24) | (channel(g) << 16) | (channel(b) << 8) | 0xcc
    }

    /// What's on or chosen inside a panel, as the settings have it: the tertiary colour.
    pub fn panel_accent(&self) -> u32 {
        crate::panel::opaque(self.accent_rgb)
    }

    /// What wants attention, from a notification count to Caps Lock: the secondary colour, which
    /// is bullet time's too.
    pub fn panel_attention(&self) -> u32 {
        crate::panel::opaque(self.bullet_rgb)
    }

    /// How `action` is pressed, for hints and toasts: `Super+Shift+M`, or `Super` for the
    /// explorer where a tapped Super opens it.
    pub fn key_label(&self, action: crate::keys::Action) -> String {
        use crate::keys;
        if action == keys::Action::Explorer
            && keys::taps_super_in(&self.settings.keys, self.settings.keys.style)
        {
            return "Super".to_string();
        }
        keys::binding_for(&self.bindings, action)
            .map(|binding| keys::label(binding.mods, binding.key))
            .unwrap_or_default()
    }

    /// The key `action` is pressed with, without its modifiers: `T` for `Super+T`.
    pub fn key_name(&self, action: crate::keys::Action) -> String {
        crate::keys::binding_for(&self.bindings, action)
            .map(|binding| crate::keys::key_name(binding.key))
            .unwrap_or_default()
    }

    /// Applies the settings file's new contents straight away (`watch.rs` follows it).
    pub fn apply_settings(&mut self, settings: slipstream_config::Settings) {
        if settings == self.settings {
            return;
        }
        tracing::info!(?settings, "settings changed");
        self.idle.set_fade_after(settings.wallpaper.fade_after_secs);
        self.idle.set_lock_after(settings.lock.after_idle_mins);
        self.idle
            .set_screen_off_after(settings.display.screen_off_mins);
        // Night light follows on the next pass; a new schedule is looked at afresh.
        let (new, old) = (&settings.display, &self.settings.display);
        if (
            new.night_light_schedule,
            &new.night_light_from,
            &new.night_light_to,
        ) != (
            old.night_light_schedule,
            &old.night_light_from,
            &old.night_light_to,
        ) {
            self.night.schedule_changed();
        }
        self.set_reduced_motion(settings.motion.reduced);
        if settings.keys != self.settings.keys {
            let in_force = crate::changed_keys::in_force(&settings.keys);
            self.bindings = in_force.bindings;
            self.moved_keys = in_force.moved;
            self.set_own_keys(&settings.keys);
        }
        self.plugins.configure(&settings);
        let now = self.clock.tick();
        self.wallpaper = settings.wallpaper.clone();
        for saver in self.savers.values_mut() {
            saver.set_wallpaper(&settings.wallpaper, now);
        }
        self.picture.set(&settings.wallpaper);
        self.ring_rgb = settings.borders.selected_tile_rgb();
        crate::appearance::set_primary(self.ring_rgb);
        self.rain.set_ring_colour(self.ring_rgb);
        self.rain.set_effects(settings.motion.effects);
        self.explorer.effects = settings.motion.effects;
        self.bullet_rgb = settings.borders.bullet_time_rgb();
        self.accent_rgb = settings.borders.accent_rgb();
        self.scope
            .set_colours(self.ring_rgb, self.bullet_rgb, self.accent_rgb);
        if settings.workspaces != self.settings.workspaces {
            let entries = workspace_entries(&settings);
            self.set_workspaces(&entries, self.screens.len());
        }
        let rearrange = settings.display.screens != self.settings.display.screens;
        // A new bar style can move the bar's foot, and every tiling area with it.
        let bar_moved = bar::Place::of(settings.appearance.bar_style) != self.bar_place();
        if !settings.clipboard.history && self.settings.clipboard.history {
            self.history.close();
            self.history.clear();
        }
        if settings.session.remember != self.settings.session.remember {
            if settings.session.remember {
                // Write what's open now rather than waiting for the next thing to move: the
                // switch was just turned on, and a layout is what it promises.
                self.record.record_due = Some(self.wall());
            } else {
                // Off means no record sitting in the state directory at all, not a stale one.
                self.record.record_due = None;
                self.record.saved_record = None;
                // A record in a folder another Slipstream owns isn't this one's to delete. Through
                // the writer, so a record still being written can't land after it.
                if self.owns_state {
                    self.record.writer.forget(session::path());
                }
            }
        }
        let (old_keyboard, pointers_changed) = (
            self.settings.keyboard.clone(),
            (&settings.mouse, &settings.touchpad)
                != (&self.settings.mouse, &self.settings.touchpad),
        );
        self.settings = settings;
        if self.settings.keyboard != old_keyboard {
            self.apply_keyboard(&old_keyboard);
        }
        if pointers_changed {
            self.configure_input_devices();
        }
        // The screens were moved about in Settings: put them where they are now said to be, and
        // re-tile, since every workspace's area has changed with them.
        if rearrange {
            self.arrange_screens();
            for screen in self.screens.iter() {
                self.motion
                    .jump_camera(&screen.output.name(), screen.workspace);
            }
            self.retile();
            tracing::info!("the screens were rearranged in Settings");
        } else if bar_moved {
            self.retile();
        }
    }

    pub fn toggle_explorer(&mut self) {
        if self.explorer.is_open() {
            self.explorer.close();
        } else {
            self.close_panels();
            let now = self.clock.tick();
            self.explorer.open(now);
        }
    }

    pub fn explorer_key(&mut self, sym: Keysym, ch: Option<char>, mods: Mods) {
        match self.explorer.key(sym, ch, mods) {
            Outcome::Nothing => self.ask_plugins(),
            Outcome::Close => self.explorer.close(),
            Outcome::Activate(item, fresh) => self.explorer_activate(item, fresh),
            Outcome::Paste => self.clipboard_text(|state, text| {
                if state.explorer.is_open() {
                    state.explorer.paste(text);
                    state.ask_plugins();
                }
            }),
        }
    }

    /// Asks the plugins whose keyword the explorer's query starts with, and hands the explorer
    /// what they have so far. Each frame does it too, so their answers show as they come.
    pub fn ask_plugins(&mut self) {
        let answers = self.plugins.search(self.explorer.query());
        self.explorer.set_answers(answers);
    }

    /// A click while the explorer is open, in logical pixels from the output's corner: on an item
    /// it opens it (a `middle` click starts another of an open app). Outside it closes, and on
    /// another of the bar's buttons that button then does its own thing, as quick settings and
    /// the centre hand them on.
    pub fn explorer_click(&mut self, x: f64, y: f64, middle: bool) {
        match self.explorer.click(x, y, middle) {
            Outcome::Activate(item, fresh) => self.explorer_activate(item, fresh),
            Outcome::Close => {
                self.explorer.close();
                let target = (!self.fullscreen_on_screen())
                    .then(|| self.focused_bar_target(x, y))
                    .flatten()
                    .filter(|target| *target != bar::Target::Apps);
                if let Some(target) = target {
                    self.bar_clicked(target);
                }
            }
            Outcome::Nothing | Outcome::Paste => {}
        }
    }

    /// Opens what was chosen in the explorer. An app that's already open is focused, on
    /// whichever workspace it's on, rather than started again, unless `fresh` asks for a new
    /// one (Shift+Enter or a middle click).
    pub fn explorer_activate(&mut self, item: Item, fresh: bool) {
        self.explorer.close();
        match item {
            Item::App(app) if fresh => {
                tracing::info!(app = app.id, command = ?app.exec, "starting another from the explorer");
                self.start_app(&app);
            }
            Item::App(app) => self.open_or_focus(&app, "the explorer"),
            Item::File(path) => self.open_path(&path),
            Item::Run(query) => self.run_query(&query),
            Item::Setting(page) => self.open_slipstream_settings(page),
            Item::Answer(answer) => {
                tracing::info!("copied an answer from the explorer");
                let clip = crate::history::Clip::Text(answer.value.clone().into());
                self.put_on_clipboard(clip, false);
                self.show_toast("Copied", &answer.shown);
            }
            Item::Emoji(emoji, name) => {
                tracing::info!(name, "typing an emoji from the explorer");
                self.put_on_clipboard(crate::history::Clip::Text(emoji.into()), true);
            }
            Item::Plugin { plugin, id } => self.plugin_press(&plugin, &id),
            Item::System(action) => {
                tracing::info!(?action, "chosen in the explorer");
                match action {
                    System::Lock => {
                        self.lock_now();
                    }
                    System::QuickSettings => self.toggle_quick_settings(),
                    System::LogOut => self.begin_exit(Intent::LogOut),
                    System::Restart => self.begin_exit(Intent::Restart),
                    System::ShutDown => self.begin_exit(Intent::ShutDown),
                    System::Shortcuts => self.toggle_sheet(),
                    System::About => self.open_slipstream_settings("about"),
                }
            }
        }
    }

    /// Focuses an app that's already open, on whichever workspace it's on or out of its stream,
    /// and starts it if it isn't. `from` says what asked, for the log.
    fn open_or_focus(&mut self, app: &crate::apps::App, from: &str) {
        let names = [
            Some(app.id.to_lowercase()),
            app.wm_class.as_ref().map(|class| class.to_lowercase()),
        ];
        let open = self.all_open_windows().into_iter().find(|window| {
            window.alive() && window_app_id(window).is_some_and(|id| names.contains(&Some(id)))
        });
        match open {
            Some(window) if self.rain.contains(&window) => self.restore(&window),
            Some(window) => {
                self.activate_window(&window);
                tracing::info!(app = app.id, from, "focused an open app");
            }
            None => {
                tracing::info!(app = app.id, command = ?app.exec, from, "launching");
                self.start_app(app);
            }
        }
    }

    /// Starts an app from its desktop entry, and says so if it can't be.
    pub(super) fn start_app(&mut self, app: &crate::apps::App) {
        self.concentration.asked(std::time::Instant::now());
        let name = app.name.clone();
        let done = on_failure("Couldn’t start it", move |err| format!("{name}: {err}"));
        if let Err(launch::Failure::NothingInstalled) =
            launch::app(&app.id, &app.exec, app.terminal, done)
        {
            self.no_terminal();
        }
    }

    /// One of the person's own shortcuts: focuses its app, as the explorer does, or starts it if
    /// it isn't open, and says so if it isn't there.
    pub fn open_own_key(&mut self, id: &str) {
        match crate::apps::find(id) {
            Some(app) => self.open_or_focus(&app, "a shortcut"),
            None => self.show_toast("Couldn’t start it", &format!("{id} isn’t installed")),
        }
    }

    /// One of the person's own shortcuts that runs a command: run by `sh`, as a terminal would, so
    /// that `$EDITOR`, `~` and quotes mean what they do there. It's the person's own setting, run as
    /// them; one that can't start says so.
    pub fn run_own_key(&mut self, command: &str) {
        self.concentration.asked(std::time::Instant::now());
        let line = ["sh".to_string(), "-c".to_string(), command.to_string()];
        launch::run(&line, on_failure("Couldn’t run it", |err| err.to_string()));
    }

    /// Opens a file or folder in its default app.
    pub(super) fn open_path(&mut self, path: &std::path::Path) {
        self.concentration.asked(std::time::Instant::now());
        let command = ["xdg-open".to_string(), path.to_string_lossy().into_owned()];
        launch::run(
            &command,
            on_failure("Couldn’t open it", |err| err.to_string()),
        );
    }

    /// The explorer's Run: a URL or a path is opened, anything else is run as a program with its
    /// arguments, split as a desktop entry's command line is and never through a shell.
    pub(super) fn run_query(&mut self, query: &str) {
        use crate::apps::{Run, run_query};
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let run = match run_query(query, &home, |_| false) {
            // A path is looked at on a thread, so a hung mount can hold the event loop up for a
            // moment at most. One that doesn't answer in time is handed on to be opened anyway.
            Run::Path(path) => {
                let (typed, folder) = (query.to_string(), home.clone());
                let looked = launch::within(std::time::Duration::from_millis(150), move || {
                    let run = run_query(&typed, &folder, launch::executable);
                    let missing = matches!(&run, Run::Path(path) if !path.exists());
                    (run, missing)
                });
                match looked {
                    Some((_, true)) => {
                        let (title, body) = launch::nothing_at(query);
                        self.show_toast(title, &body);
                        return;
                    }
                    Some((run, false)) => run,
                    None => Run::Path(path),
                }
            }
            run => run,
        };
        match run {
            Run::Url(url) => {
                tracing::info!("opening a URL from the explorer");
                launch::run(
                    &["xdg-open".to_string(), url],
                    on_failure("Couldn’t open it", |err| err.to_string()),
                );
            }
            Run::Path(path) => {
                tracing::info!("opening a path from the explorer");
                self.open_path(&path);
            }
            Run::Command(words) => {
                tracing::info!(command = ?words, "running a command from the explorer");
                let program = words.first().cloned().unwrap_or_default();
                let done: launch::Done = Box::new(move |state, result| {
                    if let Err(err) = result {
                        let (title, body) = launch::couldnt_run(&program, &err);
                        state.show_toast(title, &body);
                    }
                });
                launch::run(&words, done);
            }
        }
    }

    /// Super+Return, Super+E, Super+B and All settings: starts the app, or says what's missing.
    pub fn launch_app(&mut self, app: crate::keys::App) {
        use crate::keys::App;
        self.concentration.asked(std::time::Instant::now());
        let name = match app {
            App::Terminal => "the terminal",
            App::Files => "the file manager",
            App::Settings => "Settings",
            App::Browser => "the browser",
        };
        let done = on_failure("Couldn’t start it", move |err| format!("{name}: {err}"));
        match launch::launch(app, done) {
            Ok(()) => {}
            Err(launch::Failure::NothingInstalled) => match app {
                App::Terminal => self.no_terminal(),
                App::Files => self.show_toast(
                    "No file manager",
                    "Install a file manager, or set a default for folders.",
                ),
                App::Settings => self.show_toast(
                    "No Settings app",
                    "slipstream-settings isn’t installed beside Slipstream or on the PATH.",
                ),
                App::Browser => self.show_toast(
                    "No browser",
                    "Choose a default browser in your settings, or set $BROWSER.",
                ),
            },
        }
    }

    pub(super) fn no_terminal(&mut self) {
        self.show_toast("No terminal", "Install a terminal, or set $TERMINAL.");
    }

    /// Slipstream's own Settings app, on the page with the id `page`.
    pub fn open_slipstream_settings(&mut self, page: &str) {
        self.concentration.asked(std::time::Instant::now());
        let Some(command) = launch::settings_app_on(page) else {
            self.show_toast(
                "No Settings app",
                "slipstream-settings isn’t installed beside Slipstream or on the PATH.",
            );
            return;
        };
        tracing::info!(page, ?command, "opening a Settings page");
        launch::run(
            &command,
            on_failure("Couldn’t start Settings", |err| err.to_string()),
        );
    }

    /// Quick settings' chevrons: the system's own settings page for Wi-Fi or Bluetooth.
    pub fn open_settings_page(&mut self, page: launch::Page) {
        let Some(command) = launch::settings_page(page) else {
            match page {
                launch::Page::Network => self.show_toast(
                    "No network settings app",
                    "Install nm-connection-editor or plasma-nm.",
                ),
                launch::Page::Bluetooth => {
                    self.show_toast("No Bluetooth settings app", "Install bluedevil or blueman.")
                }
            }
            return;
        };
        tracing::info!(?page, ?command, "opening a system settings page");
        launch::run(
            &command,
            on_failure("Couldn’t open the settings page", |err| err.to_string()),
        );
    }
}

/// A toast titled `title` if an app doesn't start, saying `body` of why.
fn on_failure(
    title: &'static str,
    body: impl FnOnce(&std::io::Error) -> String + Send + 'static,
) -> launch::Done {
    Box::new(move |state, result| {
        if let Err(err) = result {
            state.show_toast(title, &body(&err));
        }
    })
}

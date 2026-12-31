//! The Slipstream Wayland compositor.
//!
//! Started from Smithay's `smallvil` example (MIT licence, see `LICENSE-smallvil-MIT.txt`).
//!
//! Inside another desktop it runs nested, as a window. From the login screen (`--session`) or a
//! text console (`--tty`) it drives the screens, keyboard and mouse itself.

#![allow(irrefutable_let_patterns)]

mod alert;
mod anim;
mod app_scope;
mod appearance;
mod apps;
mod auth;
mod autostart;
mod awake;
mod battery;
mod calc;
mod capture;
mod changed_keys;
mod clipboard;
mod concentration;
mod cursor;
mod debug;
mod devices;
mod display_info;
mod dock;
mod edit;
mod effects;
mod emoji;
mod fallback;
mod floating;
mod focus;
mod gamma;
mod grabs;
mod gravity;
mod handlers;
mod heap;
mod icons;
mod idle;
mod ime;
mod inhibit;
mod input;
mod key_rows;
mod keynames;
mod keys;
mod known;
mod launch;
mod layers;
mod layout;
mod layouts;
mod lift;
mod live;
mod lock;
mod logind;
mod look;
mod loose;
mod media;
mod motion;
mod nightlight;
mod notify;
mod paint;
mod plugins;
mod polkit;
mod portal;
mod portal_inhibit;
mod portal_units;
mod power;
mod record_writer;
mod render;
mod restore;
mod resume;
mod scanout;
mod screen;
mod screencopy;
mod screensaver;
mod screenshot;
mod session;
mod settings;
mod shell;
mod shortcuts;
mod snip;
mod sound;
mod state;
mod status;
mod takeback;
mod tcp;
mod text;
mod tray;
mod udev;
mod usage;
mod virtual_pointer;
mod vrr;
mod watch;
mod winit;
mod working;
mod workspace;
mod xwayland;
mod zoom;

// The shell's and the effects' modules keep their short paths (`crate::bar`, `crate::rain`).
use effects::{
    bullet, deck, fx, ghost, glass, glmatrix, overview, pane, picture, rain, saver, scope, spread,
    streaks, tilt,
};
use shell::{
    arrange, bar, bar_menu, calendar, card, centre, chips, connect, exit, explorer, flow, history,
    kept_awake, miniature, notices, offer, osd, panel, plugin_panel, quick, share, sheet, slot,
    stream_tip, switcher, tip, toast, tour, tray_menu,
};

use std::{
    io::IsTerminal,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use smithay::reexports::{
    calloop::{
        EventLoop,
        signals::{Signal, Signals},
        timer::{TimeoutAction, Timer},
    },
    wayland_server::Display,
};
pub use state::Slipstream;

/// Our own session target. `graphical-session.target` refuses a manual start, so it can only come
/// up as a dependency of this one (`session/slipstream-session.target`).
const SESSION_TARGET: &str = "slipstream-session.target";
/// Torn down with `--job-mode=replace-irreversibly` on the way out.
const SHUTDOWN_TARGET: &str = "slipstream-shutdown.target";
/// The apps that start with the session (`xdg-desktop-autostart.target`), held back until X11
/// apps can connect: a unit's environment is fixed when it starts, so an X11 app started before
/// XWayland imported `DISPLAY` never finds the display.
const AUTOSTART_TARGET: &str = "slipstream-autostart.target";
/// How long the autostart apps wait for XWayland before starting without it.
const AUTOSTART_WAIT: Duration = Duration::from_secs(10);

/// What the user manager and D-Bus need to know about the session. `DISPLAY` isn't here: XWayland
/// picks its number later and imports it itself.
///
/// How apps find their theme (`portal_units::THEME_VARS`) goes to the user manager alone, with
/// the portal backends' units told to drop it: D-Bus starts some backends itself, and those must
/// never be told to ask the portal for their own theme.
const SESSION_VARS: [&str; 9] = [
    "WAYLAND_DISPLAY",
    live::LIVE_SOCKET,
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_TYPE",
    "XDG_SESSION_DESKTOP",
    "DESKTOP_SESSION",
    "XCURSOR_THEME",
    "XCURSOR_SIZE",
    "QT_QPA_PLATFORM",
];

/// Whether this is the login session, for the teardown, which the watchdog reaches from another
/// thread with no `Slipstream` to hand.
static SESSION: AtomicBool = AtomicBool::new(false);
static SESSION_ENDED: AtomicBool = AtomicBool::new(false);
static AUTOSTARTED: AtomicBool = AtomicBool::new(false);

/// The keyboard shortcuts in the settings file, for the Settings app's questions about keys.
fn settings_keys() -> slipstream_config::Keys {
    slipstream_config::read(&slipstream_config::path())
        .map(|settings| settings.keys)
        .unwrap_or_default()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    heap::limit_arenas();
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_one_off(&args);
    let session = args.iter().any(|arg| arg == "--session");
    let hardware = session
        || args.iter().any(|arg| arg == "--tty")
        || (std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none());

    init_logging();
    install_panic_hook();

    // Started from a terminal in a Slipstream session, a nested window would open on that session
    // itself. Before the socket or the window exists, so nothing reaches it.
    if !hardware
        && live::nests_on_live(
            std::env::var_os("WAYLAND_DISPLAY").as_deref(),
            std::env::var_os(live::LIVE_SOCKET).as_deref(),
            std::env::var_os("SLIPSTREAM_NEST_ON_LIVE").as_deref(),
        )
    {
        tracing::error!(
            "refusing to open a nested window on the Slipstream session it is running in; use a \
             headless Weston"
        );
        std::process::exit(2);
    }

    // Held until the process ends.
    let owner = take_state_folder();
    let mut event_loop: EventLoop<'static, Slipstream> = EventLoop::try_new()?;
    heap::set_loop(event_loop.handle());

    // Before any thread is spawned: `Signals` blocks the signal for the calling thread, and
    // threads inherit that mask, so doing it here is what stops SIGTERM being delivered to (and
    // killing us through) some other thread instead.
    if session {
        watch_for_sigterm(&event_loop);
    }

    launch::raise_file_limit();
    let display: Display<Slipstream> = Display::new()?;

    let mut state = Slipstream::new(&mut event_loop, display);
    state.owns_state = owner.is_some();
    resume::make_notes_dir();
    start_services(&event_loop, &mut state, session)?;
    if hardware {
        start_on_hardware(&mut event_loop, &mut state)?;
    } else {
        start_nested(&mut event_loop, &mut state)?;
    }

    state.session = session;
    SESSION.store(session, Ordering::Relaxed);
    if session {
        // In this order, and on this thread: the target starts units that need to know where the
        // display is, and starting it before the import finishes would bring the portal up with
        // no WAYLAND_DISPLAY — connected to nothing, failing every request, and looking like it
        // works. Unlocking the wallet is the one part that can go on its own thread.
        import_environment();
        start_session_target();
        std::thread::spawn(unlock_kwallet);
        // logind's lock, unlock and sleep, for this session.
        let events = channel_into(&event_loop, Slipstream::logind_event)?;
        state.logind = logind::Logind::start(events);
    }
    // X11 apps: Steam, and Flatpaks without Wayland access. SLIPSTREAM_XWAYLAND=0 turns it off.
    if std::env::var("SLIPSTREAM_XWAYLAND").as_deref() != Ok("0") {
        state.start_xwayland();
        if session {
            event_loop
                .handle()
                .insert_source(Timer::from_duration(AUTOSTART_WAIT), |_, _, _| {
                    start_autostart(None);
                    TimeoutAction::Drop
                })
                .map_err(|err| err.error)?;
        }
    } else if session {
        start_autostart(None);
    }

    state.concentration.asked(std::time::Instant::now());
    spawn_client(&args);

    // Debug steps also run between frames: a locked host session stops nested redraws.
    if !state.debug.is_empty() {
        let tick = Duration::from_millis(50);
        event_loop
            .handle()
            .insert_source(Timer::from_duration(tick), move |_, _, state| {
                state.run_due_debug_steps();
                TimeoutAction::ToDuration(tick)
            })
            .map_err(|err| err.error)?;
    }

    let heartbeat = Arc::new(AtomicU64::new(0));
    if hardware {
        start_watchdog(heartbeat.clone());
    }

    // Wakes at least once a second, so the watchdog can tell idle from stuck.
    event_loop.run(Some(Duration::from_secs(1)), &mut state, move |state| {
        heartbeat.fetch_add(1, Ordering::Relaxed);
        pass(state);
    })?;

    // So the login screen, or the next session, doesn't inherit warmed colours.
    if hardware && state.night.current > 0.0 {
        state.set_night_light(0.0);
    }
    // Quitting from inside bullet time would otherwise leave the desktop's sound muffled.
    sound::restore();
    // Nothing a plugin's program started outlives the compositor.
    state.plugins.stop_all();
    state.leave_screens_lit();
    // A layout record still being written gets to disk before the process goes.
    state.record.writer.flush();
    end_session();
    tracing::info!("stopped cleanly");
    drop(owner);
    heap::forget_loop();
    Ok(())
}

/// The modes that do one job and exit without starting a compositor: the version, the lock
/// screen's password check, the share portal's chooser, the list of keys and a wallpaper preview.
fn run_one_off(args: &[String]) {
    // For bug reports, and for the install scripts to check a binary runs on this system at all.
    if args.first().map(String::as_str) == Some("--version") {
        println!("slipstream {}", env!("CARGO_PKG_VERSION"));
        std::process::exit(0);
    }
    // The lock screen's password check (`auth.rs`): nothing else runs, and nothing is logged.
    if args.first().map(String::as_str) == Some(auth::FLAG) {
        std::process::exit(auth::authenticate());
    }
    // The screen-sharing portal's chooser: no compositor, just a question passed to the running
    // one and its answer printed.
    if args.iter().any(|arg| arg == "--choose-share") {
        std::process::exit(share::choose());
    }
    // Slipstream's own keys in a style, changed ones included, for the Settings app to show and
    // change.
    if args.first().map(String::as_str) == Some("--key-rows") {
        let Some(style) = args
            .get(1)
            .and_then(|id| slipstream_config::KeyStyle::from_id(id))
        else {
            eprintln!("usage: slipstream --key-rows windows|mac|omarchy");
            std::process::exit(2);
        };
        print!("{}", key_rows::rows(&settings_keys(), style));
        std::process::exit(0);
    }
    // Whether one of Slipstream's own keys can move to other keys, for the Settings app.
    if args.first().map(String::as_str) == Some("--check-change") {
        let style = args
            .get(1)
            .and_then(|id| slipstream_config::KeyStyle::from_id(id));
        let (Some(style), [id, was, now]) = (style, args.get(2..).unwrap_or_default()) else {
            eprintln!("usage: slipstream --check-change windows|mac|omarchy ACTION WAS NOW");
            std::process::exit(2);
        };
        let granted = slipstream_config::shortcuts::read(&slipstream_config::shortcuts::path());
        let name = |id: &str| apps::find(id).map_or_else(|| id.to_string(), |app| app.name);
        let change = (id.as_str(), was.as_str(), now.as_str());
        print!(
            "{}",
            key_rows::check(&settings_keys(), style, change, &granted, &name)
        );
        std::process::exit(0);
    }
    // The other changes that go back with one, for the Settings app.
    if args.first().map(String::as_str) == Some("--put-back") {
        let style = args
            .get(1)
            .and_then(|id| slipstream_config::KeyStyle::from_id(id));
        let (Some(style), [id, was]) = (style, args.get(2..).unwrap_or_default()) else {
            eprintln!("usage: slipstream --put-back windows|mac|omarchy ACTION WAS");
            std::process::exit(2);
        };
        for (action, was) in key_rows::put_back_together(&settings_keys(), style, id, was) {
            println!("also\t{action}\t{was}");
        }
        std::process::exit(0);
    }
    // Whether keys can open an app in a style, and if not why, for the Settings app.
    if args.first().map(String::as_str) == Some("--check-keys") {
        let Some(style) = args
            .get(1)
            .and_then(|id| slipstream_config::KeyStyle::from_id(id))
        else {
            eprintln!("usage: slipstream --check-keys windows|mac|omarchy KEYS…");
            std::process::exit(2);
        };
        let granted = slipstream_config::shortcuts::read(&slipstream_config::shortcuts::path());
        let keys = settings_keys();
        let bindings = changed_keys::in_style(&keys, style).bindings;
        print!(
            "{}",
            shortcuts::own::check_listing(style, &bindings, &args[2..], &granted)
        );
        std::process::exit(0);
    }
    // A living-wallpaper variation drawn off screen for the Settings app's preview: no display,
    // no GPU, and nothing else started.
    if args.first().map(String::as_str) == Some("--wallpaper-preview") {
        let done = saver::preview::Request::parse(&args[1..])
            .and_then(|request| saver::preview::run(&request, &mut std::io::stdout().lock()));
        if let Err(err) = done {
            eprintln!(
                "slipstream --wallpaper-preview: {err}\nusage: slipstream --wallpaper-preview ID \
                 [--size WxH] [--still]"
            );
            std::process::exit(2);
        }
        std::process::exit(0);
    }
}

/// The lock on the state folder, held until the process ends. Only the compositor holding it
/// offers, reopens or writes the recorded layout, or writes the settings file. `None` when
/// another Slipstream holds it.
fn take_state_folder() -> Option<std::io::Result<live::OwnerLock>> {
    let state_dir = session::state_dir();
    match live::OwnerLock::take(&state_dir) {
        Ok(Some(lock)) => {
            tracing::info!(folder = %state_dir.display(), "this Slipstream owns the state folder");
            Some(Ok(lock))
        }
        Ok(None) => {
            tracing::warn!(
                "another Slipstream owns {}: not recording or reopening the layout, and not \
                 writing settings",
                state_dir.display()
            );
            None
        }
        // A folder that can't be locked (or made) isn't another compositor's: carry on as the
        // owner rather than lose the session's own settings and record.
        Err(err) => {
            tracing::warn!(folder = %state_dir.display(), "couldn't lock the state folder: {err}");
            Some(Err(err))
        }
    }
}

/// A channel whose messages the event loop hands to `deliver`, and the sender for whichever
/// thread produces them.
fn channel_into<T: 'static>(
    event_loop: &EventLoop<'static, Slipstream>,
    deliver: fn(&mut Slipstream, T),
) -> Result<smithay::reexports::calloop::channel::Sender<T>, Box<dyn std::error::Error>> {
    use smithay::reexports::calloop::channel;
    let (sender, messages) = channel::channel();
    event_loop
        .handle()
        .insert_source(messages, move |event, _, state| {
            if let channel::Event::Msg(message) = event {
                deliver(state, message);
            }
        })
        .map_err(|err| err.error)?;
    Ok(sender)
}

/// What runs beside the compositor: the watches on apps, files and settings, the fallback fonts,
/// the media keys' replies, the share chooser, and the session's D-Bus services. Nested, the
/// desktop Slipstream runs inside keeps the services' names, unless its variable asks for one.
fn start_services(
    event_loop: &EventLoop<'static, Slipstream>,
    state: &mut Slipstream,
    session: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let wanted = |name: &str| session || std::env::var(name).as_deref() == Ok("1");
    // The explorer follows apps being installed and removed.
    watch::watch_apps(&event_loop.handle());
    watch::watch_recent_files(&event_loop.handle());
    // Settings apply as soon as they're saved.
    watch::watch_settings(&event_loop.handle());
    watch::watch_plugins(&event_loop.handle());
    // A fallback face loaded on its own thread wakes the loop, which takes it in between paints.
    {
        use smithay::reexports::calloop::ping;
        let (waker, landed) = ping::make_ping()?;
        event_loop
            .handle()
            .insert_source(landed, |_, _, state| state.fallback_fonts_landed())
            .map_err(|err| err.error)?;
        fallback::set_waker(waker);
    }
    // What a player is doing after a media key.
    state.media_replies = Some(channel_into(event_loop, Slipstream::media_played)?);
    // The screen-sharing portal's chooser asks here what to share.
    share::listen(&event_loop.handle(), &state.socket_name.to_string_lossy());
    // The session's notification server.
    if wanted("SLIPSTREAM_NOTIFICATIONS") {
        notify::serve(channel_into(event_loop, Slipstream::notification_event)?);
    }
    // The tray's watcher and host: apps' tray icons, as background apps in the centre.
    if wanted("SLIPSTREAM_TRAY") {
        tray::serve(channel_into(event_loop, Slipstream::tray_event)?);
    }
    // The portal backend: telling apps to be dark, shortcuts apps keep while another app has the keyboard,
    // and apps asking the desktop to stay awake or not to log out yet.
    if wanted("SLIPSTREAM_PORTAL") {
        let shortcut_events = channel_into(event_loop, Slipstream::shortcut_event)?;
        let holds = channel_into(event_loop, Slipstream::portal_holds)?;
        portal::serve(shortcut_events, holds);
        watch::watch_shortcuts(&event_loop.handle());
    }
    // The password card for programs that need an administrator's say-so. Polkit takes one
    // agent a session only.
    if wanted("SLIPSTREAM_POLKIT") {
        let events = channel_into(event_loop, Slipstream::polkit_event)?;
        state.polkit.events = Some(events.clone());
        polkit::serve(events);
    }
    // Where X11 and Electron apps ask for the screen to stay awake.
    if wanted("SLIPSTREAM_SCREENSAVER") {
        screensaver::serve(channel_into(event_loop, Slipstream::screensaver_event)?);
    }
    // Where the app you're using asks to show you the window that holds a process.
    if wanted("SLIPSTREAM_LOOK") {
        look::serve(channel_into(event_loop, Slipstream::look_event)?);
    }
    Ok(())
}

/// The login session, or a text console: the real screens, keyboard and mouse.
fn start_on_hardware(
    event_loop: &mut EventLoop<'static, Slipstream>,
    state: &mut Slipstream,
) -> Result<(), Box<dyn std::error::Error>> {
    // Only the portal captures a real screen, whatever the environment asks.
    if std::env::var_os("SLIPSTREAM_CAPTURE_ANYONE").is_some() {
        tracing::warn!("SLIPSTREAM_CAPTURE_ANYONE is ignored outside a nested run");
    }
    // Debug steps press keys and run commands; a login session takes none, whatever its
    // environment says.
    if std::env::var_os("SLIPSTREAM_DEBUG").is_some() {
        tracing::warn!("SLIPSTREAM_DEBUG is ignored outside a nested run");
    }
    // Before anything starts, so every child connects here and none reaches for X11.
    // The socket's name also goes in SLIPSTREAM_LIVE_SOCKET, so a Slipstream started from
    // inside this session knows not to nest on it.
    launch::set_own_display(&state.socket_name, true);
    udev::run(event_loop, state)?;
    tracing::info!(
        "Slipstream is running on WAYLAND_DISPLAY={}. Super+Return opens a terminal, Super+E \
         files, a tapped Super the apps; Ctrl+Alt+Del is the way out",
        state.socket_name.to_string_lossy()
    );
    Ok(())
}

/// A window inside another desktop, for trying Slipstream out and for its tests.
fn start_nested(
    event_loop: &mut EventLoop<'static, Slipstream>,
    state: &mut Slipstream,
) -> Result<(), Box<dyn std::error::Error>> {
    // Nested, the volume, the radios and logind belong to the desktop around this window, so
    // commands that would change them are only logged.
    let held = launch::holds_machine_commands(
        true,
        std::env::var_os("SLIPSTREAM_REAL_COMMANDS").as_deref(),
    );
    launch::hold_machine_commands(held);
    if held {
        tracing::info!(
            "nested: volume, brightness, radio, power-mode and logind commands are logged, not run"
        );
    }
    // Tools such as grim speak the capture protocols directly; a nested check may let them.
    let open = capture::opens_to_anyone(
        true,
        std::env::var_os("SLIPSTREAM_CAPTURE_ANYONE").as_deref(),
    );
    capture::open_to_anyone(open);
    if open {
        tracing::info!("capture open to every unsandboxed client (nested test opt-in)");
    }
    // Debug steps, and the `lock` step among them, which a login session never has.
    state.debug = debug::Script::from_env();
    lock::allow_steps(lock::steps_allowed_for(true));
    // Before the window, whose output connecting already asks things of the backend (the lid
    // switch, for one).
    state.nested = true;
    crate::winit::init_winit(event_loop, state)?;

    // Children connect here, while the window stays connected to the host.
    launch::set_own_display(&state.socket_name, false);
    tracing::info!(
        "listening on WAYLAND_DISPLAY={}. The focused window holds the keyboard, Super included: \
         Super+arrows move focus, Super+1–9 and Super+Ctrl+←/→ switch workspace, Super+Shift+1–9 \
         and Super+Shift+←/→ move the window there, Super+Return opens a terminal, Ctrl+Alt \
         lets go of the keyboard, and closing the window quits",
        state.socket_name.to_string_lossy()
    );
    Ok(())
}

/// One pass of the event loop, after its events: the timers and the bookkeeping that runs
/// whether or not anything was drawn.
fn pass(state: &mut Slipstream) {
    // The way out's timers run here, so a window closing ends the grace on the same pass.
    state.tick_exit();
    // Idle listeners hear about this pass's input once, however many events it brought.
    state.notify_idle_listeners();
    // And a recorded layout's, so it finishes on the pass its last window arrives.
    state.tick_restore();
    // The layout goes to disk here once the desktop has settled, so a crash still leaves one.
    state.tick_record();
    // A knock's hint sound that has played to its end.
    state.knocks.reap();
    // The lock by itself after idle, and a sleep waiting for the lock to be drawn.
    state.tick_lock();
    // Low battery: the wallpaper's pace, the warnings and the countdown to sleep.
    state.tick_battery();
    // Night light's schedule, and its warmth easing in and out.
    state.tick_night_light();
    // Which agents are at work, for the faded desktop's traces.
    state.tick_agents();
    state.drop_dead_streams();
    // A look at another window ends once the keyboard, the window or the lock says so.
    state.tick_look();
    state.refresh_pointer_focus();
    // The portal picks windows to share from this list.
    let windows = state.all_open_windows();
    // And so do the plugins that need to see them.
    state.plugins_see_windows(&windows);
    // And which apps are in the background, for those that need that.
    state.sync_toplevels(windows);
    state.space.refresh();
    state.popups.cleanup();
    // Queued replies go out after every pass, not only on redraw.
    let _ = state.display_handle.flush_clients();
}

/// Quits if the event loop stops turning. On real hardware a frozen compositor leaves only the
/// power button; quitting brings the login screen back.
///
/// It counts its own looks rather than reading a clock: some kernels count the time asleep in
/// the monotonic clock, so after a night shut a clock says the loop missed hours, and the
/// watchdog could look before the loop's first pass awake. A sleep is one look whatever its
/// length, so the loop always gets its full time to come back.
fn start_watchdog(heartbeat: Arc<AtomicU64>) {
    const STUCK_SECS: u64 = 15;
    const LOOK_SECS: u64 = 5;
    std::thread::spawn(move || {
        let mut seen = heartbeat.load(Ordering::Relaxed);
        let mut still = 0;
        loop {
            std::thread::sleep(Duration::from_secs(LOOK_SECS));
            let now = heartbeat.load(Ordering::Relaxed);
            if now == seen {
                still += 1;
            } else {
                seen = now;
                still = 0;
            }
            // Unchanged for `still` looks means stuck for at least `still * LOOK_SECS` seconds.
            if still * LOOK_SECS > STUCK_SECS {
                tracing::error!(
                    "the event loop has been stuck for over {STUCK_SECS} seconds; quitting so the \
                     login screen comes back"
                );
                // This is the exit that most needs the teardown: a session that crashed leaves a
                // stale WAYLAND_DISPLAY in the user manager, pointing the next login's portals
                // and services at a socket that isn't there. It runs on this thread, not the
                // frozen one, so a wedged event loop can't hold it up.
                end_session();
                slipstream_config::command::end_all();
                std::process::exit(2);
            }
        }
    });
}

/// logind ending the session, or a system shutdown. The decision has already been taken outside
/// Slipstream, so this doesn't go through the way out's overlay: it tears the session down and
/// stops the loop, which runs the same tail as any other exit.
fn watch_for_sigterm(event_loop: &EventLoop<'static, Slipstream>) {
    let signals = match Signals::new(&[Signal::SIGTERM]) {
        Ok(signals) => signals,
        Err(err) => {
            tracing::warn!("couldn't watch for SIGTERM: {err}");
            return;
        }
    };
    let inserted =
        event_loop
            .handle()
            .insert_source(signals, |event, _, state: &mut Slipstream| {
                tracing::info!(signal = ?event.signal(), "asked to stop");
                end_session();
                state.loop_signal.stop();
            });
    if let Err(err) = inserted {
        tracing::warn!("couldn't watch for SIGTERM: {}", err.error);
    }
}

/// Tells the user manager a graphical session is up. `graphical-session.target` has
/// `RefuseManualStart=yes`, so it can only be brought up as a dependency of a session target of
/// our own — and until something does, every unit with `Requisite=graphical-session.target`
/// refuses to start: the portal first among them, which is what stops Flatpaks from opening a
/// file dialog or sharing a screen.
fn start_session_target() {
    let _ = launch::command("systemctl")
        .args(["--user", "reset-failed"])
        .status();
    let result = launch::command("systemctl")
        .args(["--user", "start", SESSION_TARGET])
        .status();
    match result {
        Ok(status) if status.success() => tracing::info!("the session target is up"),
        Ok(status) => tracing::warn!("couldn't start {SESSION_TARGET}: {status}"),
        Err(err) => tracing::warn!("couldn't run systemctl: {err}"),
    }
}

/// Starts the session's autostart apps, once: when XWayland is ready, with its `DISPLAY`
/// imported first so they all have it, or without one when XWayland is off, failed or slow. Off
/// the event loop, since the import waits on the user manager and on D-Bus. Where no user manager
/// takes the target, or only the person's own apps are to start, Slipstream reads the autostart
/// folders itself.
pub(crate) fn start_autostart(display: Option<String>) {
    if !SESSION.load(Ordering::Relaxed) || AUTOSTARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        if let Some(display) = &display {
            // Both places, as `import_environment` does: the user manager for units, dbus-daemon
            // for what it activates itself.
            let _ = launch::command("systemctl")
                .args(["--user", "import-environment", "DISPLAY"])
                .env("DISPLAY", display)
                .status();
            let _ = launch::command("dbus-update-activation-environment")
                .args(["--systemd", "DISPLAY"])
                .env("DISPLAY", display)
                .status();
        }
        if !settings::startup().session.others_autostart {
            tracing::info!("starting only your own autostart apps");
            autostart::start_all(true);
            return;
        }
        let result = launch::command("systemctl")
            .args(["--user", "start", "--no-block", AUTOSTART_TARGET])
            .status();
        // A start that fails queues nothing, so starting the apps here never doubles them up.
        match result {
            Ok(status) if status.success() => tracing::info!("the autostart apps are starting"),
            Ok(status) => {
                tracing::info!("no user manager started {AUTOSTART_TARGET} ({status})");
                autostart::start_all(false);
            }
            Err(err) => {
                tracing::info!("no systemctl to start {AUTOSTART_TARGET} ({err})");
                autostart::start_all(false);
            }
        }
    });
}

/// The other end of `import_environment` and `start_session_target`, on every way out: the
/// normal one, and the watchdog's. Called while the Wayland socket is still open, so units
/// stopping with it can still talk to the compositor. Safe to call twice.
fn end_session() {
    if !SESSION.load(Ordering::Relaxed) {
        return;
    }
    // Once, however many ways out reach here.
    if SESSION_ENDED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = launch::command("systemctl")
        .args([
            "--user",
            "start",
            "--job-mode=replace-irreversibly",
            SHUTDOWN_TARGET,
        ])
        .status();
    // So a later desktop session doesn't inherit a dead display.
    let mut unset = vec!["--user".to_string(), "unset-environment".to_string()];
    unset.extend(SESSION_VARS.iter().map(|name| name.to_string()));
    unset.extend(portal_units::THEME_VARS.iter().map(|name| name.to_string()));
    unset.push("DISPLAY".to_string());
    let _ = launch::command("systemctl").args(&unset).status();
}

/// A panic goes into the log like any other error, and a panic on the event loop's thread, which
/// ends the compositor, tears the session down on its way out as every other exit does. Without
/// that, the user manager kept this session's WAYLAND_DISPLAY and pointed the next login's
/// portals at a socket that was gone. A panic on another thread (a D-Bus server, a reaper) leaves
/// the compositor running, so it only logs.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        tracing::error!(thread = name, "panicked: {info}");
        if name == "main" {
            end_session();
            slipstream_config::command::end_all();
        }
        default(info);
    }));
}

fn init_logging() {
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
    // Colour codes only on a terminal: the login session writes to a log file.
    let format = tracing_subscriber::fmt::layer().with_ansi(std::io::stderr().is_terminal());
    // `RUST_LOG` as a list of `target=level` and a bare default level, `slipstream=trace,info`.
    let filter: tracing_subscriber::filter::Targets = std::env::var("RUST_LOG")
        .ok()
        .filter(|directives| !directives.trim().is_empty())
        .and_then(|directives| directives.parse().ok())
        .unwrap_or_else(|| {
            tracing_subscriber::filter::Targets::new()
                .with_default(tracing_subscriber::filter::LevelFilter::INFO)
        });
    tracing_subscriber::registry()
        .with(filter)
        .with(QuietWhileLocked)
        .with(ClosedPopups)
        .with(format)
        .init();
}

/// Nothing at trace level is logged while the screen is locked. Smithay traces every key it
/// handles, by keysym and by keycode, and a key typed at the lock is a character of a password.
struct QuietWhileLocked;

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for QuietWhileLocked {
    fn register_callsite(
        &self,
        metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        // Asked every time, since the answer changes as the lock comes and goes.
        if *metadata.level() == tracing::Level::TRACE {
            tracing::subscriber::Interest::sometimes()
        } else {
            tracing::subscriber::Interest::always()
        }
    }

    fn enabled(
        &self,
        metadata: &tracing::Metadata<'_>,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        !quiet(*metadata.level(), lock::held() || polkit::asking())
    }
}

/// Whether a log line or span at `level` is dropped.
fn quiet(level: tracing::Level, locked: bool) -> bool {
    locked && level == tracing::Level::TRACE
}

/// Drops the one Smithay error that only ever reports an app doing what it should. Closing a menu
/// or tooltip, GTK and Chrome destroy the popup, then clear its surface and commit it. Smithay
/// checks that last commit as if the popup were still there, looks for it to send it an error,
/// can't find it and logs "surface missing from known popups". Nothing is wrong, and there is no
/// one to tell: the popup has gone. Matched by message, so any other Smithay error still shows.
struct ClosedPopups;

/// Smithay's words, at `smithay::wayland::shell::xdg`.
const CLOSED_POPUP: &str = "surface missing from known popups";

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for ClosedPopups {
    fn event_enabled(
        &self,
        event: &tracing::Event<'_>,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) -> bool {
        !closed_popup(event)
    }
}

/// Whether `event` is Smithay's error about a popup the app has already destroyed.
fn closed_popup(event: &tracing::Event<'_>) -> bool {
    struct Message(bool);
    impl tracing::field::Visit for Message {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}") == CLOSED_POPUP;
            }
        }
    }
    let metadata = event.metadata();
    if metadata.target() != "smithay::wayland::shell::xdg"
        || *metadata.level() != tracing::Level::ERROR
    {
        return false;
    }
    let mut message = Message(false);
    event.record(&mut message);
    message.0
}

/// Tells D-Bus and systemd where the display is, so anything they start (portals, services, apps
/// opened for another app) opens on Slipstream, and tells systemd how apps find their theme, so an
/// app opened for another looks like the rest of the session.
///
/// **On the calling thread, and before the session target starts.** A unit started before the
/// import landed would come up with no `WAYLAND_DISPLAY`, connect to nothing and fail every
/// request — which looks like working.
fn import_environment() {
    // Both, because they populate different places: systemd's user manager environment for units,
    // and dbus-daemon's activation environment for anything it starts itself.
    portal_units::keep_theme_from_backends();
    // Emptied, not removed (D-Bus can't remove one), for anything an earlier session told D-Bus.
    // First: dbus-broker passes this on to the user manager, whose own values come next.
    let blank = portal_units::THEME_VARS.map(|name| format!("{name}="));
    let _ = launch::command("dbus-update-activation-environment")
        .args(blank)
        .status();
    let mut import = vec!["--user".to_string(), "import-environment".to_string()];
    import.extend(SESSION_VARS.iter().map(|name| name.to_string()));
    import.extend(portal_units::THEME_VARS.iter().map(|name| name.to_string()));
    let _ = launch::command("systemctl").args(&import).status();
    let mut activation = vec!["--systemd".to_string()];
    activation.extend(SESSION_VARS.iter().map(|name| name.to_string()));
    let result = launch::command("dbus-update-activation-environment")
        .args(&activation)
        .status();
    match result {
        Ok(status) if status.success() => {
            tracing::info!("session environment shared with D-Bus and systemd")
        }
        Ok(status) => tracing::warn!("dbus-update-activation-environment failed: {status}"),
        Err(err) => tracing::warn!("couldn't run dbus-update-activation-environment: {err}"),
    }
}

/// Does what Plasma's `plasma-kwallet-pam.service` does. At login `pam_kwallet` keeps the password
/// on a socket and waits for the session to connect and send its environment; if nothing connects,
/// the wallet stays locked and the first app that wants a secret gets a wallet password prompt.
fn unlock_kwallet() {
    if std::env::var_os("PAM_KWALLET5_LOGIN").is_none() {
        return;
    }
    let candidates = [
        // Fedora, openSUSE
        "/usr/libexec/pam_kwallet_init".to_string(),
        // Arch
        "/usr/lib/pam_kwallet_init".to_string(),
        // Debian, Ubuntu
        format!(
            "/usr/lib/{}-linux-gnu/libexec/pam_kwallet_init",
            std::env::consts::ARCH
        ),
    ];
    let Some(init) = candidates.iter().find(|path| launch::installed(path)) else {
        tracing::warn!(
            "pam_kwallet is set up but pam_kwallet_init isn't installed; KDE Wallet stays locked"
        );
        return;
    };
    let result = launch::command(init)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match result {
        Ok(status) if status.success() => tracing::info!("login password handed to KDE Wallet"),
        Ok(status) => tracing::warn!("{init} failed: {status}"),
        Err(err) => tracing::warn!("couldn't run {init}: {err}"),
    }
}

/// The client named by `--command` (or `-c`), started inside Slipstream.
fn spawn_client(args: &[String]) {
    let command = args
        .iter()
        .position(|arg| arg == "-c" || arg == "--command")
        .and_then(|i| args.get(i + 1));
    if let Some(command) = command.cloned() {
        // On a thread, since the child waits for its scope before it runs.
        std::thread::spawn(move || {
            let mut process = crate::launch::command(&command);
            let id = crate::app_scope::command_id(std::slice::from_ref(&command));
            let hold = crate::app_scope::hold(&mut process, id);
            let spawned = process.spawn();
            drop(hold);
            match spawned {
                Ok(mut child) => {
                    let _ = child.wait();
                }
                Err(err) => tracing::warn!("couldn't start {command}: {err}"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn portal_backends_d_bus_starts_are_not_told_to_ask_the_portal() {
        for name in super::portal_units::THEME_VARS {
            assert!(
                !super::SESSION_VARS.contains(&name),
                "{name} would reach the portal backends"
            );
        }
    }

    #[test]
    fn nothing_at_trace_level_is_logged_while_locked() {
        use tracing::Level;
        assert!(super::quiet(Level::TRACE, true));
        assert!(!super::quiet(Level::TRACE, false));
        assert!(!super::quiet(Level::DEBUG, true));
        assert!(!super::quiet(Level::INFO, true));
    }

    #[test]
    fn only_smithays_error_about_a_closed_popup_is_dropped() {
        use std::sync::{Arc, Mutex};
        use tracing_subscriber::layer::SubscriberExt;

        /// Every message that gets past the layers before it.
        struct Kept(Arc<Mutex<Vec<String>>>);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Kept {
            fn on_event(
                &self,
                event: &tracing::Event<'_>,
                _: tracing_subscriber::layer::Context<'_, S>,
            ) {
                struct Text(String);
                impl tracing::field::Visit for Text {
                    fn record_debug(
                        &mut self,
                        _: &tracing::field::Field,
                        value: &dyn std::fmt::Debug,
                    ) {
                        self.0 = format!("{value:?}");
                    }
                }
                let mut text = Text(String::new());
                event.record(&mut text);
                self.0.lock().unwrap().push(text.0);
            }
        }

        let kept = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry()
            .with(super::ClosedPopups)
            .with(Kept(kept.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(target: "smithay::wayland::shell::xdg", "surface missing from known popups");
            tracing::error!(target: "smithay::wayland::shell::xdg", "surface missing from known toplevels");
            tracing::warn!(target: "smithay::wayland::shell::xdg", "surface missing from known popups");
            tracing::error!(target: "slipstream", "surface missing from known popups");
        });
        assert_eq!(
            *kept.lock().unwrap(),
            [
                "surface missing from known toplevels",
                "surface missing from known popups",
                "surface missing from known popups",
            ]
        );
    }
}

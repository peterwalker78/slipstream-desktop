//! The session's comings and goings: the way out, recording the layout and putting it back at
//! login, the screen-sharing picker, and asking logind to sleep or shut down.

use super::*;

impl Slipstream {
    /// Every window a person would call open: on any workspace, docked to the bar, or minimised
    /// into the code rain. Not popups, not override-redirect X11 surfaces, not Slipstream's own overlays. The
    /// one definition of what's open, used by the way out to list, to ask, and to wait.
    pub fn mapped_windows(&self) -> Vec<exit::Open<Window>> {
        self.open_windows()
            .into_iter()
            .map(|(window, minimised)| exit::Open {
                app: self.window_name(&window),
                title: window_title(&window),
                minimised,
                window,
            })
            .collect()
    }

    /// Every open window, and whether it is minimised into the code rain.
    pub(super) fn open_windows(&self) -> Vec<(Window, bool)> {
        self.workspaces
            .all_windows()
            .into_iter()
            .map(|window| (window, false))
            .chain(
                self.docking
                    .dock
                    .iter()
                    .map(|docked| (docked.window.clone(), false)),
            )
            .chain(
                self.rain
                    .streams
                    .iter()
                    .map(|stream| (stream.window.clone(), true)),
            )
            .filter(|(window, _)| window.alive())
            .collect()
    }

    /// The apps asking through the inhibit portal for the session not to end yet: each one's name
    /// and its reason.
    fn ending_held(&self) -> Vec<(String, String)> {
        self.idle
            .portal
            .iter()
            .filter(|hold| hold.logout)
            .map(|hold| {
                let name = self
                    .explorer
                    .app_name(&hold.app)
                    .unwrap_or_else(|| pretty_name(&hold.app));
                (name, hold.reason.clone())
            })
            .collect()
    }

    /// Ctrl+Alt+Del: the way out, on its chooser. Pressed again while it is up, it closes, as
    /// every other panel's own key does.
    pub fn open_way_out(&mut self) {
        if self.exit.is_some() {
            self.cancel_exit();
            return;
        }
        self.close_panels();
        let open = self.mapped_windows();
        tracing::info!(windows = open.len(), "the way out: asking which");
        let wall = self.wall();
        self.record.exit_record = Some(self.take_record());
        self.exit = Some(
            Exit::choosing(
                open,
                wall,
                self.clock.reduced_motion,
                self.settings.session.remember,
            )
            .held(self.ending_held()),
        );
    }

    /// Log out, Restart or Shut down: the way out asks first, then gives the apps a moment to
    /// close themselves. Only the watchdog's emergency quit skips it.
    pub fn begin_exit(&mut self, intent: Intent) {
        if self.exit.is_some() {
            return;
        }
        self.close_panels();
        let open = self.mapped_windows();
        tracing::info!(intent = intent.verb(), windows = open.len(), "the way out");
        let wall = self.wall();
        self.record.exit_record = Some(self.take_record());
        self.exit = Some(
            Exit::new(
                intent,
                open,
                wall,
                self.clock.reduced_motion,
                self.settings.session.remember,
            )
            .held(self.ending_held()),
        );
    }

    /// Ends the way out while it is still asking, as Esc on its card does.
    pub fn cancel_exit(&mut self) {
        tracing::info!("the way out was cancelled");
        self.exit = None;
        self.record.exit_record = None;
    }

    /// Something moved. The layout goes to disk once the desktop has been still for
    /// `RECORD_SETTLE`, so every retile can say so without costing anything.
    pub(super) fn note_layout_change(&mut self) {
        if self.settings.session.remember {
            self.record.record_due = Some(self.wall() + RECORD_SETTLE);
        }
    }

    /// A pass of the event loop: the layout is written down once the desktop has settled, so the
    /// watchdog's emergency exit, a wedged GPU or a power cut still leave something to come
    /// back to, which is when a person most wants their desktop back. Wall time, so bullet time
    /// can't hold the save off.
    pub fn tick_record(&mut self) {
        let Some(due) = self.record.record_due else {
            // An agent's session starts and ends inside a terminal without anything moving, so
            // a desktop that has stood still is looked at again now and then.
            if self.settings.session.remember
                && self.owns_state
                && self.wall() >= self.record.record_again
            {
                self.record.record_due = Some(self.wall());
            }
            return;
        };
        // The record belongs to the compositor that owns the state folder.
        if !self.owns_state {
            self.record.record_due = None;
            return;
        }
        if self.wall() < due {
            return;
        }
        // Until the offer has been answered and the windows have landed, what's on screen is a
        // layout half-built from the file itself, and no record of what the person was doing.
        if !self.restore_looked || self.offer.is_some() || self.restoring.is_some() {
            return;
        }
        // The way out has its own record, taken whole when its card went up. Saving again while
        // the apps close one by one would write a half-empty desktop over a good one.
        if self.exit.is_some() {
            return;
        }
        self.record.record_due = None;
        self.record.record_again = self.wall() + RECORD_REFRESH;
        if !self.settings.session.remember {
            return;
        }
        let record = self.take_record();
        // An empty desktop is never written over a real record: it says nothing worth reopening,
        // and it is what "start clean" leaves on screen until the first window opens.
        if record.windows.is_empty() {
            return;
        }
        // A write that failed leaves the file as it was, so the next look writes again.
        if self.record.writer.take_failed() {
            self.record.saved_record = None;
        }
        if self
            .record
            .saved_record
            .as_ref()
            .is_some_and(|saved| saved.same_desktop(&record))
        {
            return;
        }
        // Off the event loop: the write syncs the disk, which can take seconds.
        self.record.writer.write(session::path(), record.clone());
        self.record.saved_record = Some(record);
    }

    /// The session an AI agent left a note about in `window`'s terminal, if the terminal's process
    /// has that window alone: a process with more than one window can't say which of them a shell
    /// belongs to.
    pub(super) fn agent_session(&self, window: &Window) -> Option<resume::Session> {
        self.agent_session_or_why(window).ok()
    }

    /// `agent_session`, or why there is none.
    fn agent_session_or_why(&self, window: &Window) -> Result<resume::Session, resume::Miss> {
        let Some(pid) = self.window_pid(window) else {
            return Err(resume::Miss::NoShell);
        };
        let windows = self
            .all_open_windows()
            .iter()
            .filter(|other| self.window_pid(other) == Some(pid))
            .count();
        if windows > 1 {
            return Err(resume::Miss::Windows(windows));
        }
        resume::in_terminal(pid)
    }

    /// Ends the process of a terminal whose agent's session comes back with the layout, as a logout
    /// with no desktop to ask it first would. Its "programs are still running" question would only
    /// hold the way out up for an answer the layout has already given.
    ///
    /// The program that left the note is told first, with SIGTERM, that the session is ending:
    /// otherwise all it sees is its terminal hanging up, as when its window is closed, and one
    /// that winds its session down for a closed window would do that at every logout too.
    fn end_terminal(&mut self, window: &Window) {
        let Some(pid) = self.window_pid(window) else {
            self.close_window(window);
            return;
        };
        tracing::info!(
            window = logged_app(window),
            "closing a terminal whose agent comes back with the layout"
        );
        if let Some(session) = self.agent_session(window) {
            // SAFETY: as below; the note's process is one under this terminal's shell.
            unsafe { libc::kill(session.agent as libc::pid_t, libc::SIGTERM) };
        }
        // SAFETY: kill takes a pid and a signal and touches no memory of ours. An X11 window's pid
        // is its own claim, but only one naming a terminal with an agent's note gets this far.
        if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } != 0 {
            self.close_window(window);
        }
    }

    /// The desktop as it stands: which app is on which workspace, where it sits in the tiling, what
    /// gravity was doing with it, and what is in the code rain. Apps and places only — no window
    /// titles are ever written down. A terminal in which an AI agent has left word of how to
    /// reopen its session has that with it.
    pub(super) fn take_record(&self) -> session::Record {
        let mut windows = Vec::new();
        let mut workspaces = Vec::new();
        let focused = self.focused_window();
        let session = |window: &Window| self.agent_session(window);
        for index in 0..self.workspaces.count() {
            let workspace = self.workspaces.get(index);
            let mut here = workspace.layout.windows();
            // On a floating workspace the windows that float only because it does are written
            // down too, after the tiled ones, so it comes back floating them.
            if workspace.floats {
                here.extend(
                    workspace
                        .floating
                        .windows()
                        .into_iter()
                        .filter(|window| !crate::floating::opens_floating(window)),
                );
            }
            let slot_of = |window: &Window| here.iter().position(|w| w == window);
            for (slot, window) in here.iter().enumerate() {
                let Some(app) = window_app_id(window) else {
                    continue;
                };
                windows.push(with_agent_session(
                    session::Win {
                        app,
                        // Counting from 1 in the file; the name goes with the tree below.
                        workspace: Some(index + 1),
                        slot,
                        focused: focused.as_ref() == Some(window),
                        gravity: if workspace.floats {
                            Some(crate::gravity::Rung::Floating.label().to_string())
                        } else {
                            workspace
                                .gravity
                                .is_on()
                                .then(|| workspace.gravity.rung(window).label().to_string())
                        },
                        ..session::Win::default()
                    },
                    session(window),
                ));
            }
            if let Some(shape) = workspace.layout.shape() {
                // Slot numbers, so the tree means something without the windows themselves.
                let shape = shape.map(&slot_of);
                if let Some(shape) = shape {
                    workspaces.push(session::Tiling {
                        index: index + 1,
                        name: workspace.name.clone(),
                        tiles: session::encode(&shape),
                    });
                }
            }
        }
        for (slot, stream) in self.rain.streams.iter().enumerate() {
            if let Some(app) = window_app_id(&stream.window) {
                windows.push(with_agent_session(
                    session::Win {
                        app,
                        workspace: None,
                        slot,
                        in_rain: true,
                        ..session::Win::default()
                    },
                    session(&stream.window),
                ));
            }
        }
        // A docked window has no place in any workspace's tree: it is kept as one more in the
        // rain, with the pane's size, and goes back up to the bar from there.
        if let Some(docked) = &self.docking.dock
            && let Some(app) = window_app_id(&docked.window)
        {
            windows.push(with_agent_session(
                session::Win {
                    app,
                    workspace: None,
                    slot: self.rain.streams.len(),
                    in_rain: true,
                    docked: Some(docked.size.label().to_string()),
                    ..session::Win::default()
                },
                session(&docked.window),
            ));
        }
        session::Record::new(self.active_workspace() + 1, windows, workspaces)
    }

    /// Looks for a recorded layout once the desktop entries have been read, and offers it — or
    /// puts it straight back, with `reopen-without-asking` on. Runs on passes of the event loop
    /// until it can answer, since the apps are read on another thread a moment after startup.
    pub(super) fn look_for_a_recorded_layout(&mut self) {
        // Nothing was recorded, so there is nothing to put back and nothing sitting on disk. And a
        // compositor that doesn't own the state folder leaves its record to the one that does.
        if !self.settings.session.remember || !self.owns_state {
            self.restore_looked = true;
            return;
        }
        // Without the entries every app in the record would look lost. Give them a moment; if
        // they never arrive, say so rather than throwing the layout away silently.
        if !self.explorer.apps_read() {
            if self.wall() > CATALOGUE_WAIT {
                self.restore_looked = true;
                tracing::warn!("the apps weren't read in time; the recorded layout is left alone");
            }
            return;
        }
        // The apps are started with XWayland's display, which Steam can't open without and a
        // terminal hands on to what's run in it. One that never comes up holds nothing back.
        if self.x11_starting && self.wall() < X11_WAIT {
            return;
        }
        self.restore_looked = true;
        let path = session::path();
        let record = match session::read(&path) {
            Ok(Some(record)) => record,
            Ok(None) => return,
            Err(err) => {
                tracing::warn!(path = %path.display(), "couldn't read the layout: {err}");
                return;
            }
        };
        let plan = self.plan_from(&record);
        if plan.is_empty() {
            tracing::info!(
                lost = plan.lost().len(),
                "nothing in the record can be reopened"
            );
            return;
        }
        tracing::info!(
            windows = plan.len(),
            lost = plan.lost().len(),
            saved_at = record.saved_at,
            "a recorded layout is waiting"
        );
        if self.settings.session.reopen_without_asking {
            self.start_restore(plan);
            return;
        }
        let wall = self.wall();
        self.offer = Some(Offer::new(
            plan.len(),
            plan.app_names(),
            plan.lost().to_vec(),
            wall,
        ));
        // Held until it's answered, so the plan's expiry starts when the apps are launched.
        self.restoring = Some(plan);
    }

    /// A record as a plan, with each app matched to its desktop entry. An app with no entry is
    /// left out and named on the card; its id is never run as a command, because any client can
    /// set any `app_id`.
    pub(super) fn plan_from(&self, record: &session::Record) -> restore::Plan<Window> {
        let wall = self.wall();
        let count = self.workspaces.count();
        restore::Plan::new(
            record,
            wall,
            |id| {
                self.explorer
                    .app_for(id)
                    .filter(|app| !app.exec.is_empty())
                    .map(|app| restore::Entry {
                        id: app.id,
                        name: app.name,
                        exec: app.exec,
                        in_terminal: app.terminal,
                        emulates_terminal: app.emulates_terminal,
                    })
            },
            count,
            |index| {
                let name = record
                    .workspaces
                    .iter()
                    .find(|tiling| tiling.index == index)
                    .map(|tiling| tiling.name.as_str())
                    .unwrap_or("");
                restore::workspace_now(name, index, count, |name| self.workspaces.named(name))
            },
        )
    }

    /// Enter on the offer card, or `reopen-without-asking`: launch every recorded app and let the
    /// windows claim their places as they arrive.
    pub(super) fn start_restore(&mut self, mut plan: restore::Plan<Window>) {
        let wall = self.wall();
        plan.restart(wall);
        let launching = plan.to_launch();
        tracing::info!(apps = launching.len(), "putting the layout back");
        for (index, start) in launching.into_iter().enumerate() {
            // A failure is in the log; the card already named anything it can't bring back.
            let reopen = start.resume.as_deref().map(|command| launch::Reopen {
                command,
                directory: start.directory.as_deref(),
                shell: start.shell.as_deref(),
                search_path: start.search_path.as_deref(),
            });
            let done: launch::Done = Box::new(move |state, result| {
                if let (Ok(pid), Some(plan)) = (result, state.restoring.as_mut()) {
                    plan.started(index, pid);
                }
            });
            let _ = launch::again(&start.id, &start.exec, start.in_terminal, reopen, done);
        }
        self.restoring = Some(plan);
    }

    /// A new window that a recorded place was waiting for: it goes where it was recorded rather
    /// than beside whatever has focus. Returns whether it claimed one, so `add_window` knows to
    /// leave it alone.
    pub(super) fn claim_restored(&mut self, window: &Window, area: Rect) -> bool {
        let Some(app) = window_app_id(window) else {
            return false;
        };
        let wall = self.wall();
        let Some(mut plan) = self.restoring.take() else {
            return false;
        };
        let lineage = self
            .window_pid(window)
            .map(|pid| crate::notify::lineage(std::path::Path::new("/proc"), pid))
            .unwrap_or_default();
        let claim = plan.claim(&app, window, &lineage, wall);
        self.restoring = Some(plan);
        let Some(claim) = claim else {
            return false;
        };
        // A window recorded in the code rain is tiled first and poured into its stream at the end,
        // when the streams can be put back in the order they were in.
        let index = claim.workspace.unwrap_or_else(|| self.active_workspace());
        if self.workspaces.find(window) != Some(index) {
            self.take_off_workspace(window);
            self.workspaces.insert(index, window.clone(), None, area);
        }
        if claim.workspace.is_some() {
            self.rebuild_workspace(index, area);
        }
        self.retile();
        // Nothing takes focus while the desktop is filling up: the recorded window gets it back
        // once everything has landed, and a window opening meanwhile shouldn't steal it.
        if self.focused_window().is_none() {
            self.restore_focus();
        }
        tracing::debug!(
            app,
            workspace = index + 1,
            "a window claimed its recorded place"
        );
        true
    }

    /// A Wayland window's `app_id` arrives on its first commit, after `new_toplevel` has already
    /// tiled it, so a layout coming back looks again here: the window moves to where it was
    /// recorded the moment it says which app it is. (An X11 window has its class from the start
    /// and claims its place in `add_window`.)
    pub fn claim_on_commit(&mut self, surface: &WlSurface) {
        let wall = self.wall();
        if self
            .restoring
            .as_ref()
            .is_none_or(|plan| plan.settled(wall))
        {
            return;
        }
        let Some(window) = self
            .space
            .elements()
            .find(|window| window.wl_surface().as_deref() == Some(surface))
            .cloned()
        else {
            return;
        };
        // Already placed, or not tiled anywhere yet: nothing to do either way.
        if self
            .restoring
            .as_ref()
            .is_some_and(|plan| plan.holds(&window))
            || self.workspaces.find(&window).is_none()
        {
            return;
        }
        let Some(area) = self.output_area() else {
            return;
        };
        self.claim_restored(&window, area);
    }

    /// Puts workspace `index`'s recorded tree back around the windows that have claimed its slots.
    /// Anything on the workspace the record didn't know about is tiled in again afterwards, so a
    /// window opened by hand mid-restore isn't thrown away.
    pub(super) fn rebuild_workspace(&mut self, index: usize, area: Rect) {
        let Some(shape) = self.restoring.as_ref().and_then(|plan| plan.tree(index)) else {
            return;
        };
        let recorded = shape.leaves();
        let workspace = self.workspaces.get_mut(index);
        let extras: Vec<Window> = workspace
            .layout
            .windows()
            .into_iter()
            .filter(|window| !recorded.contains(window))
            .collect();
        workspace.layout.rebuild(&shape);
        for extra in extras {
            workspace.layout.insert(extra, None, area);
        }
    }

    /// A pass of the event loop while a layout is going back up: the offer is looked for once, and
    /// the restore finishes when every recorded window has come back or the wait is over.
    pub fn tick_restore(&mut self) {
        if !self.restore_looked {
            self.look_for_a_recorded_layout();
        }
        // While the offer is still up nothing has been launched, so nothing can have settled.
        if self.offer.is_some() {
            return;
        }
        let wall = self.wall();
        if self
            .restoring
            .as_ref()
            .is_some_and(|plan| plan.settled(wall))
        {
            self.finish_restore();
        }
    }

    /// The last of it, once the windows have landed or the wait is up: gravity, the code rain, the
    /// docked pane, the workspace that was in front, and finally focus.
    pub(super) fn finish_restore(&mut self) {
        let Some(plan) = self.restoring.take() else {
            return;
        };
        for index in 0..self.workspaces.count() {
            let gravity = plan.gravity(index);
            if gravity.is_on() {
                self.workspaces.get_mut(index).gravity = gravity;
            }
            if plan.floats(index) {
                self.set_workspace_floating(index, true);
            }
        }
        // Quietly: a toast per stream would bury the desktop you just asked for.
        for window in plan.to_minimise() {
            self.minimise(&window);
        }
        if let Some((window, size)) = plan.to_dock() {
            self.dock_window(&window, size);
        }
        let active = plan.active();
        if active != self.active_workspace() {
            let here = self.focused_screen_name();
            let show = self.screens.show(active, self.workspaces.count());
            // The layout coming back is where the session left off, not a move to watch: the
            // view is put there rather than slid there.
            if show.moved_to.is_none() {
                self.motion.jump_camera(&here, active);
            }
        }
        self.retile();
        match plan.focus() {
            Some(window) if self.workspaces.find(&window) == Some(active) => {
                self.focus_window(&window)
            }
            _ => self.restore_focus(),
        }
        let missing = plan.len() - plan.claimed();
        tracing::info!(
            windows = plan.claimed(),
            missing,
            workspace = active + 1,
            "the layout is back"
        );
        if missing > 0 {
            let plural = if missing == 1 { "window" } else { "windows" };
            self.notify_self(
                &format!("{missing} {plural} didn’t come back"),
                "Their apps were asked to start but no window arrived. Everything else is where \
                 it was.",
                false,
            );
        }
    }

    /// Esc on the offer card. The record is left where it is: it's replaced at the next logout,
    /// and deleting it would turn "not this time" into "never".
    pub fn offer_key(&mut self, sym: Keysym) {
        let Some(offer) = self.offer.as_mut() else {
            return;
        };
        let act = offer.key(sym);
        self.act_on_offer(act);
    }

    pub fn offer_click(&mut self, x: f64, y: f64) {
        let Some(offer) = self.offer.as_mut() else {
            return;
        };
        let act = offer.click(x, y);
        self.act_on_offer(act);
    }

    /// The pointer moved while the offer is up: whatever it's over lights up.
    pub fn offer_hover(&mut self, pos: Point<f64, Logical>) {
        let Some((_, screen)) = self.overlay_screen() else {
            return;
        };
        let pos = pos - Point::from((screen.x as f64, screen.y as f64));
        if let Some(offer) = self.offer.as_mut() {
            offer.hover(pos.x, pos.y);
        }
    }

    pub(super) fn act_on_offer(&mut self, act: offer::Act) {
        match act {
            offer::Act::Nothing => {}
            offer::Act::Reopen => {
                let card = self.offer.take().map(|card| card.close());
                self.close_card(card);
                if let Some(plan) = self.restoring.take() {
                    self.start_restore(plan);
                }
            }
            offer::Act::Clean => {
                let card = self.offer.take().map(|card| card.close());
                self.close_card(card);
                self.restoring = None;
                tracing::info!("starting clean; the recorded layout is left alone");
            }
        }
    }

    /// Makes the workspaces the settings' list (`Workspaces::reconcile`): windows stay with their
    /// workspace through renames and reordering, a deleted workspace's windows join the one before
    /// it, and every screen follows the workspace it was showing.
    pub(super) fn set_workspaces(&mut self, entries: &[(u32, String)], min: usize) {
        if self.bullet.is_some() {
            // Its frames, labels and pans are all by index; coming back out is simpler than
            // re-aiming every one of them.
            self.bullet_back();
        }
        let area = self.output_area().unwrap_or(Rect {
            x: 0,
            y: 0,
            w: 1280,
            h: 800,
        });
        let before = self.workspaces.count();
        let map = self.workspaces.reconcile(entries, min, area);
        let count = self.workspaces.count();
        self.screens.remap(&map, count);
        for screen in self.screens.iter() {
            self.motion
                .jump_camera(&screen.output.name(), screen.workspace);
        }
        self.retile();
        // A rename or a reorder leaves the focused window where it was, and the keyboard stays
        // with it: Settings saves on every key typed into a name, and taking the keyboard from
        // Settings each time would send the next key somewhere else. Only a focus the change has
        // stranded (its workspace deleted, or no longer on the screen) is put right.
        if !self.focus_survives_workspace_change() {
            self.restore_focus();
        }
        tracing::info!(before, count, "the workspace list changed");
    }

    /// A chooser has connected: the portal wants to know what to share. The card goes up with
    /// the portal's own list, in words a person can choose from.
    pub fn share_asked(&mut self, stream: std::os::unix::net::UnixStream) {
        share::read_request(&self.loop_handle, stream, |state, request| match request {
            Ok((list, reply)) => state.open_share_picker(&list, Some(reply)),
            Err(why) => tracing::warn!("the share picker's request was refused: {why}"),
        });
    }

    /// Opens the picker on the portal's list. `reply` is where the answer goes; a debug step has
    /// none.
    pub fn open_share_picker(&mut self, list: &str, reply: Option<std::os::unix::net::UnixStream>) {
        // Nothing can be chosen behind the lock, and a picker left waiting would take the first
        // Enter after unlocking. Dropping `reply` answers the portal with nothing: declined.
        if self.lock.is_some() {
            tracing::info!("sharing declined: the screen is locked");
            return;
        }
        if self.share.is_some() {
            // One question at a time. Dropping the stream answers the second asker with nothing,
            // which its portal reads as declined.
            tracing::info!("a second app asked to share while the picker was up; declined");
            return;
        }
        let choices = share::parse(list);
        if choices.is_empty() {
            tracing::info!("asked to share, with nothing to choose from");
            return;
        }
        let rows = choices
            .iter()
            .map(|choice| self.share_row(choice))
            .collect();
        tracing::info!(choices = choices.len(), "an app asked to share the screen");
        let now = self.wall();
        self.close_panels();
        self.share = Some(Picker::new(choices, rows, reply, now));
        self.wake_ui();
    }

    /// What a row of the picker says about a source.
    pub(super) fn share_row(&self, choice: &share::Choice) -> card::Row {
        match &choice.source {
            share::Source::Screen { name } => {
                let output = self.space.outputs().find(|output| output.name() == *name);
                let size = output
                    .and_then(|output| output.current_mode())
                    .map(|mode| format!("{}×{}", mode.size.w, mode.size.h));
                let count = self.space.outputs().count();
                card::Row {
                    name: if count > 1 {
                        format!("Screen {name}")
                    } else {
                        "The whole screen".to_string()
                    },
                    title: String::new(),
                    note: size.map(|size| (size, crate::panel::HINT)),
                }
            }
            share::Source::Window { identifier } => match self.captures.window_for(identifier) {
                Some(window) => card::Row {
                    name: self.window_name(&window),
                    title: window_title(&window),
                    note: self
                        .rain
                        .streams
                        .iter()
                        .any(|stream| stream.window == window)
                        .then(|| ("minimised".to_string(), crate::panel::HINT)),
                },
                None => card::Row {
                    name: "A window".to_string(),
                    title: String::new(),
                    note: None,
                },
            },
        }
    }

    pub fn share_key(&mut self, sym: Keysym, shift: bool) {
        let now = self.wall();
        let Some(picker) = self.share.as_mut() else {
            return;
        };
        let act = picker.key(sym, shift, now);
        self.act_on_share(act);
    }

    pub fn share_click(&mut self, x: f64, y: f64) {
        let now = self.wall();
        let Some(picker) = self.share.as_mut() else {
            return;
        };
        let act = picker.click(x, y, now);
        self.act_on_share(act);
    }

    pub fn share_hover(&mut self, pos: Point<f64, Logical>) {
        if self.lock.is_some() {
            return;
        }
        let Some(screen) = self.focused_screen_geometry() else {
            return;
        };
        let pos = pos - screen.loc.to_f64();
        if let Some(picker) = self.share.as_mut() {
            picker.hover(pos.x, pos.y);
        }
    }

    pub(super) fn act_on_share(&mut self, act: share::Act) {
        let yes = match act {
            share::Act::Nothing => return,
            share::Act::Share => true,
            share::Act::Cancel => false,
        };
        let Some(mut picker) = self.share.take() else {
            return;
        };
        self.close_card(Some(picker.close()));
        match picker.asking.clone() {
            // A program asked to record the screen itself. Its frames have been waiting on this.
            share::Asking::Capture { exe, .. } => {
                if yes {
                    self.allow_capture(exe, picker.remembers());
                } else {
                    self.refuse_capture(exe);
                }
            }
            share::Asking::Portal => {
                match picker.chosen() {
                    Some(choice) if yes => tracing::info!(source = ?choice.source, "sharing"),
                    _ => tracing::info!("sharing declined"),
                }
                picker.answer(yes);
            }
        }
    }

    /// Writes the record down, or deletes it, as the switch on the card said. Called once, at the
    /// point of no return, and waited for: through the writer, so an earlier record still being
    /// written can't land after this one.
    pub(super) fn keep_record(&mut self, remember: bool) {
        if !self.owns_state {
            return;
        }
        let path = session::path();
        let windows = match (remember, self.record.exit_record.take()) {
            (true, Some(record)) => {
                let windows = record.windows.len();
                self.record.writer.write(path.clone(), record);
                Some(windows)
            }
            // Off means no record sitting in the state directory at all, not a stale one.
            _ => {
                self.record.writer.forget(path.clone());
                None
            }
        };
        self.record.writer.flush();
        if self.record.writer.take_failed() {
            tracing::warn!(path = %path.display(), "couldn't keep the layout");
        } else if let Some(windows) = windows {
            tracing::info!(windows, path = %path.display(), "layout written down");
        }
    }

    /// A pass of the event loop while the way out is on screen: what's still open, and whether a
    /// timer has run out. Wall time, so bullet time can't stretch a logout.
    pub fn tick_exit(&mut self) {
        let Some(mut exit) = self.exit.take() else {
            return;
        };
        let open = self.mapped_windows();
        let act = exit.tick(self.wall(), &open);
        self.exit = Some(exit);
        self.act_on_exit(act);
    }

    /// A key while the way out is taking every one of them.
    pub fn exit_key(&mut self, sym: Keysym) {
        let Some(mut exit) = self.exit.take() else {
            return;
        };
        let wall = self.wall();
        let act = exit.key(sym, wall);
        self.exit = Some(exit);
        self.act_on_exit(act);
    }

    pub(super) fn act_on_exit(&mut self, act: Act<Window>) {
        match act {
            Act::Nothing => {}
            Act::Close(windows) => {
                let remember = self.exit.as_ref().is_some_and(Exit::remember);
                let (ask, end) = crate::exit::split_closing(windows, remember, |window| {
                    match self.agent_session_or_why(window) {
                        Ok(_) => true,
                        Err(resume::Miss::NoShell) => false,
                        // Said for every terminal, so one that should have come back and didn't
                        // can be told from one that never had an agent in it.
                        Err(why) => {
                            tracing::info!(
                                window = logged_app(window),
                                "a terminal that doesn't come back with an agent's session: {why}"
                            );
                            false
                        }
                    }
                });
                for window in ask {
                    self.close_window(&window);
                }
                for window in end {
                    self.end_terminal(&window);
                }
            }
            // Nothing was lost: the desktop is as it was, minus whatever already closed.
            Act::Cancel => {
                let card = self.exit.take().map(|mut exit| exit.close());
                self.close_card(card);
                self.record.exit_record = None;
            }
            // The one answer that keeps the session: the card goes and the lock comes up.
            Act::Lock => {
                self.exit = None;
                self.record.exit_record = None;
                self.lock_now();
            }
            // The switch on the card is the setting, so it is still on the next time.
            Act::Remember(on) => {
                self.change_settings(move |settings| settings.session.remember = on)
            }
            Act::Go(intent) => {
                let remember = self.exit.as_ref().is_some_and(Exit::remember);
                self.keep_record(remember);
                match intent {
                    Intent::LogOut => {
                        tracing::info!("logging out");
                        self.loop_signal.stop();
                    }
                    // These end the session the same way, having asked every app first.
                    Intent::Restart | Intent::ShutDown => {
                        if let Some(power) = crate::power::Power::for_intent(intent) {
                            self.request_power(power);
                        }
                    }
                }
            }
        }
    }

    /// Asks logind for Sleep, Restart or Shut down, on a thread of its own. The answer comes back
    /// through `power_answers` to `power_answered`.
    pub fn request_power(&mut self, power: crate::power::Power) {
        let answers = self.power_answers.clone();
        crate::power::request(
            power,
            crate::power::Answerer::current(),
            crate::power::ask,
            move |answer| {
                let _ = answers.send(answer);
            },
        );
    }

    pub(super) fn power_answered(&mut self, answer: crate::power::Answer) {
        match answer {
            crate::power::Answer::Refused(refusal) => self.power_refused(refusal),
            // Nested, no logind ends the session, so it ends here, as Log out does. The record was
            // already kept on the way out.
            crate::power::Answer::StoodIn(power) if power.ends_the_session() => {
                tracing::info!(?power, "nested: stopping instead");
                self.loop_signal.stop();
            }
            crate::power::Answer::StoodIn(_) => {}
        }
    }

    /// logind said no. Restart and Shut down have closed every app and faded the screen to black
    /// by now: the way out is cleared, which lifts the black, and a toast says what was refused.
    pub(super) fn power_refused(&mut self, refusal: crate::power::Refused) {
        if refusal.power != crate::power::Power::Sleep {
            self.exit = None;
            self.record.exit_record = None;
        }
        let (title, body) = refusal.message();
        self.wake_ui();
        self.notify_self(&title, &body, false);
    }

    /// The pointer moved while the way out is up: whatever it's over lights up. `pos` is in the
    /// whole desktop's coordinates, as the pointer keeps them; the card knows its own screen's.
    pub fn exit_hover(&mut self, pos: Point<f64, Logical>) {
        if self.exit.is_none() {
            return;
        }
        let Some((_, screen)) = self.overlay_screen() else {
            return;
        };
        let pos = pos - Point::from((screen.x as f64, screen.y as f64));
        if let Some(exit) = self.exit.as_mut() {
            exit.hover(pos.x, pos.y);
        }
    }

    /// A click on the way out's card.
    pub fn exit_click(&mut self, x: f64, y: f64) {
        let Some(mut exit) = self.exit.take() else {
            return;
        };
        let wall = self.wall();
        let act = exit.click(x, y, wall);
        self.exit = Some(exit);
        self.act_on_exit(act);
    }
}

/// A recorded window, with how to reopen the AI agent session left in its terminal, if one was.
fn with_agent_session(win: session::Win, agent: Option<resume::Session>) -> session::Win {
    let Some(agent) = agent else {
        return win;
    };
    session::Win {
        resume: Some(agent.command),
        directory: agent.directory,
        shell: agent.shell,
        search_path: agent.search_path,
        ..win
    }
}

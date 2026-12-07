//! Gravity: weighing windows, and Super+T's strip of arrangements.

use super::*;

impl Slipstream {
    /// The focused window moves one rung heavier or lighter along
    /// gravity's ladder of layouts.
    pub fn weigh(&mut self, heavier: bool) {
        if let Some(window) = self.focused_window() {
            self.weigh_window(&window, heavier);
        }
    }

    pub fn weigh_window(&mut self, window: &Window, heavier: bool) {
        let Some(index) = self.workspaces.find(window) else {
            return;
        };
        let history = self.focus_history.clone();
        let ws = self.workspaces.get_mut(index);
        let mut others: Vec<Window> = ws
            .layout
            .windows()
            .into_iter()
            .filter(|other| other != window)
            .collect();
        others.sort_by_key(|other| recency(&history, other));
        let step = ws.gravity.step(window, heavier, &others);
        if matches!(step, Step::Moved(_)) {
            // Gravity takes over the sizes, so a maximise ends rather than coming back after it.
            ws.maximised = None;
        }
        self.report_step(window, step);
        self.retile();
    }

    /// Super+T. A quick press puts the workspace in the arrangement last kept, floating or one of
    /// gravity's, or back to tiling; with Super held the arrangements appear side by side, and
    /// each further T moves along them (`arrange.rs`). An empty workspace has nothing to arrange
    /// but where new windows go, so there a press floats it, or tiles it again.
    pub fn toggle_gravity(&mut self) {
        if self.arrange.is_some() {
            self.step_arrangement(true);
            return;
        }
        let Some(window) = self.focused_window() else {
            let index = self.active_workspace();
            if self.workspaces.get(index).is_empty() {
                let floats = self.workspaces.get(index).floats;
                self.set_workspace_floating(index, !floats);
            }
            return;
        };
        let Some(index) = self.workspaces.find(&window) else {
            return;
        };
        let ws = self.workspaces.get(index);
        // A window floated by itself on a tiled workspace has nothing to arrange.
        if self.workspaces.is_floating(&window) && !ws.floats {
            return;
        }
        let arranged = ws.gravity.is_on() || ws.floats;
        // One tiled window looks the same in every arrangement but floating, so a quick press
        // goes nowhere but the strip still opens.
        let alone = ws.layout.windows().len() < 2 && self.arrangement != Rung::Floating;
        let to = if arranged || alone {
            Rung::Tiling
        } else {
            self.arrangement
        };
        let before = ws.settled(&crate::floating::own_size);
        self.arrange = Some(crate::arrange::Arrange::start(
            to,
            window.clone(),
            index,
            before,
            self.wall(),
            self.clock.reduced_motion,
        ));
        self.arrange_to(to);
    }

    /// The next arrangement along the strip, or the one before, put in force at once.
    pub fn step_arrangement(&mut self, forward: bool) {
        if let Some(rung) = self.arrange.as_mut().map(|arrange| arrange.step(forward)) {
            self.arrange_to(rung);
        }
    }

    /// A tile of the strip clicked: that arrangement, kept.
    pub fn pick_arrangement(&mut self, index: usize) {
        if let Some(rung) = self
            .arrange
            .as_mut()
            .and_then(|arrange| arrange.select(index))
        {
            self.arrange_to(rung);
            self.finish_arrangement();
        }
    }

    pub(super) fn arrange_to(&mut self, rung: Rung) {
        let Some((window, index)) = self
            .arrange
            .as_ref()
            .map(|arrange| (arrange.window.clone(), arrange.workspace))
        else {
            return;
        };
        if !window.alive() || self.workspaces.find(&window) != Some(index) {
            self.arrange = None;
            return;
        }
        if rung == Rung::Floating && !self.workspaces.get(index).floats {
            // The windows come loose from where they were before Super+T, not from the
            // arrangement the strip showed on the way to Floating.
            let before = self.arrange.as_ref().map(|arrange| arrange.before.clone());
            let area = self
                .area_for_workspace(index)
                .or_else(|| self.output_area());
            if let (Some(before), Some(area)) = (before, area) {
                self.workspaces.get_mut(index).restore(before, area);
            }
        }
        self.set_workspace_floating(index, rung == Rung::Floating);
        let ws = self.workspaces.get_mut(index);
        ws.gravity.arrange(&window, rung);
        if rung != Rung::Tiling {
            // Gravity takes over the sizes, so a maximise ends rather than coming back after it.
            ws.maximised = None;
        }
        self.tag(window, rung);
        self.retile();
    }

    /// What workspace `index` is arranged as, from `window`'s point of view: floating, or its
    /// rung under gravity, or tiling.
    pub(super) fn arrangement_of(&self, window: &Window, index: usize) -> Rung {
        let ws = self.workspaces.get(index);
        if ws.floats {
            Rung::Floating
        } else {
            ws.gravity.rung(window)
        }
    }

    /// Super let go: the arrangement on the strip stays, and a quick Super+T turns gravity on at
    /// it next time.
    pub fn finish_arrangement(&mut self) {
        let Some(arrange) = self.arrange.take() else {
            return;
        };
        let rung = self.arrangement_of(&arrange.window, arrange.workspace);
        if matches!(
            rung,
            Rung::Floating | Rung::Grid | Rung::Centre | Rung::Wide | Rung::Spotlight
        ) {
            self.arrangement = rung;
        }
    }

    /// Esc with Super held: the workspace goes back to how it was before Super+T.
    pub fn cancel_arrangement(&mut self) {
        let Some(arrange) = self.arrange.take() else {
            return;
        };
        let area = self
            .area_for_workspace(arrange.workspace)
            .or_else(|| self.output_area());
        if let Some(area) = area {
            self.workspaces
                .get_mut(arrange.workspace)
                .restore(arrange.before, area);
        }
        let rung = self.arrangement_of(&arrange.window, arrange.workspace);
        if arrange.window.alive() {
            self.tag(arrange.window, rung);
        }
        self.retile();
    }

    /// The strip's element, once Super has been held long enough, for a screen `screen` big.
    pub fn arrange_element<R>(
        &mut self,
        renderer: &mut R,
        screen: smithay::utils::Size<i32, smithay::utils::Logical>,
        scale: f64,
    ) -> Option<smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement<R>>
    where
        R: smithay::backend::renderer::Renderer + smithay::backend::renderer::ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        let now = self.wall();
        let mut arrange = self.arrange.take()?;
        let element = if arrange.visible(now) {
            let pictures = self.arrangement_pictures(&arrange.window, arrange.workspace);
            let ring = self.panel_ring();
            let key = self.key_name(crate::keys::Action::ToggleGravity);
            let frame = crate::panel::Frame {
                size: screen,
                scale,
                time: now,
                accent: self.panel_accent(),
                attention: self.panel_attention(),
                ring: self.panel_ring(),
                bar: self.bar_place(),
                reduced_motion: false,
            };
            arrange.element(renderer, frame, ring, pictures, key)
        } else {
            None
        };
        self.arrange = Some(arrange);
        element
    }

    /// Each arrangement on the strip as it would place this workspace's windows, `window` marked.
    pub(super) fn arrangement_pictures(
        &mut self,
        window: &Window,
        index: usize,
    ) -> Vec<Vec<crate::arrange::Pane>> {
        let Some(area) = self.area_for_workspace(index) else {
            return Vec::new();
        };
        let stays = |window: &Window| crate::floating::opens_floating(window);
        let head = |window: &Window| self.head_if_floating(window);
        let ws = self.workspaces.get(index);
        // The workspace as it would tile, and as it would float, whichever it does now.
        let mut tiled = ws.clone();
        if tiled.floats {
            tiled.tile_all(&stays, area);
        }
        let floated = if ws.floats {
            ws.clone()
        } else {
            let mut floated = tiled.clone();
            floated.gravity.off();
            floated.maximised = None;
            let tiles = floated.rects_within(area, &min_size);
            floated.float_all(&tiles, area, &head);
            floated
        };
        let windows = tiled.layout.windows();
        let (outer, inner) = (tiled.layout.outer_gap, tiled.layout.inner_gap);
        crate::arrange::CHOICES
            .iter()
            .map(|rung| {
                let rects = match rung {
                    Rung::Tiling => tiled.layout.rects_within(area, &min_size),
                    // Each window with its title bar, if it wears one.
                    Rung::Floating => floated
                        .floating
                        .rects_headed(area, &crate::floating::own_size, &head)
                        .into_iter()
                        .map(|(window, rect)| {
                            let up = head(&window);
                            let framed = crate::layout::Rect {
                                y: rect.y - up,
                                h: rect.h + up,
                                ..rect
                            };
                            (window, framed)
                        })
                        .collect(),
                    _ => {
                        let mut gravity = tiled.gravity.clone();
                        gravity.arrange(window, *rung);
                        gravity.rects(&windows, area, outer, inner)
                    }
                };
                crate::arrange::picture(&rects, area, Some(window))
            })
            .collect()
    }

    /// Tags the window with its new rung. The tag is the whole answer: a step past either end of
    /// the ladder, or with nothing else to arrange, changes nothing and says nothing.
    pub(super) fn report_step(&mut self, window: &Window, step: Step) {
        if let Step::Moved(rung) = step {
            self.tag(window.clone(), rung);
        }
    }

    /// Shows `window`'s new rung on it for a moment, and logs the change.
    pub(super) fn tag(&mut self, window: Window, rung: Rung) {
        tracing::info!(window = logged_app(&window), rung = rung.label(), "gravity");
        let now = self.clock.tick();
        self.tags.retain(|(tagged, ..)| *tagged != window);
        self.tags.push((window, rung, now));
    }
}

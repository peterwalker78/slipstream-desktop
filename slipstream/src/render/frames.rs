//! Telling clients about frames: which were shown, how, and when to draw the next.

use super::*;

impl Slipstream {
    /// Who wants to hear when this frame reaches `output`: every window on it whose surfaces
    /// were drawn, per `states`.
    pub fn presentation_feedback(
        &self,
        output: &Output,
        states: &RenderElementStates,
    ) -> OutputPresentationFeedback {
        let mut feedback = OutputPresentationFeedback::new(output);
        for window in self.space.elements() {
            if !self.space.outputs_for_element(window).contains(output) {
                continue;
            }
            window.take_presentation_feedback(
                &mut feedback,
                |_, _| Some(output.clone()),
                |surface, _| surface_presentation_feedback_flags_from_states(surface, None, states),
            );
        }
        for layer in smithay::desktop::layer_map_for_output(output).layers() {
            layer.take_presentation_feedback(
                &mut feedback,
                |_, _| Some(output.clone()),
                |surface, _| surface_presentation_feedback_flags_from_states(surface, None, states),
            );
        }
        feedback
    }

    /// After drawing a screen: notes, per surface, which screen it is really being shown on.
    /// `send_frames` then paces each window by that screen's refresh rate rather than by whichever
    /// screen happened to draw last. Without this a window on a 60 Hz panel is woken at 60 plus
    /// 144 Hz when a 144 Hz monitor is plugged in, and a client that draws on every callback runs
    /// at the sum of every screen's rate.
    pub fn update_scanout_outputs(&mut self, output: &Output, states: &RenderElementStates) {
        use smithay::{
            backend::renderer::element::default_primary_scanout_output_compare,
            desktop::utils::update_surface_primary_scanout_output,
        };
        // Windows drawn from workspaces no screen is showing (bullet time, a window being shared)
        // count too: they are on this screen's frame, so this screen should pace them.
        for window in self
            .space
            .elements()
            .chain(self.drawn.drawn_off_space.iter())
        {
            window.with_surfaces(|surface, surface_states| {
                update_surface_primary_scanout_output(
                    surface,
                    output,
                    surface_states,
                    None,
                    states,
                    default_primary_scanout_output_compare,
                );
            });
        }
        for layer in smithay::desktop::layer_map_for_output(output).layers() {
            layer.with_surfaces(|surface, surface_states| {
                update_surface_primary_scanout_output(
                    surface,
                    output,
                    surface_states,
                    None,
                    states,
                    default_primary_scanout_output_compare,
                );
            });
        }
    }

    /// Frame callbacks after `output` has drawn: to every window in the space, and to the windows
    /// drawn outside it in that frame, which bullet time shows live. Nothing else hidden gets
    /// them, so windows on workspaces out of sight stay cheap.
    pub fn send_frames(&mut self, output: &Output) {
        use smithay::desktop::utils::surface_primary_scanout_output;
        let now = self.start_time.elapsed();
        let off_space = std::mem::take(&mut self.drawn.drawn_off_space);
        // A surface this screen isn't showing still gets a callback this often, so a window that
        // is hidden or fully covered carries on rather than freezing until it is looked at again.
        let throttle = Some(Duration::from_secs(1));
        // Alt+Tab's deck draws its windows as panes, not as themselves, so this screen doesn't
        // count as showing them; they are on screen all the same, and must keep drawing: let go,
        // the chosen one shows itself focused, and the one left shows itself not, as they fly.
        // Only on the screen the deck is drawn on, once it shows: the rest pace them as usual.
        let wall = self.wall();
        let in_deck: &[Window] = match self.deck.as_ref() {
            Some(deck)
                if deck.visible(wall) && self.screens.focused_output().as_ref() == Some(output) =>
            {
                &deck.windows
            }
            _ => &[],
        };
        let mut sent: Vec<&Window> = Vec::new();
        for window in self.space.elements().chain(off_space.iter()) {
            if sent.contains(&window) {
                continue;
            }
            if in_deck.contains(window) {
                window.send_frame(output, now, throttle, |_, _| Some(output.clone()));
            } else {
                window.send_frame(output, now, throttle, surface_primary_scanout_output);
            }
            sent.push(window);
        }
        self.send_layer_frames(output, now);
        self.send_cursor_frame(output, now);
    }

    /// And to the cursor an app has set, from the screen the pointer is on. XWayland holds back an
    /// X11 app's next cursor until the last one has had its callback, so without this the pointer
    /// keeps the shape it had when it came into the window: no arrows at its edges, no hand over
    /// a link. One hidden behind Slipstream's own cursor is answered too, to be right once that goes.
    fn send_cursor_frame(&self, output: &Output, now: Duration) {
        let CursorImageStatus::Surface(surface) = &self.cursor_status else {
            return;
        };
        let here = self
            .space
            .output_geometry(output)
            .is_some_and(|geo| geo.to_f64().contains(self.pointer_location()));
        if here && surface.alive() {
            smithay::desktop::utils::send_frames_surface_tree(
                surface,
                output,
                now,
                None,
                |_, _| Some(output.clone()),
            );
        }
    }
}

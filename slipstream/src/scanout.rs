//! Telling a fullscreen window which buffers its screen can show directly. A game that allocates
//! from the scanout tranche gets its frames put straight on the screen, skipping the compositor's
//! own drawing, which is also what lets variable refresh follow it.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::{
    backend::{
        allocator::format::FormatSet,
        renderer::element::{Id, RenderElementStates, utils::select_dmabuf_feedback},
    },
    desktop::{Window, utils::surface_primary_scanout_output},
    output::Output,
    reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::TrancheFlags,
    wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder},
};

use crate::state::Slipstream;

/// The two feedbacks a screen hands out: the renderer's formats for everything it composites,
/// and the same with the screen's own formats preferred for a fullscreen window.
#[derive(Debug)]
pub struct Feedback {
    render: DmabufFeedback,
    scanout: DmabufFeedback,
}

impl Feedback {
    /// `main_device` and `render_formats` are the renderer's, as in the default feedback.
    /// `screen_device` is the DRM device lighting the screen and `plane_formats` its primary
    /// plane's. The scanout tranche keeps only formats the renderer can also read, so a buffer
    /// that can't go on the plane after all can still be drawn.
    pub fn new(
        main_device: libc::dev_t,
        render_formats: FormatSet,
        screen_device: libc::dev_t,
        plane_formats: &FormatSet,
    ) -> std::io::Result<Self> {
        let both: FormatSet = plane_formats
            .intersection(&render_formats)
            .copied()
            .collect();
        let builder = DmabufFeedbackBuilder::new(main_device, render_formats);
        Ok(Self {
            render: builder.clone().build()?,
            scanout: builder
                .add_preference_tranche(screen_device, TrancheFlags::Scanout, both, 4u32..=6)
                .build()?,
        })
    }

    /// The feedback for one surface, from how the last frame showed it. Only a fullscreen
    /// window's surfaces are ever offered the screen's formats: that is the only place a
    /// window's buffer can stand in for the whole frame.
    pub fn pick(
        &self,
        fullscreen: bool,
        surface: Id,
        states: &RenderElementStates,
    ) -> &DmabufFeedback {
        match fullscreen {
            true => select_dmabuf_feedback(surface, states, &self.render, &self.scanout),
            false => &self.render,
        }
    }

    fn is_scanout(&self, feedback: &DmabufFeedback) -> bool {
        std::ptr::eq(feedback, &self.scanout)
    }
}

/// Marks a surface that has been offered the scanout tranche, so it's logged once.
#[derive(Default)]
struct Offered(AtomicBool);

impl Slipstream {
    /// After `output` has drawn a frame: updates the feedback of every window on it that asked
    /// for some.
    pub fn send_dmabuf_feedback(
        &self,
        output: &Output,
        fullscreen: Option<&Window>,
        states: &RenderElementStates,
        feedback: &Feedback,
    ) {
        for window in self.space.elements() {
            let filling = fullscreen == Some(window);
            window.send_dmabuf_feedback(output, surface_primary_scanout_output, |surface, data| {
                let chosen = feedback.pick(filling, Id::from_wayland_resource(surface), states);
                if feedback.is_scanout(chosen) {
                    data.data_map.insert_if_missing_threadsafe(Offered::default);
                    let offered = data.data_map.get::<Offered>().expect("just inserted");
                    if !offered.0.swap(true, Ordering::Relaxed) {
                        tracing::info!(
                            output = output.name(),
                            "scanout: offered a fullscreen window buffers the screen can show directly"
                        );
                    }
                }
                chosen
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io::{Read, Write},
        os::unix::net::UnixStream,
        sync::Arc,
    };

    use smithay::{
        backend::{
            allocator::{Format, Fourcc, Modifier, dmabuf::Dmabuf},
            renderer::element::{
                RenderElementPresentationState, RenderElementState, RenderingReason,
            },
        },
        reexports::wayland_server::{Display, protocol::wl_buffer::WlBuffer},
        wayland::{
            buffer::BufferHandler,
            dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        },
    };

    use super::*;

    fn formats() -> FormatSet {
        [Fourcc::Argb8888, Fourcc::Xrgb8888]
            .into_iter()
            .map(|code| Format {
                code,
                modifier: Modifier::Linear,
            })
            .collect()
    }

    fn feedback() -> Feedback {
        Feedback::new(1, formats(), 2, &formats()).expect("a format table")
    }

    fn shown(presentation_state: RenderElementPresentationState) -> (Id, RenderElementStates) {
        let id = Id::new();
        let state = RenderElementState {
            visible_area: 100,
            presentation_state,
            needs_capture: false,
        };
        let states = RenderElementStates {
            states: HashMap::from([(id.clone(), state)]),
        };
        (id, states)
    }

    #[test]
    fn only_a_fullscreen_window_that_could_be_on_the_plane_is_offered_the_screens_formats() {
        use RenderElementPresentationState::{Rendering, ZeroCopy};
        let feedback = feedback();
        let failed = |reason| Rendering {
            reason: Some(reason),
        };
        for (label, fullscreen, presentation, its_own, scanout) in [
            ("on the plane", true, ZeroCopy, true, true),
            (
                "in the wrong format",
                true,
                failed(RenderingReason::FormatUnsupported),
                true,
                true,
            ),
            (
                "the plane refused it",
                true,
                failed(RenderingReason::ScanoutFailed),
                true,
                true,
            ),
            // Recording, or something drawn over it: the compositor chose to draw it.
            (
                "composited on purpose",
                true,
                Rendering { reason: None },
                true,
                false,
            ),
            ("another element on the plane", true, ZeroCopy, false, false),
            ("not fullscreen", false, ZeroCopy, true, false),
        ] {
            let (id, states) = shown(presentation);
            let id = if its_own { id } else { Id::new() };
            assert_eq!(
                feedback.is_scanout(feedback.pick(fullscreen, id, &states)),
                scanout,
                "{label}"
            );
        }
    }

    /// Only what Smithay asks of anything that offers GPU buffers.
    struct Server(DmabufState);

    smithay::delegate_dispatch2!(Server);

    impl BufferHandler for Server {
        fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
    }

    impl DmabufHandler for Server {
        fn dmabuf_state(&mut self) -> &mut DmabufState {
            &mut self.0
        }

        fn dmabuf_imported(&mut self, _: &DmabufGlobal, _: Dmabuf, notifier: ImportNotifier) {
            notifier.failed();
        }
    }

    /// GTK before 4.20 (Debian 13, openSUSE Leap 16) takes whatever version is offered, and every
    /// GTK 4 app crashes as it starts on 6, which leaves out the main device.
    #[test]
    fn gpu_buffers_are_offered_at_a_version_older_gtk_can_take() {
        let mut display = Display::<Server>::new().expect("a display");
        let mut server = Server(DmabufState::new());
        let feedback = DmabufFeedbackBuilder::new(1, formats())
            .build()
            .expect("a format table");
        server
            .0
            .create_global_with_default_feedback::<Server>(&display.handle(), &feedback);
        let (ours, mut theirs) = UnixStream::pair().expect("a socket pair");
        display
            .handle()
            .insert_client(ours, Arc::new(()))
            .expect("the client inserts");

        // `wl_display.get_registry`, for the registry as object 2.
        let ask: Vec<u8> = [1u32, 12 << 16 | 1, 2]
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .collect();
        theirs.write_all(&ask).expect("asked");
        display.dispatch_clients(&mut server).expect("dispatched");
        display.flush_clients().expect("flushed");

        // The one global there is: object, size and opcode, name, interface, version.
        let mut answer = [0; 256];
        let read = theirs.read(&mut answer).expect("an answer");
        let answer = &answer[..read];
        let interface = b"zwp_linux_dmabuf_v1\0";
        assert_eq!(&answer[16..16 + interface.len()], interface);
        let version = u32::from_ne_bytes(answer[read - 4..].try_into().expect("a word"));
        assert!((4..=5).contains(&version), "offered version {version}");
    }
}

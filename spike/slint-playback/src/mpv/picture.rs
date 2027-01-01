use super::player::Renders;
use super::redraw::RedrawRequests;
use crate::mpv_platform::opengl::{self, Canvas, ContextSlintMadeCurrent, Size, Worked};
use crate::ui::MainWindow;
use libmpv2::render::{FBO, RenderContext, mpv_render_update};
use slint::{ComponentHandle, GraphicsAPI, Image, RenderingState};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::mem;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

const TOP_OF_THE_PICTURE_IN_THE_FIRST_ROW_OF_THE_TEXTURE: bool = false;
const _: () = assert!(
    mem::offset_of!(FBO, fbo) == 0
        && mem::offset_of!(FBO, width) == 4
        && mem::offset_of!(FBO, height) == 8,
    "libmpv2 hands its FBO to libmpv as it lies in memory, and libmpv reads the framebuffer, \
     the width and the height from it in this order"
);
const TROUBLES_TOLD_ONE_BY_ONE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the window does not draw with OpenGL, which libmpv needs to draw the picture")]
    NotOpenGl,
    #[error(transparent)]
    Canvas(#[from] opengl::Error),
    #[error("libmpv made no render context: {}", super::meaning(.0))]
    NoRenderContext(libmpv2::Error),
}

#[derive(Debug, Default)]
pub struct Drawn {
    new_frames_rendered: Cell<u64>,
    opengl_errors_after_rendering: Cell<u64>,
    troubles: RefCell<Vec<String>>,
    troubles_not_told_one_by_one: Cell<u64>,
    libmpv_has_its_render_context: Cell<bool>,
    renders_without_a_pending_frame: Cell<u64>,
}

impl Drawn {
    fn libmpv_rendered(&self, what: Draws) {
        match what {
            Draws::ANewFrame => self.libmpv_rendered_a_new_frame(),
            Draws::ThePictureAnewForTheWindow => {}
            Draws::WhatItCalledBackForWithNoFrameWaiting => self
                .renders_without_a_pending_frame
                .set(self.renders_without_a_pending_frame.get() + 1),
        }
    }

    fn libmpv_rendered_a_new_frame(&self) {
        self.new_frames_rendered
            .set(self.new_frames_rendered.get() + 1);
    }

    pub fn renders_without_a_pending_frame(&self) -> String {
        format!(
            "mpv picture: rendered_without_a_pending_frame={}",
            self.renders_without_a_pending_frame.get()
        )
    }

    fn opengl_had_errors_after_rendering(&self, errors: u32) {
        self.opengl_errors_after_rendering
            .set(self.opengl_errors_after_rendering.get() + u64::from(errors));
    }

    fn libmpv_got_its_render_context(&self) {
        self.libmpv_has_its_render_context.set(true);
    }

    fn libmpv_lost_its_render_context(&self) {
        self.libmpv_has_its_render_context.set(false);
    }

    fn trouble(&self, what: String) {
        let mut troubles = self.troubles.borrow_mut();
        if troubles.len() < TROUBLES_TOLD_ONE_BY_ONE {
            troubles.push(what);
        } else {
            self.troubles_not_told_one_by_one
                .set(self.troubles_not_told_one_by_one.get() + 1);
        }
    }

    pub fn troubles(&self) -> Vec<String> {
        let not_told_one_by_one = match self.troubles_not_told_one_by_one.get() {
            0 => None,
            more => Some(format!(
                "and {more} more troubles while the picture was drawn"
            )),
        };
        let render_context_left = self.libmpv_has_its_render_context.get().then(|| {
            "libmpv's render context was not freed while the window still had its OpenGL context"
                .to_owned()
        });
        self.troubles
            .borrow()
            .iter()
            .cloned()
            .chain(not_told_one_by_one)
            .chain(render_context_left)
            .collect()
    }
}

impl fmt::Display for Drawn {
    fn fmt(&self, line: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            line,
            "mpv summary: frames_rendered={} opengl_errors={}",
            self.new_frames_rendered.get(),
            self.opengl_errors_after_rendering.get()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Draws {
    ANewFrame,
    ThePictureAnewForTheWindow,
    WhatItCalledBackForWithNoFrameWaiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pass {
    resize_to: Option<Size>,
    libmpv_draws: Option<Draws>,
    image_goes_to_the_window: bool,
}

impl Pass {
    const NOTHING_TO_DO: Self = Self {
        resize_to: None,
        libmpv_draws: None,
        image_goes_to_the_window: false,
    };

    fn planned(
        canvas: Size,
        image_is_in_the_window: bool,
        viewer: Option<Size>,
        libmpv_has_a_new_frame: bool,
        libmpv_called_back_since_the_last_render: bool,
    ) -> Self {
        let Some(viewer) = viewer else {
            return Self::NOTHING_TO_DO;
        };
        let picture_is_new_to_the_window = viewer != canvas || !image_is_in_the_window;
        let libmpv_draws = if libmpv_has_a_new_frame {
            Some(Draws::ANewFrame)
        } else if picture_is_new_to_the_window {
            Some(Draws::ThePictureAnewForTheWindow)
        } else if libmpv_called_back_since_the_last_render {
            Some(Draws::WhatItCalledBackForWithNoFrameWaiting)
        } else {
            None
        };
        Self {
            resize_to: (viewer != canvas).then_some(viewer),
            libmpv_draws,
            image_goes_to_the_window: picture_is_new_to_the_window,
        }
    }
}

fn a_new_frame_is_among(news: u32) -> bool {
    news & mpv_render_update::Frame != 0
}

struct Drawing {
    libmpv: RenderContext<'static>,
    canvas: Canvas,
    image_is_in_the_window: bool,
    libmpv_drew_in_this_pass: bool,
}

pub struct Picture {
    player: Renders,
    window: slint::Weak<MainWindow>,
    redraws: Arc<RedrawRequests>,
    tell_whether_it_can_be_drawn: SyncSender<Result<(), Error>>,
    drawn: Rc<Drawn>,
    drawing: Option<Drawing>,
}

impl Picture {
    pub fn in_the_viewer_of(
        window: &MainWindow,
        player: Renders,
        drawn: Rc<Drawn>,
    ) -> (Self, Receiver<Result<(), Error>>) {
        let (tell_whether_it_can_be_drawn, told) = mpsc::sync_channel(1);
        let picture = Self {
            player,
            window: window.as_weak(),
            redraws: Arc::default(),
            tell_whether_it_can_be_drawn,
            drawn,
            drawing: None,
        };
        (picture, told)
    }

    pub fn rendering_reached(&mut self, state: &RenderingState, graphics: &GraphicsAPI<'_>) {
        let current = ContextSlintMadeCurrent::for_this_call_of_the_rendering_notifier(graphics);
        match (state, current) {
            (RenderingState::RenderingSetup, current) => self.set_up(current.as_ref()),
            (RenderingState::BeforeRendering, Some(current)) => self.draw(&current),
            (RenderingState::AfterRendering, _) => self.report_the_swap(),
            (RenderingState::RenderingTeardown, Some(current)) => self.tear_down(&current),
            _ => {}
        }
    }

    fn set_up(&mut self, current: Option<&ContextSlintMadeCurrent<'_>>) {
        let can_be_drawn = current
            .ok_or(Error::NotOpenGl)
            .and_then(|current| self.start_drawing(current))
            .map(|drawing| {
                self.drawing = Some(drawing);
                self.drawn.libmpv_got_its_render_context();
            });
        if let Err(TrySendError::Full(told_to_nobody) | TrySendError::Disconnected(told_to_nobody)) =
            self.tell_whether_it_can_be_drawn.try_send(can_be_drawn)
            && let Err(undrawable) = told_to_nobody
        {
            eprintln!("also failed: {undrawable}");
        }
    }

    fn start_drawing(&self, current: &ContextSlintMadeCurrent<'_>) -> Result<Drawing, Error> {
        let canvas = Canvas::create(current, Size::SMALLEST)?;
        let made = self
            .player
            .context_made_while_slints_context_is_current(&canvas, current);
        self.tell_of_opengl_errors(&made, "made its render context");
        let mut libmpv = match made.returned {
            Ok(libmpv) => libmpv,
            Err(unmade) => {
                canvas.delete_once_its_image_is_out_of_the_window(current);
                return Err(Error::NoRenderContext(unmade));
            }
        };
        libmpv.set_update_callback(asking_for_a_redraw_and_calling_nothing_of_libmpv(
            Arc::clone(&self.redraws),
            self.window.clone(),
        ));
        Ok(Drawing {
            libmpv,
            canvas,
            image_is_in_the_window: false,
            libmpv_drew_in_this_pass: false,
        })
    }

    fn draw(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        let (Some(drawing), Some(window)) = (&mut self.drawing, self.window.upgrade()) else {
            return;
        };
        let viewer = Size::new(
            window.get_viewer_width_in_pixels(),
            window.get_viewer_height_in_pixels(),
        );
        let libmpv_called_back_since_the_last_render =
            self.redraws.libmpv_called_back_since_the_last_render();
        let libmpv_has_a_new_frame = match drawing.libmpv.update() {
            Ok(news) => a_new_frame_is_among(news),
            Err(untold) => {
                self.drawn.trouble(format!(
                    "libmpv did not tell whether it has a new frame: {}",
                    super::meaning(&untold)
                ));
                false
            }
        };
        let pass = Pass::planned(
            drawing.canvas.size(),
            drawing.image_is_in_the_window,
            viewer,
            libmpv_has_a_new_frame,
            libmpv_called_back_since_the_last_render,
        );
        if let Some(size) = pass.resize_to
            && let Err(without_room) = drawing.canvas.resize(current, size)
        {
            self.drawn.trouble(without_room.to_string());
            return;
        }
        if let Some(what_libmpv_draws) = pass.libmpv_draws {
            let rendered = drawing
                .canvas
                .while_opengl_is_as_libmpv_expects(current, |target| {
                    self.redraws.a_render_begins();
                    drawing.libmpv.render::<()>(
                        target.framebuffer,
                        target.width,
                        target.height,
                        TOP_OF_THE_PICTURE_IN_THE_FIRST_ROW_OF_THE_TEXTURE,
                    )
                });
            drawing.libmpv_drew_in_this_pass = true;
            self.drawn
                .opengl_had_errors_after_rendering(rendered.opengl_errors_left);
            if rendered.opengl_errors_found > 0 {
                self.drawn.trouble(format!(
                    "OpenGL had {} errors waiting before libmpv rendered",
                    rendered.opengl_errors_found
                ));
            }
            match rendered.returned {
                Ok(()) => self.drawn.libmpv_rendered(what_libmpv_draws),
                Err(unrendered) => self.drawn.trouble(format!(
                    "libmpv did not render: {}",
                    super::meaning(&unrendered)
                )),
            }
        }
        if pass.image_goes_to_the_window {
            window.set_frame(drawing.canvas.image(current));
            drawing.image_is_in_the_window = true;
        }
    }

    fn report_the_swap(&mut self) {
        if let Some(drawing) = &mut self.drawing
            && mem::take(&mut drawing.libmpv_drew_in_this_pass)
        {
            drawing.libmpv.report_swap();
        }
    }

    fn tear_down(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        let Some(Drawing {
            mut libmpv, canvas, ..
        }) = self.drawing.take()
        else {
            return;
        };
        if let Some(window) = self.window.upgrade() {
            window.set_frame(Image::default());
        }
        libmpv.set_update_callback(|| {});
        let freed = canvas.while_opengl_is_as_libmpv_expects(current, move |_target| drop(libmpv));
        self.drawn.libmpv_lost_its_render_context();
        self.tell_of_opengl_errors(&freed, "freed its render context");
        canvas.delete_once_its_image_is_out_of_the_window(current);
    }

    fn tell_of_opengl_errors<R>(&self, worked: &Worked<R>, what_libmpv_did: &str) {
        if worked.opengl_errors_found > 0 || worked.opengl_errors_left > 0 {
            self.drawn.trouble(format!(
                "OpenGL had {} errors waiting before and {} after libmpv {what_libmpv_did}",
                worked.opengl_errors_found, worked.opengl_errors_left
            ));
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        if self.drawing.is_some() {
            eprintln!(
                "the window went without tearing its rendering down, so libmpv's render context \
                 is freed without the window's OpenGL context"
            );
        }
    }
}

fn asking_for_a_redraw_and_calling_nothing_of_libmpv(
    redraws: Arc<RedrawRequests>,
    window: slint::Weak<MainWindow>,
) -> impl Fn() + Send + 'static {
    move || {
        let asked = redraws.libmpv_called_back(|| {
            let redraws = Arc::clone(&redraws);
            let window = window.clone();
            slint::invoke_from_event_loop(move || {
                redraws.the_one_on_its_way_arrived();
                if let Some(window) = window.upgrade() {
                    window.window().request_redraw();
                }
            })
        });
        if let Err(unasked) = asked {
            eprintln!(
                "libmpv has a new frame, but the window could not be asked to redraw: {unasked}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Drawn, Draws, Pass, a_new_frame_is_among};
    use crate::mpv::redraw::RedrawRequests;
    use crate::mpv_platform::opengl::Size;
    use std::convert::Infallible;

    const NO_TROUBLES: [&str; 0] = [];

    fn size(width: i32, height: i32) -> Size {
        Size::new(width, height).unwrap()
    }

    #[test]
    fn a_pass_without_a_new_frame_a_new_size_or_a_call_of_libmpv_leaves_the_picture_as_it_is() {
        assert_eq!(
            Pass::planned(size(936, 400), true, Some(size(936, 400)), false, false),
            Pass::NOTHING_TO_DO
        );
    }

    #[test]
    fn a_new_frame_is_drawn_into_the_picture_the_window_already_has() {
        for libmpv_called_back_since_the_last_render in [false, true] {
            assert_eq!(
                Pass::planned(
                    size(936, 400),
                    true,
                    Some(size(936, 400)),
                    true,
                    libmpv_called_back_since_the_last_render
                ),
                Pass {
                    resize_to: None,
                    libmpv_draws: Some(Draws::ANewFrame),
                    image_goes_to_the_window: false,
                }
            );
        }
    }

    #[test]
    fn what_libmpv_called_back_for_is_drawn_though_it_tells_of_no_frame_waiting() {
        assert_eq!(
            Pass::planned(size(936, 400), true, Some(size(936, 400)), false, true),
            Pass {
                resize_to: None,
                libmpv_draws: Some(Draws::WhatItCalledBackForWithNoFrameWaiting),
                image_goes_to_the_window: false,
            }
        );
    }

    #[test]
    fn a_render_takes_what_libmpv_called_back_for_so_a_quiet_window_is_not_drawn_for_ever() {
        let requests = RedrawRequests::default();
        let planned_at_rest = || {
            Pass::planned(
                size(936, 400),
                true,
                Some(size(936, 400)),
                false,
                requests.libmpv_called_back_since_the_last_render(),
            )
        };
        assert_eq!(planned_at_rest(), Pass::NOTHING_TO_DO);

        let asked = requests.libmpv_called_back(|| Ok::<(), Infallible>(()));
        assert_eq!(asked, Ok(()));
        requests.the_one_on_its_way_arrived();
        for _pass_that_could_not_render in 0..2 {
            assert_eq!(
                planned_at_rest().libmpv_draws,
                Some(Draws::WhatItCalledBackForWithNoFrameWaiting)
            );
        }

        requests.a_render_begins();
        for _pass_of_a_quiet_window in 0..3 {
            assert_eq!(planned_at_rest(), Pass::NOTHING_TO_DO);
        }
    }

    #[test]
    fn a_viewer_of_another_size_gets_a_picture_of_that_size_drawn_anew_and_handed_over() {
        for (libmpv_has_a_new_frame, drawn) in [
            (false, Draws::ThePictureAnewForTheWindow),
            (true, Draws::ANewFrame),
        ] {
            for libmpv_called_back_since_the_last_render in [false, true] {
                assert_eq!(
                    Pass::planned(
                        size(936, 400),
                        true,
                        Some(size(1200, 500)),
                        libmpv_has_a_new_frame,
                        libmpv_called_back_since_the_last_render
                    ),
                    Pass {
                        resize_to: Some(size(1200, 500)),
                        libmpv_draws: Some(drawn),
                        image_goes_to_the_window: true,
                    }
                );
            }
        }
    }

    #[test]
    fn a_picture_the_window_does_not_have_yet_is_drawn_before_it_is_handed_over() {
        for libmpv_called_back_since_the_last_render in [false, true] {
            assert_eq!(
                Pass::planned(
                    size(936, 400),
                    false,
                    Some(size(936, 400)),
                    false,
                    libmpv_called_back_since_the_last_render
                ),
                Pass {
                    resize_to: None,
                    libmpv_draws: Some(Draws::ThePictureAnewForTheWindow),
                    image_goes_to_the_window: true,
                }
            );
        }
    }

    #[test]
    fn a_viewer_without_a_size_gets_no_picture() {
        for libmpv_has_a_new_frame in [false, true] {
            for image_is_in_the_window in [false, true] {
                for libmpv_called_back_since_the_last_render in [false, true] {
                    assert_eq!(
                        Pass::planned(
                            size(936, 400),
                            image_is_in_the_window,
                            None,
                            libmpv_has_a_new_frame,
                            libmpv_called_back_since_the_last_render
                        ),
                        Pass::NOTHING_TO_DO
                    );
                }
            }
        }
    }

    #[test]
    fn libmpv_has_a_new_frame_when_its_news_carry_the_frame_flag() {
        assert!(a_new_frame_is_among(1));
        assert!(a_new_frame_is_among(0b11));
        assert!(!a_new_frame_is_among(0));
        assert!(!a_new_frame_is_among(0b10));
    }

    #[test]
    fn the_summary_is_one_line_of_the_new_frames_rendered_and_the_opengl_errors_after_them() {
        let drawn = Drawn::default();
        assert_eq!(
            drawn.to_string(),
            "mpv summary: frames_rendered=0 opengl_errors=0"
        );

        for _frame in 0..3 {
            drawn.libmpv_rendered_a_new_frame();
        }
        drawn.opengl_had_errors_after_rendering(2);
        drawn.opengl_had_errors_after_rendering(0);
        drawn.opengl_had_errors_after_rendering(5);

        assert_eq!(
            drawn.to_string(),
            "mpv summary: frames_rendered=3 opengl_errors=7"
        );
    }

    #[test]
    fn only_renders_of_what_libmpv_called_back_for_count_as_without_a_pending_frame() {
        let drawn = Drawn::default();
        assert_eq!(
            drawn.renders_without_a_pending_frame(),
            "mpv picture: rendered_without_a_pending_frame=0"
        );

        drawn.libmpv_rendered(Draws::WhatItCalledBackForWithNoFrameWaiting);
        drawn.libmpv_rendered(Draws::ANewFrame);
        drawn.libmpv_rendered(Draws::ThePictureAnewForTheWindow);
        drawn.libmpv_rendered(Draws::WhatItCalledBackForWithNoFrameWaiting);

        assert_eq!(
            drawn.renders_without_a_pending_frame(),
            "mpv picture: rendered_without_a_pending_frame=2"
        );
    }

    #[test]
    fn only_renders_of_a_new_frame_count_as_frames_rendered_in_the_summary() {
        let drawn = Drawn::default();

        drawn.libmpv_rendered(Draws::ANewFrame);
        drawn.libmpv_rendered(Draws::ThePictureAnewForTheWindow);
        drawn.libmpv_rendered(Draws::WhatItCalledBackForWithNoFrameWaiting);
        drawn.libmpv_rendered(Draws::ANewFrame);

        assert_eq!(
            drawn.to_string(),
            "mpv summary: frames_rendered=2 opengl_errors=0"
        );
    }

    #[test]
    fn without_trouble_nothing_is_told_besides_the_summary() {
        assert_eq!(Drawn::default().troubles(), NO_TROUBLES);
    }

    #[test]
    fn the_first_troubles_are_told_one_by_one_and_the_rest_are_counted() {
        let drawn = Drawn::default();

        for render in 1..=11 {
            drawn.trouble(format!("render {render} failed"));
        }

        assert_eq!(
            drawn.troubles(),
            [
                "render 1 failed",
                "render 2 failed",
                "render 3 failed",
                "render 4 failed",
                "render 5 failed",
                "render 6 failed",
                "render 7 failed",
                "render 8 failed",
                "and 3 more troubles while the picture was drawn",
            ]
        );
    }

    #[test]
    fn a_render_context_that_was_freed_again_is_no_trouble() {
        let drawn = Drawn::default();

        drawn.libmpv_got_its_render_context();
        drawn.libmpv_lost_its_render_context();

        assert_eq!(drawn.troubles(), NO_TROUBLES);
    }

    #[test]
    fn a_render_context_still_there_when_the_window_is_gone_is_told_after_the_other_troubles() {
        let drawn = Drawn::default();

        drawn.libmpv_got_its_render_context();
        drawn.trouble("the picture got no room".to_owned());

        assert_eq!(
            drawn.troubles(),
            [
                "the picture got no room",
                "libmpv's render context was not freed while the window still had its OpenGL \
                 context",
            ]
        );
    }

    #[test]
    fn a_few_troubles_are_all_told() {
        let drawn = Drawn::default();

        drawn.trouble("the picture got no room".to_owned());

        assert_eq!(drawn.troubles(), ["the picture got no room"]);
    }
}

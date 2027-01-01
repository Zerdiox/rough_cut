use rc_platform::mpv;
use rc_platform::opengl::{self, Size};
use std::cell::{Cell, RefCell};
use std::fmt;

const TROUBLES_TOLD_ONE_BY_ONE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("the window does not draw with OpenGL, which libmpv needs to draw the picture")]
    NotOpenGl,
    #[error(transparent)]
    Canvas(#[from] opengl::Error),
    #[error("libmpv made no render context: {}", super::meaning(.0))]
    NoRenderContext(mpv::Error),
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
    pub fn libmpv_rendered(&self, what: Draws) {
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

    pub fn opengl_had_errors_after_rendering(&self, errors: u32) {
        self.opengl_errors_after_rendering
            .set(self.opengl_errors_after_rendering.get() + u64::from(errors));
    }

    pub fn libmpv_got_its_render_context(&self) {
        self.libmpv_has_its_render_context.set(true);
    }

    pub fn libmpv_lost_its_render_context(&self) {
        self.libmpv_has_its_render_context.set(false);
    }

    pub fn trouble(&self, what: String) {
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
pub enum Draws {
    ANewFrame,
    ThePictureAnewForTheWindow,
    WhatItCalledBackForWithNoFrameWaiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pass {
    pub resize_to: Option<Size>,
    pub libmpv_draws: Option<Draws>,
    pub image_goes_to_the_window: bool,
}

impl Pass {
    const NOTHING_TO_DO: Self = Self {
        resize_to: None,
        libmpv_draws: None,
        image_goes_to_the_window: false,
    };

    pub fn planned(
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

pub fn a_new_frame_is_among(news: u64) -> bool {
    news & mpv::A_NEW_FRAME_WAITS != 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resized {
    ToTheSizeAsked,
    NotForWantOfRoom,
}

pub trait DrawSteps<Proof> {
    fn canvas(&self) -> Size;
    fn image_is_in_the_window(&self) -> bool;
    fn viewer(&self) -> Option<Size>;
    fn libmpv_called_back_since_the_last_render(&self) -> bool;
    fn news_of_libmpv(&mut self) -> u64;
    fn resize(&mut self, current: &Proof, to: Size) -> Resized;
    fn let_libmpv_draw(&mut self, current: &Proof, what: Draws);
    fn put_the_image_in_the_window(&mut self, current: &Proof);
}

pub fn draw_in_order<Proof>(steps: &mut impl DrawSteps<Proof>, current: &Proof) {
    let libmpv_called_back_since_the_last_render = steps.libmpv_called_back_since_the_last_render();
    let libmpv_has_a_new_frame = a_new_frame_is_among(steps.news_of_libmpv());
    let pass = Pass::planned(
        steps.canvas(),
        steps.image_is_in_the_window(),
        steps.viewer(),
        libmpv_has_a_new_frame,
        libmpv_called_back_since_the_last_render,
    );
    if let Some(size) = pass.resize_to
        && steps.resize(current, size) == Resized::NotForWantOfRoom
    {
        return;
    }
    if let Some(what_libmpv_draws) = pass.libmpv_draws {
        steps.let_libmpv_draw(current, what_libmpv_draws);
    }
    if pass.image_goes_to_the_window {
        steps.put_the_image_in_the_window(current);
    }
}

pub trait TeardownSteps<Proof> {
    fn tell_that_the_window_closes(&mut self);
    fn take_the_image_out_of_the_window(&mut self);
    fn free_the_render_context(&mut self, current: &Proof);
    fn delete_the_canvas(&mut self, current: &Proof);
}

pub fn tear_down_in_order<Proof>(steps: &mut impl TeardownSteps<Proof>, current: &Proof) {
    steps.tell_that_the_window_closes();
    steps.take_the_image_out_of_the_window();
    steps.free_the_render_context(current);
    steps.delete_the_canvas(current);
}

#[cfg(test)]
mod tests {
    use super::{
        DrawSteps, Drawn, Draws, Pass, Resized, TeardownSteps, a_new_frame_is_among, draw_in_order,
        tear_down_in_order,
    };
    use crate::redraw::RedrawRequests;
    use rc_platform::mpv;
    use rc_platform::opengl::Size;
    use std::cell::RefCell;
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

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        AskedWhetherLibmpvCalledBack,
        AskedLibmpvForItsNews,
        Resized(Size),
        LibmpvDrew(Draws),
        ImagePutInTheWindow,
        ToldThatTheWindowCloses,
        ImageTakenOutOfTheWindow,
        RenderContextFreed,
        CanvasDeleted,
    }

    struct Recorded {
        steps: RefCell<Vec<Step>>,
        canvas: Size,
        viewer: Option<Size>,
        image_is_in_the_window: bool,
        libmpv_has_a_new_frame: bool,
        there_is_room_to_resize: bool,
    }

    impl Recorded {
        fn with_a_canvas_and_a_viewer_of(canvas: Size, viewer: Size) -> Self {
            Self {
                steps: RefCell::default(),
                canvas,
                viewer: Some(viewer),
                image_is_in_the_window: true,
                libmpv_has_a_new_frame: true,
                there_is_room_to_resize: true,
            }
        }
    }

    impl DrawSteps<()> for Recorded {
        fn canvas(&self) -> Size {
            self.canvas
        }

        fn image_is_in_the_window(&self) -> bool {
            self.image_is_in_the_window
        }

        fn viewer(&self) -> Option<Size> {
            self.viewer
        }

        fn libmpv_called_back_since_the_last_render(&self) -> bool {
            self.steps
                .borrow_mut()
                .push(Step::AskedWhetherLibmpvCalledBack);
            false
        }

        fn news_of_libmpv(&mut self) -> u64 {
            self.steps.borrow_mut().push(Step::AskedLibmpvForItsNews);
            if self.libmpv_has_a_new_frame {
                mpv::A_NEW_FRAME_WAITS
            } else {
                0
            }
        }

        fn resize(&mut self, _current: &(), to: Size) -> Resized {
            self.steps.borrow_mut().push(Step::Resized(to));
            if self.there_is_room_to_resize {
                Resized::ToTheSizeAsked
            } else {
                Resized::NotForWantOfRoom
            }
        }

        fn let_libmpv_draw(&mut self, _current: &(), what: Draws) {
            self.steps.borrow_mut().push(Step::LibmpvDrew(what));
        }

        fn put_the_image_in_the_window(&mut self, _current: &()) {
            self.steps.borrow_mut().push(Step::ImagePutInTheWindow);
        }
    }

    impl TeardownSteps<()> for Recorded {
        fn tell_that_the_window_closes(&mut self) {
            self.steps.borrow_mut().push(Step::ToldThatTheWindowCloses);
        }

        fn take_the_image_out_of_the_window(&mut self) {
            self.steps.borrow_mut().push(Step::ImageTakenOutOfTheWindow);
        }

        fn free_the_render_context(&mut self, _current: &()) {
            self.steps.borrow_mut().push(Step::RenderContextFreed);
        }

        fn delete_the_canvas(&mut self, _current: &()) {
            self.steps.borrow_mut().push(Step::CanvasDeleted);
        }
    }

    #[test]
    fn a_pass_asks_whether_libmpv_called_back_before_it_asks_libmpv_for_its_news() {
        let mut recorded = Recorded::with_a_canvas_and_a_viewer_of(size(640, 360), size(640, 360));

        draw_in_order(&mut recorded, &());

        assert_eq!(
            recorded.steps.take(),
            [
                Step::AskedWhetherLibmpvCalledBack,
                Step::AskedLibmpvForItsNews,
                Step::LibmpvDrew(Draws::ANewFrame),
            ]
        );
    }

    #[test]
    fn the_canvas_is_resized_before_libmpv_draws_and_the_image_goes_to_the_window_last() {
        let mut recorded = Recorded::with_a_canvas_and_a_viewer_of(size(640, 360), size(960, 540));

        draw_in_order(&mut recorded, &());

        assert_eq!(
            recorded.steps.take().get(2..),
            Some(
                [
                    Step::Resized(size(960, 540)),
                    Step::LibmpvDrew(Draws::ANewFrame),
                    Step::ImagePutInTheWindow,
                ]
                .as_slice()
            )
        );
    }

    #[test]
    fn a_canvas_that_cannot_be_resized_is_neither_drawn_into_nor_put_in_the_window() {
        let mut recorded = Recorded::with_a_canvas_and_a_viewer_of(size(640, 360), size(960, 540));
        recorded.there_is_room_to_resize = false;

        draw_in_order(&mut recorded, &());

        assert_eq!(
            recorded.steps.take().get(2..),
            Some([Step::Resized(size(960, 540))].as_slice())
        );
    }

    #[test]
    fn a_window_without_a_viewer_to_draw_in_is_left_alone() {
        let mut recorded = Recorded::with_a_canvas_and_a_viewer_of(size(640, 360), size(640, 360));
        recorded.viewer = None;

        draw_in_order(&mut recorded, &());

        assert_eq!(
            recorded.steps.take(),
            [
                Step::AskedWhetherLibmpvCalledBack,
                Step::AskedLibmpvForItsNews
            ]
        );
    }

    #[test]
    fn tearing_down_tells_the_window_closes_then_empties_the_window_then_frees_what_drew() {
        let mut recorded = Recorded::with_a_canvas_and_a_viewer_of(size(640, 360), size(640, 360));

        tear_down_in_order(&mut recorded, &());

        assert_eq!(
            recorded.steps.take(),
            [
                Step::ToldThatTheWindowCloses,
                Step::ImageTakenOutOfTheWindow,
                Step::RenderContextFreed,
                Step::CanvasDeleted,
            ]
        );
    }
}

use crate::ui::MainWindow;
use rc_platform::mpv::RenderContext;
use rc_platform::opengl::{Canvas, ContextSlintMadeCurrent, DrawnWithTheWindow, Size, Worked};
use rc_player::meaning;
use rc_player::picture::{
    DrawSteps, Drawn, Draws, Error, Resized, TeardownSteps, draw_in_order, tear_down_in_order,
};
use rc_player::player::Renders;
use rc_player::redraw::RedrawRequests;
use slint::{ComponentHandle, Image};
use std::mem;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};

const TOP_OF_THE_PICTURE_IN_THE_FIRST_ROW_OF_THE_TEXTURE: bool = false;
struct Drawing {
    libmpv: RenderContext,
    canvas: Canvas,
    image_is_in_the_window: bool,
    libmpv_drew_in_this_pass: bool,
}

pub struct Picture {
    player_once_started: Arc<OnceLock<Renders>>,
    window: slint::Weak<MainWindow>,
    redraws: Arc<RedrawRequests>,
    tell_whether_it_can_be_drawn: SyncSender<Result<(), Error>>,
    drawn: Rc<Drawn>,
    tell_that_the_window_closes: Box<dyn Fn()>,
    drawing: Option<Drawing>,
}

impl Picture {
    pub fn in_the_viewer_of(
        window: &MainWindow,
        player_once_started: Arc<OnceLock<Renders>>,
        drawn: Rc<Drawn>,
        tell_that_the_window_closes: impl Fn() + 'static,
    ) -> (Self, Receiver<Result<(), Error>>) {
        let (tell_whether_it_can_be_drawn, told) = mpsc::sync_channel(1);
        let picture = Self {
            player_once_started,
            window: window.as_weak(),
            redraws: Arc::default(),
            tell_whether_it_can_be_drawn,
            drawn,
            tell_that_the_window_closes: Box::new(tell_that_the_window_closes),
            drawing: None,
        };
        (picture, told)
    }

    fn set_up(&mut self, current: Option<&ContextSlintMadeCurrent<'_>>) {
        if current.is_none() {
            self.tell_whether_it_can_be_drawn(Err(Error::NotOpenGl));
        }
    }

    fn start_drawing_once_the_player_is_started(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        if self.drawing.is_some() {
            return;
        }
        let Some(player) = self.player_once_started.get().cloned() else {
            return;
        };
        let can_be_drawn = self.start_drawing(&player, current).map(|drawing| {
            self.drawing = Some(drawing);
            self.drawn.libmpv_got_its_render_context();
        });
        self.tell_whether_it_can_be_drawn(can_be_drawn);
    }

    fn tell_whether_it_can_be_drawn(&self, can_be_drawn: Result<(), Error>) {
        if let Err(TrySendError::Full(told_to_nobody) | TrySendError::Disconnected(told_to_nobody)) =
            self.tell_whether_it_can_be_drawn.try_send(can_be_drawn)
            && let Err(undrawable) = told_to_nobody
        {
            eprintln!("also failed: {undrawable}");
        }
    }

    fn start_drawing(
        &self,
        player: &Renders,
        current: &ContextSlintMadeCurrent<'_>,
    ) -> Result<Drawing, Error> {
        let canvas = Canvas::create(current, Size::SMALLEST)?;
        let made = player.context_made_while_slints_context_is_current(&canvas, current);
        tell_of_opengl_errors(&self.drawn, &made, "made its render context");
        let mut libmpv = match made.returned {
            Ok(libmpv) => libmpv,
            Err(unmade) => {
                canvas.delete_once_its_image_is_out_of_the_window(current);
                return Err(Error::NoRenderContext(unmade));
            }
        };
        libmpv.call_back(asking_for_a_redraw_and_calling_nothing_of_libmpv(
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
        let mut this_pass = ThisPass {
            drawing,
            window: &window,
            redraws: &self.redraws,
            drawn: &self.drawn,
        };
        draw_in_order(&mut this_pass, current);
    }

    fn report_the_swap(&mut self) {
        if let Some(drawing) = &mut self.drawing
            && mem::take(&mut drawing.libmpv_drew_in_this_pass)
        {
            drawing.libmpv.report_swap();
        }
    }

    fn tear_down(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        let (libmpv, canvas) = match self.drawing.take() {
            Some(Drawing { libmpv, canvas, .. }) => (Some(libmpv), Some(canvas)),
            None => (None, None),
        };
        let mut leaving = Leaving {
            tell_that_the_window_closes: &self.tell_that_the_window_closes,
            window: self.window.upgrade(),
            libmpv,
            canvas,
            drawn: &self.drawn,
        };
        tear_down_in_order(&mut leaving, current);
    }
}

fn tell_of_opengl_errors<R>(drawn: &Drawn, worked: &Worked<R>, what_libmpv_did: &str) {
    if worked.opengl_errors_found > 0 || worked.opengl_errors_left > 0 {
        drawn.trouble(format!(
            "OpenGL had {} errors waiting before and {} after libmpv {what_libmpv_did}",
            worked.opengl_errors_found, worked.opengl_errors_left
        ));
    }
}

struct ThisPass<'a> {
    drawing: &'a mut Drawing,
    window: &'a MainWindow,
    redraws: &'a RedrawRequests,
    drawn: &'a Drawn,
}

impl DrawSteps<ContextSlintMadeCurrent<'_>> for ThisPass<'_> {
    fn canvas(&self) -> Size {
        self.drawing.canvas.size()
    }

    fn image_is_in_the_window(&self) -> bool {
        self.drawing.image_is_in_the_window
    }

    fn viewer(&self) -> Option<Size> {
        Size::new(
            self.window.get_viewer_width_in_pixels(),
            self.window.get_viewer_height_in_pixels(),
        )
    }

    fn libmpv_called_back_since_the_last_render(&self) -> bool {
        self.redraws.libmpv_called_back_since_the_last_render()
    }

    fn news_of_libmpv(&mut self) -> u64 {
        self.drawing.libmpv.update()
    }

    fn resize(&mut self, current: &ContextSlintMadeCurrent<'_>, to: Size) -> Resized {
        match self.drawing.canvas.resize(current, to) {
            Ok(()) => Resized::ToTheSizeAsked,
            Err(without_room) => {
                self.drawn.trouble(without_room.to_string());
                Resized::NotForWantOfRoom
            }
        }
    }

    fn let_libmpv_draw(&mut self, current: &ContextSlintMadeCurrent<'_>, what: Draws) {
        let rendered = self
            .drawing
            .canvas
            .while_opengl_is_as_libmpv_expects(current, |target| {
                self.redraws.a_render_begins();
                self.drawing
                    .libmpv
                    .render(&target, TOP_OF_THE_PICTURE_IN_THE_FIRST_ROW_OF_THE_TEXTURE)
            });
        self.drawing.libmpv_drew_in_this_pass = true;
        self.drawn
            .opengl_had_errors_after_rendering(rendered.opengl_errors_left);
        if rendered.opengl_errors_found > 0 {
            self.drawn.trouble(format!(
                "OpenGL had {} errors waiting before libmpv rendered",
                rendered.opengl_errors_found
            ));
        }
        match rendered.returned {
            Ok(()) => self.drawn.libmpv_rendered(what),
            Err(unrendered) => self
                .drawn
                .trouble(format!("libmpv did not render: {}", meaning(&unrendered))),
        }
    }

    fn put_the_image_in_the_window(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        self.window.set_frame(self.drawing.canvas.image(current));
        self.drawing.image_is_in_the_window = true;
    }
}

struct Leaving<'a> {
    tell_that_the_window_closes: &'a dyn Fn(),
    window: Option<MainWindow>,
    libmpv: Option<RenderContext>,
    canvas: Option<Canvas>,
    drawn: &'a Drawn,
}

impl TeardownSteps<ContextSlintMadeCurrent<'_>> for Leaving<'_> {
    fn tell_that_the_window_closes(&mut self) {
        (self.tell_that_the_window_closes)();
    }

    fn take_the_image_out_of_the_window(&mut self) {
        if let Some(window) = &self.window {
            window.set_frame(Image::default());
        }
    }

    fn free_the_render_context(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        let (Some(libmpv), Some(canvas)) = (self.libmpv.take(), &self.canvas) else {
            return;
        };
        let freed = canvas.while_opengl_is_as_libmpv_expects(current, move |_target| {
            libmpv.free_while_the_windows_context_is_current();
        });
        self.drawn.libmpv_lost_its_render_context();
        tell_of_opengl_errors(self.drawn, &freed, "freed its render context");
    }

    fn delete_the_canvas(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        if let Some(canvas) = self.canvas.take() {
            canvas.delete_once_its_image_is_out_of_the_window(current);
        }
    }
}

impl DrawnWithTheWindow for Picture {
    fn rendering_was_set_up(&mut self, current: Option<&ContextSlintMadeCurrent<'_>>) {
        self.set_up(current);
    }

    fn the_window_is_about_to_be_drawn(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        self.start_drawing_once_the_player_is_started(current);
        self.draw(current);
    }

    fn the_window_was_drawn(&mut self) {
        self.report_the_swap();
    }

    fn rendering_is_torn_down(&mut self, current: &ContextSlintMadeCurrent<'_>) {
        self.tear_down(current);
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        if self.drawing.is_some() {
            eprintln!(
                "the window went without tearing its rendering down, so libmpv's render context \
                 is left unfreed and calls nothing back"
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

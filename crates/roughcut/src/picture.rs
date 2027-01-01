use crate::ui::MainWindow;
use libmpv2::render::{FBO, RenderContext};
use rc_platform::opengl::{Canvas, ContextSlintMadeCurrent, Size, Worked};
use rc_player::meaning;
use rc_player::picture::{Drawn, Error, Pass, a_new_frame_is_among};
use rc_player::player::Renders;
use rc_player::redraw::RedrawRequests;
use slint::{ComponentHandle, GraphicsAPI, Image, RenderingState};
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
                    meaning(&untold)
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
                Err(unrendered) => self
                    .drawn
                    .trouble(format!("libmpv did not render: {}", meaning(&unrendered))),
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

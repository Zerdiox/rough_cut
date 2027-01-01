use glow::HasContext;
use slint::{
    BorrowedOpenGLTextureBuilder, BorrowedOpenGLTextureOrigin, GraphicsAPI, Image, RenderingState,
    SetRenderingNotifierError, Window,
};
use std::ffi::{CStr, c_void};
use std::marker::PhantomData;
use std::num::NonZeroU32;

const OLDEST_MAJOR_VERSION_WITH_ALL_THAT_IS_USED: u32 = 3;
const MOST_ERRORS_READ_AT_ONCE: u32 = 64;
const FIRST_LEVEL: i32 = 0;
const NO_BORDER: i32 = 0;
const SWITCHES_LIBMPV_EXPECTS_OFF: [u32; 6] = [
    glow::BLEND,
    glow::CULL_FACE,
    glow::DEPTH_TEST,
    glow::DITHER,
    glow::SCISSOR_TEST,
    glow::STENCIL_TEST,
];
const UNPACKING_AS_OPENGL_STARTS_WITH: [(OneInteger, u32, i32); 4] = [
    (OneInteger::UnpackAlignment, glow::UNPACK_ALIGNMENT, 4),
    (OneInteger::UnpackRowLength, glow::UNPACK_ROW_LENGTH, 0),
    (OneInteger::UnpackSkipRows, glow::UNPACK_SKIP_ROWS, 0),
    (OneInteger::UnpackSkipPixels, glow::UNPACK_SKIP_PIXELS, 0),
];

pub(super) type AddressOf<'a> = &'a dyn Fn(&CStr) -> *const c_void;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(
        "the window draws with OpenGL {major}.{minor}, older than the \
         {OLDEST_MAJOR_VERSION_WITH_ALL_THAT_IS_USED}.0 the picture needs"
    )]
    ContextTooOld { major: u32, minor: u32 },
    #[error("OpenGL made no texture for the picture: {0}")]
    NoTexture(String),
    #[error("OpenGL made no framebuffer for the picture: {0}")]
    NoFramebuffer(String),
    #[error(
        "OpenGL cannot draw into a picture of {width} by {height} pixels: framebuffer status \
         {status:#06x}"
    )]
    FramebufferIncomplete {
        width: i32,
        height: i32,
        status: u32,
    },
}

pub trait DrawnWithTheWindow {
    fn rendering_was_set_up(&mut self, current: Option<&ContextSlintMadeCurrent<'_>>);
    fn the_window_is_about_to_be_drawn(&mut self, current: &ContextSlintMadeCurrent<'_>);
    fn the_window_was_drawn(&mut self, current: &ContextSlintMadeCurrent<'_>);
    fn rendering_is_torn_down(&mut self, current: &ContextSlintMadeCurrent<'_>);
}

pub fn draw_with_the_window(
    window: &Window,
    mut drawn: impl DrawnWithTheWindow + 'static,
) -> Result<(), SetRenderingNotifierError> {
    window.set_rendering_notifier(move |state, graphics| {
        let current = ContextSlintMadeCurrent::for_this_call_of_the_rendering_notifier(graphics);
        match (state, current) {
            (RenderingState::RenderingSetup, current) => {
                drawn.rendering_was_set_up(current.as_ref());
            }
            (RenderingState::BeforeRendering, Some(current)) => {
                drawn.the_window_is_about_to_be_drawn(&current);
            }
            (RenderingState::AfterRendering, Some(current)) => {
                drawn.the_window_was_drawn(&current);
            }
            (RenderingState::RenderingTeardown, Some(current)) => {
                drawn.rendering_is_torn_down(&current);
            }
            _ => {}
        }
    })
}

pub struct ContextSlintMadeCurrent<'a> {
    address_of: AddressOf<'a>,
}

impl<'a> ContextSlintMadeCurrent<'a> {
    fn for_this_call_of_the_rendering_notifier(graphics: &GraphicsAPI<'a>) -> Option<Self> {
        match graphics {
            GraphicsAPI::NativeOpenGL { get_proc_address } => Some(Self {
                address_of: *get_proc_address,
            }),
            _ => None,
        }
    }

    pub(super) fn address_of(&self) -> &AddressOf<'a> {
        &self.address_of
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    width: i32,
    height: i32,
}

impl Size {
    pub const SMALLEST: Self = Self {
        width: 1,
        height: 1,
    };

    pub fn new(width: i32, height: i32) -> Option<Self> {
        (width > 0 && height > 0).then_some(Self { width, height })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub(crate) framebuffer: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worked<R> {
    pub returned: R,
    pub opengl_errors_found: u32,
    pub opengl_errors_left: u32,
}

pub struct Canvas {
    functions: Functions,
    framebuffer: glow::NativeFramebuffer,
    texture: glow::NativeTexture,
    size: Size,
}

impl Canvas {
    pub fn create(current: &ContextSlintMadeCurrent<'_>, size: Size) -> Result<Self, Error> {
        let functions = Functions::of(current)?;
        let texture = functions.new_texture().map_err(Error::NoTexture)?;
        let framebuffer = match functions.new_framebuffer() {
            Ok(framebuffer) => framebuffer,
            Err(unmade) => {
                functions.delete_texture(texture);
                return Err(Error::NoFramebuffer(unmade));
            }
        };
        let canvas = Self {
            functions,
            framebuffer,
            texture,
            size,
        };
        match canvas.with_slints_state_put_aside(|| canvas.make_room_for(size)) {
            Ok(()) => Ok(canvas),
            Err(no_room) => {
                canvas.delete_before_any_image_of_it_was_handed_out(current);
                Err(no_room)
            }
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn resize(
        &mut self,
        _current: &ContextSlintMadeCurrent<'_>,
        size: Size,
    ) -> Result<(), Error> {
        self.with_slints_state_put_aside(|| self.make_room_for(size))?;
        self.size = size;
        Ok(())
    }

    pub fn while_opengl_is_as_libmpv_expects<R>(
        &self,
        _current: &ContextSlintMadeCurrent<'_>,
        work_of_libmpv: impl FnOnce(Target) -> R,
    ) -> Worked<R> {
        let target = Target {
            framebuffer: self.framebuffer.0.get().cast_signed(),
            width: self.size.width,
            height: self.size.height,
        };
        self.with_slints_state_put_aside(|| {
            let opengl_errors_found = self.functions.errors_waiting();
            let returned = work_of_libmpv(target);
            Worked {
                returned,
                opengl_errors_found,
                opengl_errors_left: self.functions.errors_waiting(),
            }
        })
    }

    pub fn image(&self, _current: &ContextSlintMadeCurrent<'_>) -> Image {
        let size = [
            self.size.width.unsigned_abs(),
            self.size.height.unsigned_abs(),
        ]
        .into();
        unsafe { BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(self.texture.0, size) }
            .origin(BorrowedOpenGLTextureOrigin::TopLeft)
            .build()
    }

    fn delete_before_any_image_of_it_was_handed_out(self, _current: &ContextSlintMadeCurrent<'_>) {
        self.functions.delete_framebuffer(self.framebuffer);
        self.functions.delete_texture(self.texture);
    }

    fn with_slints_state_put_aside<R>(&self, work: impl FnOnce() -> R) -> R {
        let slints = self.functions.state();
        self.functions.put_in_the_state_libmpv_expects();
        let worked = work();
        self.functions.put_back(&slints);
        worked
    }

    fn make_room_for(&self, size: Size) -> Result<(), Error> {
        let functions = &self.functions;
        functions.bind_texture(Some(self.texture));
        functions.give_the_bound_texture_room_for(size);
        functions.keep_the_bound_texture_smooth_and_inside_its_edges();
        functions.bind_texture(None);
        functions.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
        functions.draw_into_texture_through_the_bound_framebuffer(self.texture);
        let status = functions.status_of_the_bound_framebuffer();
        functions.bind_framebuffer(glow::FRAMEBUFFER, None);
        if status == glow::FRAMEBUFFER_COMPLETE {
            Ok(())
        } else {
            Err(Error::FramebufferIncomplete {
                width: size.width,
                height: size.height,
                status,
            })
        }
    }
}

#[derive(Clone, Copy)]
enum OneInteger {
    DrawFramebuffer,
    ReadFramebuffer,
    Program,
    VertexArray,
    ArrayBuffer,
    PixelUnpackBuffer,
    ActiveTextureUnit,
    TextureOfTheActiveUnit,
    UnpackAlignment,
    UnpackRowLength,
    UnpackSkipRows,
    UnpackSkipPixels,
}

impl OneInteger {
    const fn asked_of_opengl_as(self) -> u32 {
        match self {
            Self::DrawFramebuffer => glow::DRAW_FRAMEBUFFER_BINDING,
            Self::ReadFramebuffer => glow::READ_FRAMEBUFFER_BINDING,
            Self::Program => glow::CURRENT_PROGRAM,
            Self::VertexArray => glow::VERTEX_ARRAY_BINDING,
            Self::ArrayBuffer => glow::ARRAY_BUFFER_BINDING,
            Self::PixelUnpackBuffer => glow::PIXEL_UNPACK_BUFFER_BINDING,
            Self::ActiveTextureUnit => glow::ACTIVE_TEXTURE,
            Self::TextureOfTheActiveUnit => glow::TEXTURE_BINDING_2D,
            Self::UnpackAlignment => glow::UNPACK_ALIGNMENT,
            Self::UnpackRowLength => glow::UNPACK_ROW_LENGTH,
            Self::UnpackSkipRows => glow::UNPACK_SKIP_ROWS,
            Self::UnpackSkipPixels => glow::UNPACK_SKIP_PIXELS,
        }
    }
}

struct State {
    draw_framebuffer: Option<NonZeroU32>,
    read_framebuffer: Option<NonZeroU32>,
    viewport: [i32; 4],
    program: Option<NonZeroU32>,
    vertex_array: Option<NonZeroU32>,
    array_buffer: Option<NonZeroU32>,
    pixel_unpack_buffer: Option<NonZeroU32>,
    active_texture_unit: u32,
    texture_of_the_first_unit: Option<NonZeroU32>,
    unpacking: [i32; 4],
    switches: [bool; 6],
}

struct Functions {
    of_the_context_current_when_loaded: glow::Context,
    stay_on_the_thread_of_that_context: PhantomData<*const ()>,
}

impl Functions {
    fn of(current: &ContextSlintMadeCurrent<'_>) -> Result<Self, Error> {
        let address_of = current.address_of();
        let loaded = unsafe { glow::Context::from_loader_function_cstr(|name| address_of(name)) };
        let version = loaded.version();
        if version.major < OLDEST_MAJOR_VERSION_WITH_ALL_THAT_IS_USED {
            return Err(Error::ContextTooOld {
                major: version.major,
                minor: version.minor,
            });
        }
        Ok(Self {
            of_the_context_current_when_loaded: loaded,
            stay_on_the_thread_of_that_context: PhantomData,
        })
    }

    fn state(&self) -> State {
        let active_texture_unit = self.active_texture_unit();
        self.make_texture_unit_active(glow::TEXTURE0);
        let state = State {
            draw_framebuffer: self.name_bound(OneInteger::DrawFramebuffer),
            read_framebuffer: self.name_bound(OneInteger::ReadFramebuffer),
            viewport: self.viewport(),
            program: self.name_bound(OneInteger::Program),
            vertex_array: self.name_bound(OneInteger::VertexArray),
            array_buffer: self.name_bound(OneInteger::ArrayBuffer),
            pixel_unpack_buffer: self.name_bound(OneInteger::PixelUnpackBuffer),
            active_texture_unit,
            texture_of_the_first_unit: self.name_bound(OneInteger::TextureOfTheActiveUnit),
            unpacking: UNPACKING_AS_OPENGL_STARTS_WITH.map(|(what, _, _)| self.integer(what)),
            switches: SWITCHES_LIBMPV_EXPECTS_OFF.map(|switch| self.is_on(switch)),
        };
        self.make_texture_unit_active(active_texture_unit);
        state
    }

    fn put_in_the_state_libmpv_expects(&self) {
        for switch in SWITCHES_LIBMPV_EXPECTS_OFF {
            self.switch_off(switch);
        }
        for (_, what, at_the_start) in UNPACKING_AS_OPENGL_STARTS_WITH {
            self.unpack_with(what, at_the_start);
        }
        self.use_program(None);
        self.bind_vertex_array(None);
        self.bind_buffer(glow::ARRAY_BUFFER, None);
        self.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
        self.make_texture_unit_active(glow::TEXTURE0);
        self.bind_texture(None);
    }

    fn put_back(&self, slints: &State) {
        self.bind_framebuffer(
            glow::DRAW_FRAMEBUFFER,
            slints.draw_framebuffer.map(glow::NativeFramebuffer),
        );
        self.bind_framebuffer(
            glow::READ_FRAMEBUFFER,
            slints.read_framebuffer.map(glow::NativeFramebuffer),
        );
        self.set_viewport(slints.viewport);
        self.use_program(slints.program.map(glow::NativeProgram));
        self.bind_vertex_array(slints.vertex_array.map(glow::NativeVertexArray));
        self.bind_buffer(
            glow::ARRAY_BUFFER,
            slints.array_buffer.map(glow::NativeBuffer),
        );
        self.bind_buffer(
            glow::PIXEL_UNPACK_BUFFER,
            slints.pixel_unpack_buffer.map(glow::NativeBuffer),
        );
        self.make_texture_unit_active(glow::TEXTURE0);
        self.bind_texture(slints.texture_of_the_first_unit.map(glow::NativeTexture));
        self.make_texture_unit_active(slints.active_texture_unit);
        for ((_, what, _), slints_value) in UNPACKING_AS_OPENGL_STARTS_WITH
            .into_iter()
            .zip(slints.unpacking)
        {
            self.unpack_with(what, slints_value);
        }
        for (switch, was_on) in SWITCHES_LIBMPV_EXPECTS_OFF.into_iter().zip(slints.switches) {
            if was_on {
                self.switch_on(switch);
            } else {
                self.switch_off(switch);
            }
        }
    }

    fn errors_waiting(&self) -> u32 {
        let mut errors = 0;
        while errors < MOST_ERRORS_READ_AT_ONCE && self.oldest_error() != glow::NO_ERROR {
            errors += 1;
        }
        errors
    }

    fn name_bound(&self, binding: OneInteger) -> Option<NonZeroU32> {
        NonZeroU32::new(self.integer(binding).cast_unsigned())
    }

    fn active_texture_unit(&self) -> u32 {
        self.integer(OneInteger::ActiveTextureUnit).cast_unsigned()
    }

    fn integer(&self, what: OneInteger) -> i32 {
        unsafe {
            self.of_the_context_current_when_loaded
                .get_parameter_i32(what.asked_of_opengl_as())
        }
    }

    fn viewport(&self) -> [i32; 4] {
        let mut viewport = [0; 4];
        unsafe {
            self.of_the_context_current_when_loaded
                .get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
        }
        viewport
    }

    fn set_viewport(&self, [x, y, width, height]: [i32; 4]) {
        unsafe {
            self.of_the_context_current_when_loaded
                .viewport(x, y, width, height);
        }
    }

    fn is_on(&self, switch: u32) -> bool {
        unsafe { self.of_the_context_current_when_loaded.is_enabled(switch) }
    }

    fn switch_on(&self, switch: u32) {
        unsafe { self.of_the_context_current_when_loaded.enable(switch) }
    }

    fn switch_off(&self, switch: u32) {
        unsafe { self.of_the_context_current_when_loaded.disable(switch) }
    }

    fn unpack_with(&self, what: u32, value: i32) {
        unsafe {
            self.of_the_context_current_when_loaded
                .pixel_store_i32(what, value);
        }
    }

    fn use_program(&self, program: Option<glow::NativeProgram>) {
        unsafe { self.of_the_context_current_when_loaded.use_program(program) }
    }

    fn bind_vertex_array(&self, vertex_array: Option<glow::NativeVertexArray>) {
        unsafe {
            self.of_the_context_current_when_loaded
                .bind_vertex_array(vertex_array);
        }
    }

    fn bind_buffer(&self, target: u32, buffer: Option<glow::NativeBuffer>) {
        unsafe {
            self.of_the_context_current_when_loaded
                .bind_buffer(target, buffer);
        }
    }

    fn make_texture_unit_active(&self, unit: u32) {
        unsafe { self.of_the_context_current_when_loaded.active_texture(unit) }
    }

    fn bind_texture(&self, texture: Option<glow::NativeTexture>) {
        unsafe {
            self.of_the_context_current_when_loaded
                .bind_texture(glow::TEXTURE_2D, texture);
        }
    }

    fn bind_framebuffer(&self, target: u32, framebuffer: Option<glow::NativeFramebuffer>) {
        unsafe {
            self.of_the_context_current_when_loaded
                .bind_framebuffer(target, framebuffer);
        }
    }

    fn oldest_error(&self) -> u32 {
        unsafe { self.of_the_context_current_when_loaded.get_error() }
    }

    fn new_texture(&self) -> Result<glow::NativeTexture, String> {
        unsafe { self.of_the_context_current_when_loaded.create_texture() }
    }

    fn new_framebuffer(&self) -> Result<glow::NativeFramebuffer, String> {
        unsafe { self.of_the_context_current_when_loaded.create_framebuffer() }
    }

    fn give_the_bound_texture_room_for(&self, size: Size) {
        unsafe {
            self.of_the_context_current_when_loaded.tex_image_2d(
                glow::TEXTURE_2D,
                FIRST_LEVEL,
                glow::RGBA8.cast_signed(),
                size.width,
                size.height,
                NO_BORDER,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
        }
    }

    fn keep_the_bound_texture_smooth_and_inside_its_edges(&self) {
        for (what, how) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            unsafe {
                self.of_the_context_current_when_loaded.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    what,
                    how.cast_signed(),
                );
            }
        }
    }

    fn draw_into_texture_through_the_bound_framebuffer(&self, texture: glow::NativeTexture) {
        unsafe {
            self.of_the_context_current_when_loaded
                .framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(texture),
                    FIRST_LEVEL,
                );
        }
    }

    fn status_of_the_bound_framebuffer(&self) -> u32 {
        unsafe {
            self.of_the_context_current_when_loaded
                .check_framebuffer_status(glow::FRAMEBUFFER)
        }
    }

    fn delete_texture(&self, texture: glow::NativeTexture) {
        unsafe {
            self.of_the_context_current_when_loaded
                .delete_texture(texture);
        }
    }

    fn delete_framebuffer(&self, framebuffer: glow::NativeFramebuffer) {
        unsafe {
            self.of_the_context_current_when_loaded
                .delete_framebuffer(framebuffer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Size;

    #[test]
    fn a_picture_has_at_least_one_pixel_each_way() {
        assert!(Size::new(1, 1).is_some());
        assert_eq!(Size::new(1, 1), Some(Size::SMALLEST));
        assert!(Size::new(1920, 1080).is_some());
        assert_eq!(Size::new(0, 1080), None);
        assert_eq!(Size::new(1920, 0), None);
        assert_eq!(Size::new(-1, 1080), None);
        assert_eq!(Size::new(1920, -1), None);
    }
}

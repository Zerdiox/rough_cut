use crate::opengl::{AddressOf, Canvas, ContextSlintMadeCurrent, Target, Worked};
use libmpv2_sys as sys;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::time::Duration;

pub const PINNED_VERSION: &str = "mpv v0.42.0-269-gafd386480";

const VERSION_PROPERTY: &str = "mpv-version";
const TOLD_WITHOUT_A_NUMBER_OF_OUR_OWN: u64 = 0;
const FRAMEBUFFER_FORMAT_LEFT_TO_LIBMPV: c_int = 0;
const WITHOUT_AN_END: f64 = -1.0;

pub mod code {
    use libmpv2_sys as sys;

    pub const EVENT_QUEUE_FULL: i32 = sys::mpv_error_MPV_ERROR_EVENT_QUEUE_FULL;
    pub const OPTION_NOT_FOUND: i32 = sys::mpv_error_MPV_ERROR_OPTION_NOT_FOUND;
    pub const OPTION_FORMAT: i32 = sys::mpv_error_MPV_ERROR_OPTION_FORMAT;
    pub const OPTION_ERROR: i32 = sys::mpv_error_MPV_ERROR_OPTION_ERROR;
    pub const PROPERTY_NOT_FOUND: i32 = sys::mpv_error_MPV_ERROR_PROPERTY_NOT_FOUND;
    pub const PROPERTY_UNAVAILABLE: i32 = sys::mpv_error_MPV_ERROR_PROPERTY_UNAVAILABLE;
    pub const PROPERTY_ERROR: i32 = sys::mpv_error_MPV_ERROR_PROPERTY_ERROR;
    pub const COMMAND: i32 = sys::mpv_error_MPV_ERROR_COMMAND;
    pub const LOADING_FAILED: i32 = sys::mpv_error_MPV_ERROR_LOADING_FAILED;
    pub const AO_INIT_FAILED: i32 = sys::mpv_error_MPV_ERROR_AO_INIT_FAILED;
    pub const VO_INIT_FAILED: i32 = sys::mpv_error_MPV_ERROR_VO_INIT_FAILED;
    pub const NOTHING_TO_PLAY: i32 = sys::mpv_error_MPV_ERROR_NOTHING_TO_PLAY;
    pub const UNKNOWN_FORMAT: i32 = sys::mpv_error_MPV_ERROR_UNKNOWN_FORMAT;
    pub const GENERIC: i32 = sys::mpv_error_MPV_ERROR_GENERIC;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("libmpv error {0}")]
    Code(i32),
    #[error("libmpv takes no text with a zero byte in it, which {0:?} has")]
    ZeroByteIn(String),
    #[error("libmpv answered in text that is not UTF-8")]
    AnswerNotUtf8,
    #[error("libmpv gave no player")]
    NoPlayer,
    #[error("libmpv gave no render context")]
    NoRenderContext,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotStarted {
    #[error(transparent)]
    Refused(#[from] Error),
    #[error(
        "the libmpv that was loaded is {found:?}, and RoughCut is built for {PINNED_VERSION:?} only"
    )]
    AnotherBuild { found: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    String,
    Int64,
    Double,
}

impl Format {
    fn of_libmpv(self) -> sys::mpv_format {
        match self {
            Self::String => sys::mpv_format_MPV_FORMAT_STRING,
            Self::Int64 => sys::mpv_format_MPV_FORMAT_INT64,
            Self::Double => sys::mpv_format_MPV_FORMAT_DOUBLE,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropertyData {
    Str(String),
    Int64(i64),
    Double(f64),
    None,
    OfAnotherKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndOfFile {
    ReachedItsEnd,
    Stopped,
    Quit,
    Failed(Error),
    Redirected,
    ForAnotherReason,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Shutdown,
    StartFile,
    FileLoaded,
    EndFile(EndOfFile),
    Seek,
    PlaybackRestart,
    PropertyChange { name: String, change: PropertyData },
    QueueOverflow,
    Other,
}

enum Owns {
    ThePlayer,
    #[cfg(any(test, feature = "test-support"))]
    AClientOf(Arc<Core>),
}

struct Core {
    handle: NonNull<sys::mpv_handle>,
    owns: Owns,
}

unsafe impl Send for Core {}
unsafe impl Sync for Core {}

impl Drop for Core {
    fn drop(&mut self) {
        match &self.owns {
            Owns::ThePlayer => unsafe { sys::mpv_terminate_destroy(self.handle.as_ptr()) },
            #[cfg(any(test, feature = "test-support"))]
            Owns::AClientOf(_player_kept_until_this_client_is_gone) => unsafe {
                sys::mpv_destroy(self.handle.as_ptr());
            },
        }
    }
}

fn done(code: c_int) -> Result<(), Error> {
    if code < 0 {
        Err(Error::Code(code))
    } else {
        Ok(())
    }
}

fn for_libmpv(text: &str) -> Result<CString, Error> {
    CString::new(text).map_err(|_| Error::ZeroByteIn(text.to_owned()))
}

pub struct Starting(Core);

impl Starting {
    pub fn new() -> Result<Self, Error> {
        let handle = unsafe { sys::mpv_create() };
        let handle = NonNull::new(handle).ok_or(Error::NoPlayer)?;
        Ok(Self(Core {
            handle,
            owns: Owns::ThePlayer,
        }))
    }

    pub fn set_option(&self, name: &str, value: &str) -> Result<(), Error> {
        let name = for_libmpv(name)?;
        let value = for_libmpv(value)?;
        done(unsafe {
            sys::mpv_set_option_string(self.0.handle.as_ptr(), name.as_ptr(), value.as_ptr())
        })
    }

    pub fn started_whatever_build_it_is(self) -> Result<(Commands, Events), Error> {
        done(unsafe { sys::mpv_initialize(self.0.handle.as_ptr()) })?;
        let core = Arc::new(self.0);
        Ok((
            Commands {
                core: Arc::clone(&core),
            },
            Events { core },
        ))
    }

    pub fn started(self) -> Result<(Commands, Events), NotStarted> {
        let (commands, events) = self.started_whatever_build_it_is()?;
        refuse_any_build_but_the_pinned_one(commands.text_of(VERSION_PROPERTY)?)?;
        Ok((commands, events))
    }
}

fn refuse_any_build_but_the_pinned_one(found: String) -> Result<(), NotStarted> {
    if found == PINNED_VERSION {
        Ok(())
    } else {
        Err(NotStarted::AnotherBuild { found })
    }
}

#[derive(Clone)]
pub struct Commands {
    core: Arc<Core>,
}

impl Commands {
    pub(crate) fn handle(&self) -> *mut sys::mpv_handle {
        self.core.handle.as_ptr()
    }

    pub fn version(&self) -> Result<String, Error> {
        self.text_of(VERSION_PROPERTY)
    }

    pub fn command(&self, name: &str, arguments: &[&str]) -> Result<(), Error> {
        let words: Vec<CString> = [name]
            .iter()
            .chain(arguments)
            .map(|word| for_libmpv(word))
            .collect::<Result<_, _>>()?;
        let mut ended_by_null: Vec<*const c_char> = words
            .iter()
            .map(|word| word.as_ptr())
            .chain([ptr::null()])
            .collect();
        done(unsafe { sys::mpv_command(self.handle(), ended_by_null.as_mut_ptr()) })
    }

    pub fn set_text(&self, property: &str, value: &str) -> Result<(), Error> {
        let property = for_libmpv(property)?;
        let value = for_libmpv(value)?;
        done(unsafe {
            sys::mpv_set_property_string(self.handle(), property.as_ptr(), value.as_ptr())
        })
    }

    pub fn set_whole_number(&self, property: &str, mut value: i64) -> Result<(), Error> {
        let property = for_libmpv(property)?;
        done(unsafe {
            sys::mpv_set_property(
                self.handle(),
                property.as_ptr(),
                sys::mpv_format_MPV_FORMAT_INT64,
                (&raw mut value).cast(),
            )
        })
    }

    pub fn text_of(&self, property: &str) -> Result<String, Error> {
        let property = for_libmpv(property)?;
        let mut answer: *mut c_char = ptr::null_mut();
        done(unsafe {
            sys::mpv_get_property(
                self.handle(),
                property.as_ptr(),
                sys::mpv_format_MPV_FORMAT_STRING,
                (&raw mut answer).cast(),
            )
        })?;
        if answer.is_null() {
            return Err(Error::AnswerNotUtf8);
        }
        let text = unsafe { CStr::from_ptr(answer) }
            .to_str()
            .map(str::to_owned);
        unsafe { sys::mpv_free(answer.cast()) };
        text.map_err(|_| Error::AnswerNotUtf8)
    }

    pub fn number_of(&self, property: &str) -> Result<f64, Error> {
        let property = for_libmpv(property)?;
        let mut answer = 0.0_f64;
        done(unsafe {
            sys::mpv_get_property(
                self.handle(),
                property.as_ptr(),
                sys::mpv_format_MPV_FORMAT_DOUBLE,
                (&raw mut answer).cast(),
            )
        })?;
        Ok(answer)
    }

    pub fn observe(&self, property: &str, told_as: Format) -> Result<(), Error> {
        let property = for_libmpv(property)?;
        done(unsafe {
            sys::mpv_observe_property(
                self.handle(),
                TOLD_WITHOUT_A_NUMBER_OF_OUR_OWN,
                property.as_ptr(),
                told_as.of_libmpv(),
            )
        })
    }

    pub fn end_the_wait_for_events(&self) {
        unsafe { sys::mpv_wakeup(self.handle()) }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn another_client(&self) -> Result<(Commands, Events), Error> {
        let handle = unsafe { sys::mpv_create_client(self.handle(), ptr::null()) };
        let handle = NonNull::new(handle).ok_or(Error::NoPlayer)?;
        let core = Arc::new(Core {
            handle,
            owns: Owns::AClientOf(Arc::clone(&self.core)),
        });
        Ok((
            Commands {
                core: Arc::clone(&core),
            },
            Events { core },
        ))
    }
}

pub struct Events {
    core: Arc<Core>,
}

impl Events {
    pub fn wait(&mut self, at_most: Duration) -> Option<Result<Event, Error>> {
        self.wait_for_seconds(at_most.as_secs_f64())
    }

    pub fn wait_until_one_comes_or_the_wait_is_ended(&mut self) -> Option<Result<Event, Error>> {
        self.wait_for_seconds(WITHOUT_AN_END)
    }

    fn wait_for_seconds(&mut self, at_most: f64) -> Option<Result<Event, Error>> {
        let event = unsafe { sys::mpv_wait_event(self.core.handle.as_ptr(), at_most) };
        let event = unsafe { event.as_ref() }?;
        read(event)
    }
}

fn read(event: &sys::mpv_event) -> Option<Result<Event, Error>> {
    if event.event_id == sys::mpv_event_id_MPV_EVENT_NONE {
        return None;
    }
    if event.error < 0 {
        return Some(Err(Error::Code(event.error)));
    }
    Some(match event.event_id {
        sys::mpv_event_id_MPV_EVENT_SHUTDOWN => Ok(Event::Shutdown),
        sys::mpv_event_id_MPV_EVENT_START_FILE => Ok(Event::StartFile),
        sys::mpv_event_id_MPV_EVENT_FILE_LOADED => Ok(Event::FileLoaded),
        sys::mpv_event_id_MPV_EVENT_SEEK => Ok(Event::Seek),
        sys::mpv_event_id_MPV_EVENT_PLAYBACK_RESTART => Ok(Event::PlaybackRestart),
        sys::mpv_event_id_MPV_EVENT_QUEUE_OVERFLOW => Ok(Event::QueueOverflow),
        sys::mpv_event_id_MPV_EVENT_END_FILE => {
            let end = unsafe { event.data.cast::<sys::mpv_event_end_file>().as_ref() };
            Ok(end.map_or(Event::Other, end_of_file))
        }
        sys::mpv_event_id_MPV_EVENT_PROPERTY_CHANGE => {
            let property = unsafe { event.data.cast::<sys::mpv_event_property>().as_ref() };
            property.map_or(Ok(Event::Other), property_change)
        }
        _ => Ok(Event::Other),
    })
}

fn end_of_file(end: &sys::mpv_event_end_file) -> Event {
    if end.error < 0 {
        return Event::EndFile(EndOfFile::Failed(Error::Code(end.error)));
    }
    Event::EndFile(match end.reason {
        sys::mpv_end_file_reason_MPV_END_FILE_REASON_EOF => EndOfFile::ReachedItsEnd,
        sys::mpv_end_file_reason_MPV_END_FILE_REASON_STOP => EndOfFile::Stopped,
        sys::mpv_end_file_reason_MPV_END_FILE_REASON_QUIT => EndOfFile::Quit,
        sys::mpv_end_file_reason_MPV_END_FILE_REASON_ERROR => {
            EndOfFile::Failed(Error::Code(code::GENERIC))
        }
        sys::mpv_end_file_reason_MPV_END_FILE_REASON_REDIRECT => EndOfFile::Redirected,
        _ => EndOfFile::ForAnotherReason,
    })
}

fn property_change(property: &sys::mpv_event_property) -> Result<Event, Error> {
    if property.name.is_null() {
        return Ok(Event::Other);
    }
    let name = unsafe { CStr::from_ptr(property.name) }
        .to_str()
        .map_err(|_| Error::AnswerNotUtf8)?
        .to_owned();
    let change = if property.format == sys::mpv_format_MPV_FORMAT_NONE || property.data.is_null() {
        PropertyData::None
    } else {
        match property.format {
            sys::mpv_format_MPV_FORMAT_STRING => {
                let text = unsafe { *property.data.cast::<*const c_char>() };
                if text.is_null() {
                    PropertyData::None
                } else {
                    PropertyData::Str(
                        unsafe { CStr::from_ptr(text) }
                            .to_str()
                            .map_err(|_| Error::AnswerNotUtf8)?
                            .to_owned(),
                    )
                }
            }
            sys::mpv_format_MPV_FORMAT_INT64 => {
                PropertyData::Int64(unsafe { *property.data.cast::<i64>() })
            }
            sys::mpv_format_MPV_FORMAT_DOUBLE => {
                PropertyData::Double(unsafe { *property.data.cast::<f64>() })
            }
            _ => PropertyData::OfAnotherKind,
        }
    };
    Ok(Event::PropertyChange { name, change })
}

pub const A_NEW_FRAME_WAITS: u64 = sys::mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64;

type UpdateCallback = Box<dyn Fn() + Send + Sync>;

trait RenderCalls {
    fn call_back(&self, callback: Option<&UpdateCallback>);
    fn update(&self) -> u64;
    fn render(&self, target: &Target, top_row_first: bool) -> Result<(), Error>;
    fn report_swap(&self);
    fn free(&self);
}

struct OfLibmpv(NonNull<sys::mpv_render_context>);

unsafe extern "C" fn call_what_the_render_context_was_given(lent: *mut c_void) {
    let callback = unsafe { lent.cast::<UpdateCallback>().as_ref() };
    if let Some(callback) = callback {
        callback();
    }
}

impl RenderCalls for OfLibmpv {
    fn call_back(&self, callback: Option<&UpdateCallback>) {
        match callback {
            Some(callback) => unsafe {
                sys::mpv_render_context_set_update_callback(
                    self.0.as_ptr(),
                    Some(call_what_the_render_context_was_given),
                    ptr::from_ref(callback).cast_mut().cast(),
                );
            },
            None => unsafe {
                sys::mpv_render_context_set_update_callback(self.0.as_ptr(), None, ptr::null_mut());
            },
        }
    }

    fn update(&self) -> u64 {
        unsafe { sys::mpv_render_context_update(self.0.as_ptr()) }
    }

    fn render(&self, target: &Target, top_row_first: bool) -> Result<(), Error> {
        let mut framebuffer = sys::mpv_opengl_fbo {
            fbo: target.framebuffer,
            w: target.width,
            h: target.height,
            internal_format: FRAMEBUFFER_FORMAT_LEFT_TO_LIBMPV,
        };
        let mut flipped = c_int::from(top_row_first);
        let mut parameters = [
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&raw mut framebuffer).cast(),
            },
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_FLIP_Y,
                data: (&raw mut flipped).cast(),
            },
            sys::mpv_render_param {
                type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        done(unsafe { sys::mpv_render_context_render(self.0.as_ptr(), parameters.as_mut_ptr()) })
    }

    fn report_swap(&self) {
        unsafe { sys::mpv_render_context_report_swap(self.0.as_ptr()) }
    }

    fn free(&self) {
        unsafe { sys::mpv_render_context_free(self.0.as_ptr()) }
    }
}

struct InOrder<L: RenderCalls> {
    libmpv: L,
    called_back: Option<Box<UpdateCallback>>,
    freed: bool,
}

impl<L: RenderCalls> InOrder<L> {
    fn new(libmpv: L) -> Self {
        Self {
            libmpv,
            called_back: None,
            freed: false,
        }
    }

    fn call_back(&mut self, callback: UpdateCallback) {
        let kept_where_libmpv_finds_it = Box::new(callback);
        self.libmpv.call_back(Some(&kept_where_libmpv_finds_it));
        let no_longer_called = self.called_back.replace(kept_where_libmpv_finds_it);
        drop(no_longer_called);
    }

    fn call_nothing_back(&mut self) {
        self.libmpv.call_back(None);
        let no_longer_called = self.called_back.take();
        drop(no_longer_called);
    }

    fn free(&mut self) {
        if self.freed {
            return;
        }
        self.call_nothing_back();
        self.libmpv.free();
        self.freed = true;
    }
}

impl<L: RenderCalls> Drop for InOrder<L> {
    fn drop(&mut self) {
        if !self.freed {
            self.call_nothing_back();
        }
    }
}

pub struct RenderContext {
    in_order: InOrder<OfLibmpv>,
    player_that_may_only_go_once_this_is_freed: Option<Commands>,
}

impl Drop for RenderContext {
    fn drop(&mut self) {
        if let Some(player_of_a_render_context_never_freed) =
            self.player_that_may_only_go_once_this_is_freed.take()
        {
            mem::forget(player_of_a_render_context_never_freed);
        }
    }
}

unsafe extern "C" fn address_libmpv_asks_for_while_its_render_context_is_made(
    lent: *mut c_void,
    function: *const c_char,
) -> *mut c_void {
    let address_of = unsafe { lent.cast::<AddressOf<'_>>().as_ref() };
    let (Some(address_of), false) = (address_of, function.is_null()) else {
        return ptr::null_mut();
    };
    let function = unsafe { CStr::from_ptr(function) };
    address_of(function).cast_mut()
}

impl RenderContext {
    pub fn made_while_slints_context_is_current(
        player: &Commands,
        canvas: &Canvas,
        current: &ContextSlintMadeCurrent<'_>,
    ) -> Worked<Result<Self, Error>> {
        let lookup_alive_until_this_function_returns: &AddressOf<'_> = current.address_of();
        canvas.while_opengl_is_as_libmpv_expects(current, |_target| {
            let mut opengl = sys::mpv_opengl_init_params {
                get_proc_address: Some(address_libmpv_asks_for_while_its_render_context_is_made),
                get_proc_address_ctx: ptr::from_ref(lookup_alive_until_this_function_returns)
                    .cast_mut()
                    .cast(),
            };
            let mut parameters = [
                sys::mpv_render_param {
                    type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                    data: sys::MPV_RENDER_API_TYPE_OPENGL.as_ptr().cast_mut().cast(),
                },
                sys::mpv_render_param {
                    type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                    data: (&raw mut opengl).cast(),
                },
                sys::mpv_render_param {
                    type_: sys::mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let mut made = ptr::null_mut();
            done(unsafe {
                sys::mpv_render_context_create(
                    &raw mut made,
                    player.handle(),
                    parameters.as_mut_ptr(),
                )
            })?;
            let made = NonNull::new(made).ok_or(Error::NoRenderContext)?;
            Ok(Self {
                in_order: InOrder::new(OfLibmpv(made)),
                player_that_may_only_go_once_this_is_freed: Some(player.clone()),
            })
        })
    }

    pub fn call_back(&mut self, callback: impl Fn() + Send + Sync + 'static) {
        self.in_order.call_back(Box::new(callback));
    }

    pub fn update(&self) -> u64 {
        self.in_order.libmpv.update()
    }

    pub fn render(&self, target: &Target, top_row_first: bool) -> Result<(), Error> {
        self.in_order.libmpv.render(target, top_row_first)
    }

    pub fn report_swap(&self) {
        self.in_order.libmpv.report_swap();
    }

    pub fn free_while_the_windows_context_is_current(mut self) {
        self.in_order.free();
        drop(self.player_that_may_only_go_once_this_is_freed.take());
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Error, InOrder, NotStarted, PINNED_VERSION, RenderCalls, UpdateCallback,
        refuse_any_build_but_the_pinned_one,
    };
    use crate::opengl::Target;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Asked {
        CallBack { the_one_before_is_still_alive: bool },
        NothingCalledBack { the_one_before_is_still_alive: bool },
        Free { a_callback_is_still_alive: bool },
    }

    struct Recorded {
        calls: Rc<RefCell<Vec<Asked>>>,
        callbacks_alive: Rc<RefCell<Vec<Arc<AtomicBool>>>>,
    }

    impl Recorded {
        fn any_alive(&self) -> bool {
            self.callbacks_alive
                .borrow()
                .iter()
                .any(|alive| alive.load(Ordering::SeqCst))
        }
    }

    impl RenderCalls for Recorded {
        fn call_back(&self, callback: Option<&UpdateCallback>) {
            let the_one_before_is_still_alive = self.any_alive();
            self.calls.borrow_mut().push(match callback {
                Some(_) => Asked::CallBack {
                    the_one_before_is_still_alive,
                },
                None => Asked::NothingCalledBack {
                    the_one_before_is_still_alive,
                },
            });
        }

        fn update(&self) -> u64 {
            0
        }

        fn render(&self, _target: &Target, _top_row_first: bool) -> Result<(), Error> {
            Ok(())
        }

        fn report_swap(&self) {}

        fn free(&self) {
            self.calls.borrow_mut().push(Asked::Free {
                a_callback_is_still_alive: self.any_alive(),
            });
        }
    }

    struct AliveUntilDropped(Arc<AtomicBool>);

    impl Drop for AliveUntilDropped {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }

    struct Stage {
        calls: Rc<RefCell<Vec<Asked>>>,
        callbacks_alive: Rc<RefCell<Vec<Arc<AtomicBool>>>>,
    }

    impl Stage {
        fn new() -> (Self, InOrder<Recorded>) {
            let stage = Self {
                calls: Rc::default(),
                callbacks_alive: Rc::default(),
            };
            let recorded = Recorded {
                calls: Rc::clone(&stage.calls),
                callbacks_alive: Rc::clone(&stage.callbacks_alive),
            };
            (stage, InOrder::new(recorded))
        }

        fn a_callback() -> UpdateCallback {
            let alive = Arc::new(AtomicBool::new(true));
            let kept = AliveUntilDropped(Arc::clone(&alive));
            Box::new(move || {
                let _kept_as_long_as_the_callback = &kept;
            })
        }

        fn a_callback_whose_life_is_watched(&self) -> UpdateCallback {
            let alive = Arc::new(AtomicBool::new(true));
            self.callbacks_alive.borrow_mut().push(Arc::clone(&alive));
            let kept = AliveUntilDropped(alive);
            Box::new(move || {
                let _kept_as_long_as_the_callback = &kept;
            })
        }

        fn calls(&self) -> Vec<Asked> {
            self.calls.borrow().clone()
        }

        fn any_callback_alive(&self) -> bool {
            self.callbacks_alive
                .borrow()
                .iter()
                .any(|alive| alive.load(Ordering::SeqCst))
        }
    }

    #[test]
    fn the_pinned_build_of_libmpv_is_taken() {
        assert_eq!(
            refuse_any_build_but_the_pinned_one(PINNED_VERSION.to_owned()),
            Ok(())
        );
    }

    #[test]
    fn any_other_build_of_libmpv_is_refused_and_named() {
        let refused = refuse_any_build_but_the_pinned_one("mpv v0.41.0".to_owned());

        assert_eq!(
            refused,
            Err(NotStarted::AnotherBuild {
                found: "mpv v0.41.0".to_owned()
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "the libmpv that was loaded is \"mpv v0.41.0\", and RoughCut is built for \
             \"mpv v0.42.0-269-gafd386480\" only"
        );
    }

    #[test]
    fn the_callback_is_unset_before_it_is_freed_and_before_the_render_context_is() {
        let (stage, mut render_context) = Stage::new();
        render_context.call_back(stage.a_callback_whose_life_is_watched());

        render_context.free();

        let after_it_was_set: Vec<Asked> = stage.calls().into_iter().skip(1).collect();
        assert_eq!(
            after_it_was_set,
            [
                Asked::NothingCalledBack {
                    the_one_before_is_still_alive: true
                },
                Asked::Free {
                    a_callback_is_still_alive: false
                },
            ]
        );
        assert!(!stage.any_callback_alive());
    }

    #[test]
    fn a_callback_that_is_replaced_stays_alive_until_libmpv_has_the_new_one() {
        let (stage, mut render_context) = Stage::new();
        render_context.call_back(stage.a_callback_whose_life_is_watched());

        render_context.call_back(Stage::a_callback());

        assert_eq!(
            stage.calls().last(),
            Some(&Asked::CallBack {
                the_one_before_is_still_alive: true
            })
        );
        assert!(!stage.any_callback_alive());
    }

    #[test]
    fn a_render_context_dropped_without_being_freed_calls_nothing_back_and_is_left_alone() {
        let (stage, mut render_context) = Stage::new();
        render_context.call_back(stage.a_callback_whose_life_is_watched());

        drop(render_context);

        let after_it_was_set: Vec<Asked> = stage.calls().into_iter().skip(1).collect();
        assert_eq!(
            after_it_was_set,
            [Asked::NothingCalledBack {
                the_one_before_is_still_alive: true
            }]
        );
        assert!(!stage.any_callback_alive());
    }

    #[test]
    fn a_render_context_is_freed_once_however_often_it_is_asked() {
        let (stage, mut render_context) = Stage::new();

        render_context.free();
        render_context.free();
        drop(render_context);

        let freed = stage
            .calls()
            .into_iter()
            .filter(|call| matches!(call, Asked::Free { .. }))
            .count();
        assert_eq!(freed, 1);
    }
}

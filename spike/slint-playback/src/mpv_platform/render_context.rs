use super::opengl::{AddressOf, Canvas, ContextSlintMadeCurrent, Worked};
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};
use std::ffi::{CString, c_void};
use std::ptr;

struct AddressLookupLentUntilTheRenderContextIsMade(*const c_void);

pub fn made_while_slints_context_is_current(
    player: &'static Mpv,
    canvas: &Canvas,
    current: &ContextSlintMadeCurrent<'_>,
) -> Worked<libmpv2::Result<RenderContext<'static>>> {
    let lookup_alive_until_this_function_returns: &AddressOf<'_> = current.address_of();
    let lent = AddressLookupLentUntilTheRenderContextIsMade(
        ptr::from_ref(lookup_alive_until_this_function_returns).cast(),
    );
    canvas.while_opengl_is_as_libmpv_expects(current, |_target| {
        player.create_render_context([
            RenderParam::ApiType(RenderParamApiType::OpenGl),
            RenderParam::InitParams(OpenGLInitParams {
                get_proc_address: address_libmpv_asks_for_while_its_render_context_is_made,
                ctx: lent,
            }),
        ])
    })
}

fn address_libmpv_asks_for_while_its_render_context_is_made(
    lent: &AddressLookupLentUntilTheRenderContextIsMade,
    function: &str,
) -> *mut c_void {
    let Ok(function) = CString::new(function) else {
        return ptr::null_mut();
    };
    let address_of = unsafe { &*lent.0.cast::<AddressOf<'_>>() };
    address_of(&function).cast_mut()
}

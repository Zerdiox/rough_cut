#![expect(
    unsafe_code,
    reason = "Windows loads libmpv-2.dll from a folder of our choosing only through LoadLibraryW, a foreign function; libmpv draws through OpenGL, whose functions are foreign ones that need the window's context current, and each is called only with the proof that Slint made it current for its rendering notifier; Slint cannot check the texture it is lent; and libmpv2 takes the lookup of OpenGL functions only as a value that outlives the borrow Slint gives, so it is lent as a raw pointer for the one call that uses it"
)]

pub mod opengl;
pub mod render_context;
#[cfg(any(test, feature = "test-support"))]
pub mod screenshot;

use std::io;
use std::iter;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

const END_OF_NAME: u16 = 0;

pub fn load(library: &Path) -> io::Result<()> {
    let name: Vec<u16> = library
        .as_os_str()
        .encode_wide()
        .chain(iter::once(END_OF_NAME))
        .collect();
    let module = unsafe { LoadLibraryW(name.as_ptr()) };
    if module.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

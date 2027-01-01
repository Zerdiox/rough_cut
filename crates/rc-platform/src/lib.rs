#![expect(
    unsafe_code,
    reason = "Windows loads libmpv-2.dll from a folder of our choosing only through LoadLibraryW, a foreign function; libmpv is a C library, so each of its functions is a foreign one, called here once each behind a safe function that makes its arguments valid, and the values it answers with are read through the pointers it hands out, also the picture it gives for a screenshot; libmpv draws through OpenGL, whose functions are foreign ones that need the window's context current, and each is called only with the proof that Slint made it current for its rendering notifier; and Slint cannot check the texture it is lent"
)]

pub mod disk;
pub mod mpv;
pub mod opengl;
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

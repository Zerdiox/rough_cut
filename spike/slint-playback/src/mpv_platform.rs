pub mod opengl;
pub mod render_context;
#[cfg(test)]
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

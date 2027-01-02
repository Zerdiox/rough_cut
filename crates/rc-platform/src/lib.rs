#![expect(
    unsafe_code,
    reason = "Windows loads a DLL from a folder of our choosing, reads the free space of a disk, and ends a process without what an ordinary exit runs, only through foreign functions; libmpv is a C library, so each of its functions is a foreign one, called here behind a safe function that makes its arguments valid, and the values it answers with are read through the pointers it hands out, also the picture it gives for a screenshot; libmpv calls back two functions of ours with a pointer we lent it, which is read there; its client API may be used from any thread, which the compiler cannot know and two impls state; libmpv draws through OpenGL, whose functions are foreign ones that need the window's context current, and each is called only with the proof that Slint made it current for its rendering notifier; and Slint cannot check the texture it is lent"
)]

pub mod disk;
pub mod mpv;
pub mod opengl;
pub mod process;
#[cfg(any(test, feature = "test-support"))]
pub mod screenshot;

use std::io;
use std::iter;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use windows_sys::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

const END_OF_NAME: u16 = 0;

fn load(library: &Path, searched: u32) -> io::Result<()> {
    let name: Vec<u16> = library
        .as_os_str()
        .encode_wide()
        .chain(iter::once(END_OF_NAME))
        .collect();
    let module = unsafe { LoadLibraryExW(name.as_ptr(), ptr::null_mut(), searched) };
    if module.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(crate) fn load_with_what_it_needs_from_its_own_folder_and_windows(
    file_with_its_full_path: &Path,
) -> io::Result<()> {
    load(
        file_with_its_full_path,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
    )
}

pub fn load_from_windows_own_folder(dll: &Path) -> io::Result<()> {
    load(dll, LOAD_LIBRARY_SEARCH_SYSTEM32)
}

#[cfg(test)]
mod tests {
    use super::{
        load_from_windows_own_folder, load_with_what_it_needs_from_its_own_folder_and_windows,
    };
    use std::env;
    use std::fs;
    use std::path::Path;

    #[test]
    fn a_dll_of_windows_is_loaded_from_windows_own_folder() {
        assert!(load_from_windows_own_folder(Path::new("version.dll")).is_ok());
    }

    #[test]
    fn a_dll_outside_windows_own_folder_is_loaded_by_its_full_path_and_not_by_its_name_alone() {
        let folder = env::temp_dir().join("roughcut-a-dll-outside-windows");
        fs::create_dir_all(&folder).unwrap();
        let only_here = "roughcut-not-part-of-windows.dll";
        fs::copy(r"C:\Windows\System32\version.dll", folder.join(only_here)).unwrap();

        let by_its_name_alone = load_from_windows_own_folder(Path::new(only_here));
        let by_its_full_path =
            load_with_what_it_needs_from_its_own_folder_and_windows(&folder.join(only_here));

        assert!(by_its_name_alone.is_err());
        assert!(by_its_full_path.is_ok(), "{by_its_full_path:?}");
    }

    #[test]
    fn a_file_that_is_not_there_is_not_loaded() {
        let missing = env::temp_dir()
            .join("roughcut-no-such-folder")
            .join("libmpv-2.dll");

        assert!(load_with_what_it_needs_from_its_own_folder_and_windows(&missing).is_err());
    }
}

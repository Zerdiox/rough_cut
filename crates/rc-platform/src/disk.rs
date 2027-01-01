use std::io;
use std::iter;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

const END_OF_NAME: u16 = 0;

pub fn free_space(folder: &Path) -> io::Result<u64> {
    let name: Vec<u16> = folder
        .as_os_str()
        .encode_wide()
        .chain(iter::once(END_OF_NAME))
        .collect();
    let mut free_for_this_user = 0_u64;
    let answered = unsafe {
        GetDiskFreeSpaceExW(
            name.as_ptr(),
            &raw mut free_for_this_user,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if answered == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(free_for_this_user)
    }
}

#[cfg(test)]
mod tests {
    use super::free_space;
    use std::env;

    #[test]
    fn a_folder_that_exists_has_some_free_space_on_its_disk() {
        assert!(free_space(&env::temp_dir()).unwrap() > 0);
    }

    #[test]
    fn a_folder_that_does_not_exist_has_no_free_space_to_tell() {
        let missing = env::temp_dir().join("roughcut-a-folder-that-does-not-exist");

        assert!(free_space(&missing).is_err());
    }
}

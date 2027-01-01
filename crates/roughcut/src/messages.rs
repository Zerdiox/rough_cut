use crate::ready::Unready;
use std::path::Path;

const BYTES_IN_A_MEGABYTE: u64 = 1024 * 1024;

pub fn could_not_get_ready(unready: &Unready) -> String {
    match unready {
        Unready::TooLittleSpace { needed, free } => format!(
            "RoughCut needs {} MB of free disk space to get ready, and only {} MB are free. \
             Free up some space on this PC and start RoughCut again.",
            needed.div_ceil(BYTES_IN_A_MEGABYTE),
            free / BYTES_IN_A_MEGABYTE
        ),
        Unready::KeptFromRunning { folder, why } => format!(
            "RoughCut's video tools are being blocked, so they cannot start. They are in the \
             folder {}. Check whether your antivirus program stopped them, allow that folder \
             there, and start RoughCut again.\n\nWhat went wrong: {why}",
            folder.display()
        ),
        Unready::GraphicsComponentMissing { component } => format!(
            "RoughCut cannot show video on this PC yet, because the graphics component \
             {component} is missing. Installing or updating the driver of your graphics card \
             provides it. Do that and start RoughCut again."
        ),
        Unready::Other(what) => format!("RoughCut could not get ready: {what}"),
    }
}

pub fn could_not_be_opened(file: &Path) -> String {
    let name = file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!("{name} could not be opened. RoughCut cannot play this file.")
}

#[cfg(test)]
mod tests {
    use super::{could_not_be_opened, could_not_get_ready};
    use crate::ready::Unready;
    use std::path::{Path, PathBuf};

    const MEGABYTE: u64 = 1024 * 1024;

    #[test]
    fn too_little_disk_space_says_how_much_is_needed_and_how_much_is_free() {
        let said = could_not_get_ready(&Unready::TooLittleSpace {
            needed: 398 * MEGABYTE + 1,
            free: 120 * MEGABYTE + MEGABYTE / 2,
        });

        assert_eq!(
            said,
            "RoughCut needs 399 MB of free disk space to get ready, and only 120 MB are free. \
             Free up some space on this PC and start RoughCut again."
        );
    }

    #[test]
    fn tools_kept_from_running_name_their_folder_and_point_to_the_antivirus_program() {
        let said = could_not_get_ready(&Unready::KeptFromRunning {
            folder: PathBuf::from(r"C:\Users\Azzey\AppData\Local\RoughCut\tools\0a1b"),
            why: "ffmpeg.exe could not be started: Access is denied. (os error 5)".to_owned(),
        });

        assert_eq!(
            said,
            "RoughCut's video tools are being blocked, so they cannot start. They are in the \
             folder C:\\Users\\Azzey\\AppData\\Local\\RoughCut\\tools\\0a1b. Check whether your \
             antivirus program stopped them, allow that folder there, and start RoughCut again.\n\n\
             What went wrong: ffmpeg.exe could not be started: Access is denied. (os error 5)"
        );
    }

    #[test]
    fn a_missing_graphics_component_is_named_and_the_graphics_driver_is_what_provides_it() {
        let said = could_not_get_ready(&Unready::GraphicsComponentMissing {
            component: "vulkan-1.dll",
        });

        assert_eq!(
            said,
            "RoughCut cannot show video on this PC yet, because the graphics component \
             vulkan-1.dll is missing. Installing or updating the driver of your graphics card \
             provides it. Do that and start RoughCut again."
        );
    }

    #[test]
    fn anything_else_is_told_as_it_is() {
        let said = could_not_get_ready(&Unready::Other(
            "the built-in tools are damaged: ffmpeg.exe is cut short".to_owned(),
        ));

        assert_eq!(
            said,
            "RoughCut could not get ready: the built-in tools are damaged: ffmpeg.exe is cut \
             short"
        );
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_named_without_its_folders() {
        let said = could_not_be_opened(Path::new(r"D:\holiday\notes.txt"));

        assert_eq!(
            said,
            "notes.txt could not be opened. RoughCut cannot play this file."
        );
    }
}

#![forbid(unsafe_code)]

pub mod asked;
pub mod clips;
pub mod commands;
pub mod coordinator;
pub mod counted;
pub mod ended;
pub mod news;
pub mod options;
pub mod picture;
pub mod player;
pub mod redraw;
pub mod timing;
pub mod volume;

use libmpv2::{Mpv, mpv_error};
use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{self, Path, PathBuf};

const FOLDER_VARIABLE: &str = "ROUGHCUT_MPV";
const LIBRARY_FILE: &str = "libmpv-2.dll";
const VERSION_PROPERTY: &str = "mpv-version";
const VIDEO_OUTPUT_OPTION: &str = "vo";
const SOUND_OUTPUT_OPTION: &str = "ao";
const NO_OUTPUT: &str = "null";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Library {
    InFolder(PathBuf),
    WhereWindowsFindsIt,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "the place of {LIBRARY_FILE} in the folder {} that {FOLDER_VARIABLE} names could not be \
         worked out: {source}",
        .folder.display()
    )]
    FolderUnusable { folder: PathBuf, source: io::Error },
    #[error(
        "libmpv could not be loaded from {}, the place {FOLDER_VARIABLE} names: {source}",
        .file.display()
    )]
    NotInFolder { file: PathBuf, source: io::Error },
    #[error(
        "Windows could not find and load {LIBRARY_FILE}: {source}; set {FOLDER_VARIABLE} to the \
         folder that holds it"
    )]
    NotFoundByWindows { source: io::Error },
    #[error("libmpv did not start: {0}")]
    NotStarted(libmpv2::Error),
    #[error("libmpv did not tell its version: {0}")]
    VersionUnknown(libmpv2::Error),
    #[error("libmpv refused to start with {option}={value}: {}", meaning(.why))]
    OptionRefused {
        option: &'static str,
        value: String,
        why: libmpv2::Error,
    },
    #[error(transparent)]
    NameNotUtf8(#[from] commands::NameNotUtf8),
    #[error("libmpv did not take the request to be told when {property} changes: {}", meaning(.why))]
    NotObserved {
        property: &'static str,
        why: libmpv2::Error,
    },
    #[error(
        "libmpv did not take the request to load {}: {}",
        .recording.display(),
        meaning(.why)
    )]
    LoadNotAsked {
        recording: PathBuf,
        why: libmpv2::Error,
    },
    #[error("libmpv could not show {}: {}", .recording.display(), meaning(.why))]
    RecordingRefused {
        recording: PathBuf,
        why: libmpv2::Error,
    },
    #[error("libmpv shut down without being asked to")]
    ShutDown,
    #[error(transparent)]
    Picture(#[from] picture::Error),
}

impl Library {
    pub fn from_environment() -> Self {
        Self::found_in(env::var_os(FOLDER_VARIABLE).as_deref())
    }

    pub fn found_in(folder: Option<&OsStr>) -> Self {
        match folder.filter(|folder| !folder.is_empty()) {
            Some(folder) => Self::InFolder(PathBuf::from(folder)),
            None => Self::WhereWindowsFindsIt,
        }
    }

    fn load(&self) -> Result<(), Error> {
        match self {
            Self::InFolder(folder) => {
                let file = file_in(folder)?;
                rc_platform::load(&file).map_err(|source| Error::NotInFolder { file, source })
            }
            Self::WhereWindowsFindsIt => rc_platform::load(LIBRARY_FILE.as_ref())
                .map_err(|source| Error::NotFoundByWindows { source }),
        }
    }
}

pub fn binding_written_for() -> String {
    format!(
        "the libmpv2 crate is written for client API {}.{}",
        libmpv2::MPV_CLIENT_API_MAJOR,
        libmpv2::MPV_CLIENT_API_MINOR
    )
}

pub fn version(library: &Library) -> Result<String, Error> {
    library.load()?;
    let player = Mpv::with_initializer(|options| {
        options.set_option(VIDEO_OUTPUT_OPTION, NO_OUTPUT)?;
        options.set_option(SOUND_OUTPUT_OPTION, NO_OUTPUT)
    })
    .map_err(Error::NotStarted)?;
    player
        .get_property(VERSION_PROPERTY)
        .map_err(Error::VersionUnknown)
}

pub fn meaning(error: &libmpv2::Error) -> String {
    let libmpv2::Error::Raw(code) = error else {
        return format!("{error:?}");
    };
    let in_words = match *code {
        mpv_error::LoadingFailed => "loading failed",
        mpv_error::NothingToPlay => "there is no picture or sound in it to play",
        mpv_error::UnknownFormat => "its format is not recognised",
        mpv_error::OptionNotFound => "this build of libmpv has no such option",
        mpv_error::OptionFormat | mpv_error::OptionError => "the value was not taken",
        mpv_error::VoInitFailed => "the video output could not be started",
        mpv_error::AoInitFailed => "the sound output could not be started",
        _ => return format!("libmpv error {code}"),
    };
    format!("{in_words} (libmpv error {code})")
}

fn file_in(folder: &Path) -> Result<PathBuf, Error> {
    path::absolute(folder.join(LIBRARY_FILE)).map_err(|source| Error::FolderUnusable {
        folder: folder.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::{Error, Library, file_in, meaning, version};
    use libmpv2::mpv_error;
    use std::env;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_errors_a_start_or_a_load_can_meet_are_told_in_words_with_their_number() {
        let told = |code| meaning(&libmpv2::Error::Raw(code));
        assert_eq!(
            told(mpv_error::LoadingFailed),
            "loading failed (libmpv error -13)"
        );
        assert_eq!(
            told(mpv_error::NothingToPlay),
            "there is no picture or sound in it to play (libmpv error -16)"
        );
        assert_eq!(
            told(mpv_error::UnknownFormat),
            "its format is not recognised (libmpv error -17)"
        );
        assert_eq!(
            told(mpv_error::OptionNotFound),
            "this build of libmpv has no such option (libmpv error -5)"
        );
        assert_eq!(
            told(mpv_error::OptionError),
            "the value was not taken (libmpv error -7)"
        );
        assert_eq!(
            told(mpv_error::VoInitFailed),
            "the video output could not be started (libmpv error -15)"
        );
    }

    #[test]
    fn any_other_error_of_libmpv_is_told_by_its_number_or_its_kind() {
        assert_eq!(
            meaning(&libmpv2::Error::Raw(mpv_error::Generic)),
            "libmpv error -20"
        );
        assert_eq!(meaning(&libmpv2::Error::Null), "Null");
        assert_eq!(meaning(&libmpv2::Error::InvalidUtf8), "InvalidUtf8");
    }

    #[test]
    fn a_folder_that_is_given_is_where_the_library_is_loaded_from() {
        assert_eq!(
            Library::found_in(Some(OsStr::new("D:/tools/mpv"))),
            Library::InFolder(PathBuf::from("D:/tools/mpv"))
        );
    }

    #[test]
    fn without_a_folder_windows_looks_for_the_library_itself() {
        assert_eq!(Library::found_in(None), Library::WhereWindowsFindsIt);
        assert_eq!(
            Library::found_in(Some(OsStr::new(""))),
            Library::WhereWindowsFindsIt
        );
    }

    #[test]
    fn the_library_is_asked_for_by_its_full_path_with_backslashes() -> Result<(), Error> {
        assert_eq!(
            file_in(Path::new("D:/tools/mpv"))?,
            PathBuf::from(r"D:\tools\mpv\libmpv-2.dll")
        );
        Ok(())
    }

    #[test]
    fn a_folder_given_from_where_the_spike_was_started_is_made_a_full_path()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            file_in(Path::new("tools/mpv"))?,
            env::current_dir()?.join(r"tools\mpv\libmpv-2.dll")
        );
        Ok(())
    }

    #[test]
    fn a_folder_without_the_library_is_reported_in_one_line_before_libmpv_is_called() {
        let folder = env::temp_dir().join("roughcut-spike-folder-without-libmpv");
        let file = folder.join("libmpv-2.dll");

        let refused = version(&Library::InFolder(folder));

        let Err(failure) = refused else {
            panic!("libmpv was loaded from a folder that does not hold it: {refused:?}");
        };
        assert!(
            matches!(&failure, Error::NotInFolder { file: asked, .. } if *asked == file),
            "{failure:?}"
        );
        let said = failure.to_string();
        assert!(said.contains(&file.display().to_string()), "{said}");
        assert_eq!(said.lines().count(), 1, "{said}");
    }
}

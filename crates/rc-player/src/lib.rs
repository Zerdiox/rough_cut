#![forbid(unsafe_code)]

pub mod asked;
pub mod clips;
pub mod commands;
pub mod coordinator;
pub mod counted;
pub mod ended;
pub mod listener;
pub mod news;
pub mod options;
pub mod outbox;
pub mod picture;
pub mod player;
pub mod redraw;
pub mod timing;
pub mod volume;

use rc_platform::mpv::{self, Starting, code};
use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{self, Path, PathBuf};

const FOLDER_VARIABLE: &str = "ROUGHCUT_MPV";
const LIBRARY_FILE: &str = "libmpv-2.dll";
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
    #[error("libmpv did not start: {}", meaning(.0))]
    NotStarted(mpv::Error),
    #[error(
        "the libmpv that was loaded is {found:?}, and RoughCut is built for {:?} only",
        mpv::PINNED_VERSION
    )]
    AnotherBuild { found: String },
    #[error("libmpv did not tell its version: {0}")]
    VersionUnknown(mpv::Error),
    #[error("libmpv refused to start with {option}={value}: {}", meaning(.why))]
    OptionRefused {
        option: &'static str,
        value: String,
        why: mpv::Error,
    },
    #[error(transparent)]
    NameNotUtf8(#[from] commands::NameNotUtf8),
    #[error("libmpv did not take the request to be told when {property} changes: {}", meaning(.why))]
    NotObserved {
        property: &'static str,
        why: mpv::Error,
    },
    #[error(
        "libmpv did not take the request to load {}: {}",
        .recording.display(),
        meaning(.why)
    )]
    LoadNotAsked { recording: PathBuf, why: mpv::Error },
    #[error("libmpv could not show {}: {}", .recording.display(), meaning(.why))]
    RecordingRefused { recording: PathBuf, why: mpv::Error },
    #[error("libmpv shut down without being asked to")]
    ShutDown,
    #[error("libmpv reported a failure: {}", meaning(.0))]
    Reported(mpv::Error),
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

pub fn version(library: &Library) -> Result<String, Error> {
    library.load()?;
    let starting = Starting::new().map_err(Error::NotStarted)?;
    for output in [VIDEO_OUTPUT_OPTION, SOUND_OUTPUT_OPTION] {
        starting
            .set_option(output, NO_OUTPUT)
            .map_err(Error::NotStarted)?;
    }
    let (commands, _events) = starting
        .started_whatever_build_it_is()
        .map_err(Error::NotStarted)?;
    commands.version().map_err(Error::VersionUnknown)
}

pub fn version_roughcut_is_built_for() -> &'static str {
    mpv::PINNED_VERSION
}

pub fn meaning(error: &mpv::Error) -> String {
    let mpv::Error::Code(code) = error else {
        return error.to_string();
    };
    let in_words = match *code {
        code::LOADING_FAILED => "loading failed",
        code::NOTHING_TO_PLAY => "there is no picture or sound in it to play",
        code::UNKNOWN_FORMAT => "its format is not recognised",
        code::OPTION_NOT_FOUND => "this build of libmpv has no such option",
        code::OPTION_FORMAT | code::OPTION_ERROR => "the value was not taken",
        code::VO_INIT_FAILED => "the video output could not be started",
        code::AO_INIT_FAILED => "the sound output could not be started",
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
    use rc_platform::mpv::{self, code};
    use std::env;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_errors_a_start_or_a_load_can_meet_are_told_in_words_with_their_number() {
        let told = |code| meaning(&mpv::Error::Code(code));
        assert_eq!(
            told(code::LOADING_FAILED),
            "loading failed (libmpv error -13)"
        );
        assert_eq!(
            told(code::NOTHING_TO_PLAY),
            "there is no picture or sound in it to play (libmpv error -16)"
        );
        assert_eq!(
            told(code::UNKNOWN_FORMAT),
            "its format is not recognised (libmpv error -17)"
        );
        assert_eq!(
            told(code::OPTION_NOT_FOUND),
            "this build of libmpv has no such option (libmpv error -5)"
        );
        assert_eq!(
            told(code::OPTION_ERROR),
            "the value was not taken (libmpv error -7)"
        );
        assert_eq!(
            told(code::VO_INIT_FAILED),
            "the video output could not be started (libmpv error -15)"
        );
    }

    #[test]
    fn any_other_error_of_libmpv_is_told_by_its_number_or_its_kind() {
        assert_eq!(
            meaning(&mpv::Error::Code(code::GENERIC)),
            "libmpv error -20"
        );
        assert_eq!(meaning(&mpv::Error::NoPlayer), "libmpv gave no player");
        assert_eq!(
            meaning(&mpv::Error::AnswerNotUtf8),
            "libmpv answered in text that is not UTF-8"
        );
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

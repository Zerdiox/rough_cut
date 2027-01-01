use crate::embedded;
use rc_player::{self as mpv, Library};
use rc_tools::bundle::{self, FilesAndClock, Manifest};
use rc_tools::{folder, readiness};
use std::cell::Cell;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const WHERE_WINDOWS_KEEPS_WHAT_PROGRAMS_STORE: &str = "LOCALAPPDATA";

const GRAPHICS_COMPONENT_LIBMPV_NEEDS: &str = "vulkan-1.dll";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unready {
    TooLittleSpace { needed: u64, free: u64 },
    KeptFromRunning { folder: PathBuf, why: String },
    GraphicsComponentMissing { component: &'static str },
    Other(String),
}

pub fn what_kept_it_from_getting_ready(failed: bundle::Error) -> Unready {
    match failed {
        bundle::Error::TooLittleSpace { needed, free } => Unready::TooLittleSpace { needed, free },
        bundle::Error::KeptFromRunning { folder, why } => Unready::KeptFromRunning { folder, why },
        damaged_or_unwritten @ (bundle::Error::Damaged(_) | bundle::Error::Io { .. }) => {
            Unready::Other(damaged_or_unwritten.to_string())
        }
    }
}

pub fn the_graphics_component_that_is_missing(
    load: impl Fn(&Path) -> io::Result<()>,
) -> Option<&'static str> {
    load(Path::new(GRAPHICS_COMPONENT_LIBMPV_NEEDS))
        .is_err()
        .then_some(GRAPHICS_COMPONENT_LIBMPV_NEEDS)
}

pub fn tools(tell_progress: &mut dyn FnMut(f32)) -> Result<PathBuf, Unready> {
    let graphics_component_missing = Cell::new(None);
    let check = |folder: &Path| the_tools_start(folder, &graphics_component_missing);
    let folder = match embedded::BUNDLE {
        Some(bundle) => unpacked(&bundle, &check, tell_progress)?,
        None => fetched_in_development(&check)?,
    };
    match graphics_component_missing.get() {
        Some(component) => Err(Unready::GraphicsComponentMissing { component }),
        None => Ok(folder),
    }
}

fn the_tools_start(
    folder: &Path,
    graphics_component_missing: &Cell<Option<&'static str>>,
) -> Result<(), String> {
    readiness::both_programs_report_a_version(folder)?;
    let Err(unloaded) = mpv::version(&Library::in_folder(folder)) else {
        return Ok(());
    };
    match the_graphics_component_that_is_missing(rc_platform::load_from_windows_own_folder) {
        Some(component) => {
            graphics_component_missing.set(Some(component));
            Ok(())
        }
        None => Err(unloaded.to_string()),
    }
}

fn fetched_in_development(check: &dyn Fn(&Path) -> Result<(), String>) -> Result<PathBuf, Unready> {
    let folder = folder::in_development();
    check(&folder).map_err(|why| Unready::KeptFromRunning {
        folder: folder.clone(),
        why,
    })?;
    Ok(folder)
}

fn unpacked(
    bundle: &embedded::Bundle,
    check: &dyn Fn(&Path) -> Result<(), String>,
    tell_progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Unready> {
    let manifest = Manifest::parse(bundle.manifest).map_err(what_kept_it_from_getting_ready)?;
    let root = env::var_os(WHERE_WINDOWS_KEEPS_WHAT_PROGRAMS_STORE)
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            Unready::Other(format!(
                "Windows did not say where RoughCut may keep its tools \
                 ({WHERE_WINDOWS_KEEPS_WHAT_PROGRAMS_STORE} is not set)"
            ))
        })?
        .join("RoughCut")
        .join("tools");
    let payload = bundle.payload;
    bundle::ensure(
        &|| -> Box<dyn Read> { Box::new(payload) },
        &manifest,
        &root,
        &OnThisPc,
        check,
        tell_progress,
    )
    .map_err(what_kept_it_from_getting_ready)
}

struct OnThisPc;

impl FilesAndClock for OnThisPc {
    fn free_space(&self, folder: &Path) -> io::Result<u64> {
        rc_platform::disk::free_space(folder)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn sleep(&self, time: Duration) {
        thread::sleep(time);
    }
}

#[cfg(test)]
mod tests {
    use super::{Unready, the_graphics_component_that_is_missing, what_kept_it_from_getting_ready};
    use rc_tools::bundle;
    use std::io;
    use std::path::{Path, PathBuf};

    #[test]
    fn too_little_space_and_tools_kept_from_running_keep_what_they_tell() {
        assert_eq!(
            what_kept_it_from_getting_ready(bundle::Error::TooLittleSpace {
                needed: 400,
                free: 100
            }),
            Unready::TooLittleSpace {
                needed: 400,
                free: 100
            }
        );
        assert_eq!(
            what_kept_it_from_getting_ready(bundle::Error::KeptFromRunning {
                folder: PathBuf::from(r"C:\tools\0a"),
                why: "blocked".to_owned()
            }),
            Unready::KeptFromRunning {
                folder: PathBuf::from(r"C:\tools\0a"),
                why: "blocked".to_owned()
            }
        );
    }

    #[test]
    fn damaged_tools_and_failures_of_the_disk_are_told_as_they_are() {
        assert_eq!(
            what_kept_it_from_getting_ready(bundle::Error::Damaged("cut short".to_owned())),
            Unready::Other("the built-in tools are damaged: cut short".to_owned())
        );
        assert_eq!(
            what_kept_it_from_getting_ready(bundle::Error::Io {
                doing: r"creating C:\tools".to_owned(),
                source: io::Error::from(io::ErrorKind::PermissionDenied)
            }),
            Unready::Other(format!(
                r"creating C:\tools: {}",
                io::Error::from(io::ErrorKind::PermissionDenied)
            ))
        );
    }

    #[test]
    fn the_graphics_component_is_missing_when_windows_cannot_load_it() {
        let missing = the_graphics_component_that_is_missing(|component: &Path| {
            assert_eq!(component, Path::new("vulkan-1.dll"));
            Err(io::Error::from_raw_os_error(126))
        });

        assert_eq!(missing, Some("vulkan-1.dll"));
    }

    #[test]
    fn a_graphics_component_that_loads_is_not_missing() {
        assert_eq!(
            the_graphics_component_that_is_missing(|_component: &Path| Ok(())),
            None
        );
    }
}

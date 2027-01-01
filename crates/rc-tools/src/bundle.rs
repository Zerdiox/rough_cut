use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process;
use std::time::Duration;

pub const SPACE_KEPT_FREE: u64 = 64 * 1024 * 1024;
const WAITS_BEFORE_MOVING_INTO_PLACE_IS_TRIED_AGAIN: [Duration; 8] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(400),
    Duration::from_millis(800),
    Duration::from_millis(1600),
    Duration::from_millis(3200),
    Duration::from_millis(3200),
];
const COMPLETION_MARKER: &str = "ok";
const UNFINISHED: &str = ".partial-";
const BYTES_WRITTEN_AT_A_TIME: usize = 1 << 20;
const WINDOWS_SAYS_THE_DISK_IS_FULL: [i32; 2] = [112, 39];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Tool {
    pub tool: String,
    pub version: String,
    pub licence: String,
    pub built_by: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub bundle_id: String,
    pub zstd_window_log: u32,
    pub unpacked_bytes: u64,
    pub files: Vec<FileEntry>,
    pub tools: Vec<Tool>,
}

impl Manifest {
    pub fn parse(json: &str) -> Result<Self, Error> {
        let manifest: Self = serde_json::from_str(json)
            .map_err(|unreadable| Error::Damaged(format!("the manifest: {unreadable}")))?;
        let mut expected_offset = 0;
        for file in &manifest.files {
            if file.offset != expected_offset {
                return Err(Error::Damaged(format!(
                    "{} does not follow the file before it",
                    file.name
                )));
            }
            expected_offset += file.size;
        }
        Ok(manifest)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not enough free disk space: {needed} bytes are needed, {free} are free")]
    TooLittleSpace { needed: u64, free: u64 },
    #[error("{doing}: {source}")]
    Io { doing: String, source: io::Error },
    #[error("the built-in tools are damaged: {0}")]
    Damaged(String),
    #[error("the tools in {} do not start: {why}", .folder.display())]
    KeptFromRunning { folder: PathBuf, why: String },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unpacked {
    Before(PathBuf),
    Now(PathBuf),
}

impl Unpacked {
    pub fn folder(&self) -> &Path {
        match self {
            Self::Before(folder) | Self::Now(folder) => folder,
        }
    }
}

pub trait FilesAndClock {
    fn free_space(&self, folder: &Path) -> io::Result<u64>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn sleep(&self, time: Duration);
}

pub fn unpack(
    payload: &mut dyn Read,
    manifest: &Manifest,
    root: &Path,
    files: &dyn FilesAndClock,
    tell_progress: &mut dyn FnMut(f32),
) -> Result<Unpacked, Error> {
    let folder = root.join(&manifest.bundle_id);
    if is_complete(&folder, manifest) {
        return Ok(Unpacked::Before(folder));
    }
    fs::create_dir_all(root).map_err(while_doing(format!("creating {}", root.display())))?;
    remove_what_interrupted_unpacks_left(root);

    let needed = manifest.unpacked_bytes + SPACE_KEPT_FREE;
    let free = files.free_space(root).map_err(while_doing(format!(
        "reading the free space of {}",
        root.display()
    )))?;
    if free < needed {
        return Err(Error::TooLittleSpace { needed, free });
    }

    let unfinished = root.join(format!(
        "{}{UNFINISHED}{}",
        manifest.bundle_id,
        process::id()
    ));
    let written = write_into(payload, manifest, &unfinished, needed, tell_progress)
        .and_then(|()| move_into_place(files, &unfinished, &folder));
    if let Err(failed) = written {
        remove_quietly(&unfinished);
        return Err(failed);
    }
    Ok(Unpacked::Now(folder))
}

pub fn ensure(
    open_payload: &dyn Fn() -> Box<dyn Read>,
    manifest: &Manifest,
    root: &Path,
    files: &dyn FilesAndClock,
    check: &dyn Fn(&Path) -> Result<(), String>,
    tell_progress: &mut dyn FnMut(f32),
) -> Result<PathBuf, Error> {
    let first = unpack(&mut *open_payload(), manifest, root, files, tell_progress)?;
    let folder = first.folder().to_path_buf();
    if let Err(why) = check(&folder) {
        if matches!(first, Unpacked::Now(_)) {
            return Err(Error::KeptFromRunning { folder, why });
        }
        eprintln!(
            "the tools in {} do not pass their check ({why}); they are unpacked once more",
            folder.display()
        );
        fs::remove_dir_all(&folder).map_err(|unremoved| Error::KeptFromRunning {
            folder: folder.clone(),
            why: format!("{why}; and the folder could not be removed: {unremoved}"),
        })?;
        let second = unpack(&mut *open_payload(), manifest, root, files, tell_progress)?;
        check(second.folder()).map_err(|why| Error::KeptFromRunning {
            folder: folder.clone(),
            why,
        })?;
    }
    remove_the_folders_of_other_bundles(root, &manifest.bundle_id);
    Ok(folder)
}

fn while_doing(doing: String) -> impl FnOnce(io::Error) -> Error {
    move |source| Error::Io { doing, source }
}

fn is_complete(folder: &Path, manifest: &Manifest) -> bool {
    folder.join(COMPLETION_MARKER).is_file()
        && manifest.files.iter().all(|file| {
            fs::metadata(folder.join(&file.name))
                .is_ok_and(|found| found.is_file() && found.len() == file.size)
        })
}

fn remove_quietly(folder: &Path) {
    if let Err(left) = fs::remove_dir_all(folder)
        && left.kind() != io::ErrorKind::NotFound
    {
        eprintln!("{} could not be removed: {left}", folder.display());
    }
}

fn remove_what_interrupted_unpacks_left(root: &Path) {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().contains(UNFINISHED) {
            remove_quietly(&entry.path());
        }
    }
}

fn remove_the_folders_of_other_bundles(root: &Path, kept: &str) {
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let is_a_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_a_folder && entry.file_name() != kept {
            remove_quietly(&entry.path());
        }
    }
}

fn write_into(
    payload: &mut dyn Read,
    manifest: &Manifest,
    folder: &Path,
    needed: u64,
    tell_progress: &mut dyn FnMut(f32),
) -> Result<(), Error> {
    let while_writing = |what: &Path| {
        let what = what.display().to_string();
        move |failed: io::Error| {
            let the_disk_is_full = failed
                .raw_os_error()
                .is_some_and(|code| WINDOWS_SAYS_THE_DISK_IS_FULL.contains(&code));
            if the_disk_is_full {
                Error::TooLittleSpace { needed, free: 0 }
            } else {
                Error::Io {
                    doing: format!("writing {what}"),
                    source: failed,
                }
            }
        }
    };
    let damaged = |unreadable: io::Error| Error::Damaged(unreadable.to_string());

    fs::create_dir_all(folder).map_err(while_writing(folder))?;
    let mut decoder = zstd::stream::read::Decoder::new(payload).map_err(damaged)?;
    decoder
        .window_log_max(manifest.zstd_window_log)
        .map_err(damaged)?;

    let total = manifest.unpacked_bytes.max(1);
    let mut written_so_far: u64 = 0;
    let mut block = vec![0_u8; BYTES_WRITTEN_AT_A_TIME];
    for entry in &manifest.files {
        let file = folder.join(&entry.name);
        let mut written = File::create(&file).map_err(while_writing(&file))?;
        let mut left = entry.size;
        while left > 0 {
            let wanted = usize::try_from(left).map_or(block.len(), |left| left.min(block.len()));
            let room = block.get_mut(..wanted).unwrap_or_default();
            let read = decoder.read(room).map_err(damaged)?;
            let Some(read_now) = room.get(..read).filter(|read_now| !read_now.is_empty()) else {
                return Err(Error::Damaged(format!("{} is cut short", entry.name)));
            };
            written.write_all(read_now).map_err(while_writing(&file))?;
            let read = u64::try_from(read).unwrap_or(left);
            left = left.saturating_sub(read);
            written_so_far += read;
            tell_progress(share(written_so_far, total));
        }
        written.sync_all().map_err(while_writing(&file))?;
    }
    let mut one_more = [0_u8; 1];
    if decoder.read(&mut one_more).map_err(damaged)? != 0 {
        return Err(Error::Damaged(
            "there is more in it than the manifest names".to_owned(),
        ));
    }

    let marker = folder.join(COMPLETION_MARKER);
    let mut written = File::create(&marker).map_err(while_writing(&marker))?;
    written
        .write_all(manifest.bundle_id.as_bytes())
        .map_err(while_writing(&marker))?;
    written.sync_all().map_err(while_writing(&marker))?;
    Ok(())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the share is shown as progress, where a rounded number of bytes is exact enough"
)]
fn share(done: u64, total: u64) -> f32 {
    done as f32 / total as f32
}

fn move_into_place(
    files: &dyn FilesAndClock,
    unfinished: &Path,
    folder: &Path,
) -> Result<(), Error> {
    if folder.exists() {
        fs::remove_dir_all(folder)
            .map_err(while_doing(format!("removing {}", folder.display())))?;
    }
    let mut waits = WAITS_BEFORE_MOVING_INTO_PLACE_IS_TRIED_AGAIN.iter();
    loop {
        match (files.rename(unfinished, folder), waits.next()) {
            (Ok(()), _) => return Ok(()),
            (Err(_held_by_another_program), Some(wait)) => files.sleep(*wait),
            (Err(source), None) => {
                return Err(Error::Io {
                    doing: format!("moving the tools into {}", folder.display()),
                    source,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Error, FileEntry, FilesAndClock, Manifest, SPACE_KEPT_FREE, Unpacked, ensure, unpack,
    };
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::io::{self, Read};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    const FFMPEG: &[u8] = b"the ffmpeg program";
    const FFPROBE: &[u8] = b"the ffprobe program, a little longer";
    const LIBMPV: &[u8] = b"the player library";
    const BUNDLE: &str = "0a1b2c";
    const PLENTY: u64 = 10 * 1024 * 1024 * 1024;

    fn packed() -> Vec<u8> {
        zstd::stream::encode_all([FFMPEG, FFPROBE, LIBMPV].concat().as_slice(), 3).unwrap()
    }

    fn manifest() -> Manifest {
        let entry = |name: &str, offset: usize, size: usize| FileEntry {
            name: name.to_owned(),
            offset: u64::try_from(offset).unwrap(),
            size: u64::try_from(size).unwrap(),
        };
        Manifest {
            bundle_id: BUNDLE.to_owned(),
            zstd_window_log: 27,
            unpacked_bytes: u64::try_from(FFMPEG.len() + FFPROBE.len() + LIBMPV.len()).unwrap(),
            files: vec![
                entry("ffmpeg.exe", 0, FFMPEG.len()),
                entry("ffprobe.exe", FFMPEG.len(), FFPROBE.len()),
                entry("libmpv-2.dll", FFMPEG.len() + FFPROBE.len(), LIBMPV.len()),
            ],
            tools: Vec::new(),
        }
    }

    struct Scripted {
        free: u64,
        renames_that_fail_first: Cell<usize>,
        slept: RefCell<Vec<Duration>>,
    }

    impl Scripted {
        fn with_free_space(free: u64) -> Self {
            Self {
                free,
                renames_that_fail_first: Cell::new(0),
                slept: RefCell::default(),
            }
        }
    }

    impl FilesAndClock for Scripted {
        fn free_space(&self, _folder: &Path) -> io::Result<u64> {
            Ok(self.free)
        }

        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            let still_failing = self.renames_that_fail_first.get();
            if still_failing > 0 {
                self.renames_that_fail_first.set(still_failing - 1);
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            fs::rename(from, to)
        }

        fn sleep(&self, time: Duration) {
            self.slept.borrow_mut().push(time);
        }
    }

    struct NeverRead;

    impl Read for NeverRead {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            panic!("the payload was read though the tools were already there");
        }
    }

    fn unpacked_into(root: &Path, files: &Scripted) -> Result<Unpacked, Error> {
        unpack(
            &mut packed().as_slice(),
            &manifest(),
            root,
            files,
            &mut |_| {},
        )
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn a_root() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("tools");
        (folder, root)
    }

    #[test]
    fn a_manifest_whose_files_do_not_follow_each_other_is_refused() {
        let with_a_gap = r#"{"bundle_id":"x","zstd_window_log":27,"unpacked_bytes":9,"tools":[],
            "files":[{"name":"a","offset":0,"size":4},{"name":"b","offset":5,"size":4}]}"#;

        let refused = Manifest::parse(with_a_gap).unwrap_err();

        assert!(matches!(refused, Error::Damaged(_)), "{refused:?}");
    }

    #[test]
    fn a_first_unpack_writes_the_tools_into_the_folder_of_their_bundle_and_tells_its_progress() {
        let (_kept, root) = a_root();
        let mut progress = Vec::new();

        let unpacked = unpack(
            &mut packed().as_slice(),
            &manifest(),
            &root,
            &Scripted::with_free_space(PLENTY),
            &mut |share| progress.push(share),
        )
        .unwrap();

        let folder = root.join(BUNDLE);
        assert_eq!(unpacked, Unpacked::Now(folder.clone()));
        assert_eq!(fs::read(folder.join("ffmpeg.exe")).unwrap(), FFMPEG);
        assert_eq!(fs::read(folder.join("ffprobe.exe")).unwrap(), FFPROBE);
        assert_eq!(fs::read(folder.join("libmpv-2.dll")).unwrap(), LIBMPV);
        assert_eq!(names_in(&root), [BUNDLE]);
        assert!(progress.is_sorted(), "{progress:?}");
        assert_eq!(
            progress.last().map(|share| share.to_bits()),
            Some(1.0_f32.to_bits())
        );
    }

    #[test]
    fn tools_that_are_already_complete_are_used_without_reading_the_payload() {
        let (_kept, root) = a_root();
        let files = Scripted::with_free_space(PLENTY);
        unpacked_into(&root, &files).unwrap();

        let again = unpack(&mut NeverRead, &manifest(), &root, &files, &mut |_| {}).unwrap();

        assert_eq!(again, Unpacked::Before(root.join(BUNDLE)));
    }

    #[test]
    fn an_unpack_that_was_interrupted_is_removed_and_done_again_from_the_beginning() {
        let (_kept, root) = a_root();
        let interrupted = root.join(format!("{BUNDLE}.partial-4242"));
        fs::create_dir_all(&interrupted).unwrap();
        fs::write(interrupted.join("ffmpeg.exe"), b"half of it").unwrap();

        let unpacked = unpacked_into(&root, &Scripted::with_free_space(PLENTY)).unwrap();

        assert_eq!(unpacked, Unpacked::Now(root.join(BUNDLE)));
        assert_eq!(names_in(&root), [BUNDLE]);
        assert_eq!(
            fs::read(root.join(BUNDLE).join("ffmpeg.exe")).unwrap(),
            FFMPEG
        );
    }

    #[test]
    fn a_folder_without_its_completion_marker_or_with_a_file_of_another_size_is_done_again() {
        let (_kept, root) = a_root();
        let files = Scripted::with_free_space(PLENTY);
        let folder = root.join(BUNDLE);
        unpacked_into(&root, &files).unwrap();
        fs::remove_file(folder.join("ok")).unwrap();

        assert_eq!(
            unpacked_into(&root, &files).unwrap(),
            Unpacked::Now(folder.clone())
        );

        fs::write(folder.join("ffprobe.exe"), b"cut short").unwrap();
        assert_eq!(
            unpacked_into(&root, &files).unwrap(),
            Unpacked::Now(folder.clone())
        );
        assert_eq!(fs::read(folder.join("ffprobe.exe")).unwrap(), FFPROBE);
    }

    #[test]
    fn too_little_free_space_is_told_with_what_is_needed_and_what_is_free_and_nothing_is_written() {
        let (_kept, root) = a_root();
        let needed = manifest().unpacked_bytes + SPACE_KEPT_FREE;

        let refused = unpacked_into(&root, &Scripted::with_free_space(needed - 1)).unwrap_err();

        assert!(
            matches!(refused, Error::TooLittleSpace { needed: told, free } if told == needed && free == needed - 1),
            "{refused:?}"
        );
        assert_eq!(names_in(&root), [""; 0]);
    }

    #[test]
    fn a_folder_that_cannot_be_moved_into_place_at_once_is_tried_again_after_a_wait() {
        let (_kept, root) = a_root();
        let files = Scripted::with_free_space(PLENTY);
        files.renames_that_fail_first.set(2);

        let unpacked = unpacked_into(&root, &files).unwrap();

        assert_eq!(unpacked, Unpacked::Now(root.join(BUNDLE)));
        assert_eq!(files.slept.borrow().len(), 2);
    }

    #[test]
    fn a_folder_that_can_never_be_moved_into_place_is_a_failure_that_leaves_nothing_behind() {
        let (_kept, root) = a_root();
        let files = Scripted::with_free_space(PLENTY);
        files.renames_that_fail_first.set(usize::MAX);

        let failed = unpacked_into(&root, &files).unwrap_err();

        assert!(matches!(failed, Error::Io { .. }), "{failed:?}");
        assert_eq!(names_in(&root), [""; 0]);
    }

    #[test]
    fn a_payload_that_is_damaged_is_a_failure_that_leaves_nothing_behind() {
        let (_kept, root) = a_root();
        let mut cut_short = packed();
        cut_short.truncate(cut_short.len() / 2);

        let failed = unpack(
            &mut cut_short.as_slice(),
            &manifest(),
            &root,
            &Scripted::with_free_space(PLENTY),
            &mut |_| {},
        )
        .unwrap_err();

        assert!(matches!(failed, Error::Damaged(_)), "{failed:?}");
        assert_eq!(names_in(&root), [""; 0]);
    }

    fn opened() -> Box<dyn Read> {
        Box::new(io::Cursor::new(packed()))
    }

    #[test]
    fn once_the_tools_are_ready_the_folders_of_older_bundles_are_removed() {
        let (_kept, root) = a_root();
        fs::create_dir_all(root.join("an-older-bundle")).unwrap();
        fs::write(root.join("an-older-bundle").join("ffmpeg.exe"), b"old").unwrap();

        let ready = ensure(
            &opened,
            &manifest(),
            &root,
            &Scripted::with_free_space(PLENTY),
            &|_folder| Ok(()),
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(ready, root.join(BUNDLE));
        assert_eq!(names_in(&root), [BUNDLE]);
    }

    #[test]
    fn tools_unpacked_now_that_do_not_start_are_kept_from_running_and_not_unpacked_twice() {
        let (_kept, root) = a_root();
        let checks = Cell::new(0);

        let blocked = ensure(
            &opened,
            &manifest(),
            &root,
            &Scripted::with_free_space(PLENTY),
            &|_folder| {
                checks.set(checks.get() + 1);
                Err("ffmpeg.exe did not start".to_owned())
            },
            &mut |_| {},
        )
        .unwrap_err();

        assert!(
            matches!(&blocked, Error::KeptFromRunning { folder, why } if folder == &root.join(BUNDLE) && why == "ffmpeg.exe did not start"),
            "{blocked:?}"
        );
        assert_eq!(checks.get(), 1);
    }

    #[test]
    fn tools_unpacked_before_that_do_not_start_are_unpacked_once_more_and_checked_again() {
        let (_kept, root) = a_root();
        let files = Scripted::with_free_space(PLENTY);
        unpacked_into(&root, &files).unwrap();
        fs::write(
            root.join(BUNDLE).join("ffmpeg.exe"),
            FFMPEG.to_ascii_uppercase(),
        )
        .unwrap();
        let checks = Cell::new(0);

        let ready = ensure(
            &opened,
            &manifest(),
            &root,
            &files,
            &|folder| {
                checks.set(checks.get() + 1);
                if fs::read(folder.join("ffmpeg.exe")).unwrap() == FFMPEG {
                    Ok(())
                } else {
                    Err("ffmpeg.exe was changed".to_owned())
                }
            },
            &mut |_| {},
        )
        .unwrap();

        assert_eq!(ready, root.join(BUNDLE));
        assert_eq!(checks.get(), 2);
    }

    #[test]
    fn tools_that_still_do_not_start_after_being_unpacked_once_more_are_kept_from_running() {
        let (_kept, root) = a_root();
        let files = Scripted::with_free_space(PLENTY);
        unpacked_into(&root, &files).unwrap();

        let blocked = ensure(
            &opened,
            &manifest(),
            &root,
            &files,
            &|_folder| Err("blocked".to_owned()),
            &mut |_| {},
        )
        .unwrap_err();

        assert!(
            matches!(blocked, Error::KeptFromRunning { .. }),
            "{blocked:?}"
        );
    }
}

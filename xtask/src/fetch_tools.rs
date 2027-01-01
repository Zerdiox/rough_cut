use crate::workspace;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sevenz_rust2::{ArchiveReader, Password};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PINS_FILE: &str = "pins.json";
const BYTES_READ_AT_A_TIME: usize = 1 << 20;
const MEGABYTES_BETWEEN_PROGRESS_LINES: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packed {
    AsZipUnder { folder: &'static str },
    As7z,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub in_the_archive: &'static str,
    pub kept_as: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub tool: &'static str,
    pub version: &'static str,
    pub licence: &'static str,
    pub built_by: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub source: &'static str,
    pub packed: Packed,
    pub members: &'static [Member],
}

pub const FFMPEG: Pin = Pin {
    tool: "FFmpeg",
    version: "9.0.2",
    licence: "GPL-3.0-or-later",
    built_by: "Gyan Doshi (gyan.dev), the essentials build",
    url: "https://github.com/GyanD/codexffmpeg/releases/download/9.0.2/ffmpeg-9.0.2-essentials_build.zip",
    sha256: "60f467265b1e312373dbcd92200c2618a74850f98d3d078e94296bb3fa2047ba",
    source: "https://github.com/FFmpeg/FFmpeg/commit/946fcce07b",
    packed: Packed::AsZipUnder {
        folder: "ffmpeg-9.0.2-essentials_build",
    },
    members: &[
        Member {
            in_the_archive: "bin/ffmpeg.exe",
            kept_as: "ffmpeg.exe",
        },
        Member {
            in_the_archive: "bin/ffprobe.exe",
            kept_as: "ffprobe.exe",
        },
        Member {
            in_the_archive: "LICENSE",
            kept_as: "FFmpeg-LICENSE.txt",
        },
        Member {
            in_the_archive: "README.txt",
            kept_as: "FFmpeg-README.txt",
        },
    ],
};

pub const LIBMPV: Pin = Pin {
    tool: "libmpv",
    version: "mpv v0.42.0-269-gafd386480",
    licence: "GPL-2.0-or-later",
    built_by: "shinchiro (mpv-winbuild-cmake), release 20261210",
    url: "https://github.com/Zerdiox/rough_cut/releases/download/libmpv-20261210/mpv-dev-x86_64-20261210-git-afd386480c.7z",
    sha256: "9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5",
    source: "https://github.com/Zerdiox/rough_cut/releases/tag/libmpv-20261210",
    packed: Packed::As7z,
    members: &[
        Member {
            in_the_archive: "libmpv-2.dll",
            kept_as: "libmpv-2.dll",
        },
        Member {
            in_the_archive: "libmpv.dll.a",
            kept_as: "libmpv.dll.a",
        },
    ],
};

pub const PINS: [Pin; 2] = [FFMPEG, LIBMPV];

pub fn tools_folder() -> Result<PathBuf> {
    Ok(workspace::root()?.join("target").join("tools"))
}

fn downloads_folder() -> Result<PathBuf> {
    Ok(workspace::root()?.join("target").join("tools-download"))
}

pub fn run() -> Result<ExitCode> {
    let tools = tools_folder()?;
    if is_current(&tools, &PINS) {
        println!(
            "fetch-tools: the pinned tools are already in {}",
            tools.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    let mut archives = Vec::new();
    for pin in &PINS {
        archives.push(downloaded(pin)?);
    }
    extract_verified(&PINS, &archives, &tools)?;
    println!(
        "fetch-tools: the pinned tools are ready in {}",
        tools.display()
    );
    Ok(ExitCode::SUCCESS)
}

pub fn is_current(tools: &Path, pins: &[Pin]) -> bool {
    let Ok(written) = fs::read_to_string(tools.join(PINS_FILE)) else {
        return false;
    };
    let Ok(fetched) = serde_json::from_str::<Vec<Fetched>>(&written) else {
        return false;
    };
    fetched.len() == pins.len()
        && pins.iter().zip(&fetched).all(|(pin, fetched)| {
            fetched.sha256 == pin.sha256
                && pin
                    .members
                    .iter()
                    .all(|member| tools.join(member.kept_as).is_file())
        })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fetched {
    pub tool: String,
    pub version: String,
    pub licence: String,
    pub built_by: String,
    pub url: String,
    pub sha256: String,
    pub source: String,
}

impl From<&Pin> for Fetched {
    fn from(pin: &Pin) -> Self {
        Self {
            tool: pin.tool.to_owned(),
            version: pin.version.to_owned(),
            licence: pin.licence.to_owned(),
            built_by: pin.built_by.to_owned(),
            url: pin.url.to_owned(),
            sha256: pin.sha256.to_owned(),
            source: pin.source.to_owned(),
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            if write!(text, "{byte:02x}").is_err() {
                text.push('?');
            }
            text
        })
}

fn sha256_of(file: &Path) -> Result<String> {
    let mut opened = File::open(file).with_context(|| format!("opening {}", file.display()))?;
    let mut hasher = Sha256::new();
    let mut block = vec![0_u8; BYTES_READ_AT_A_TIME];
    loop {
        let read = opened
            .read(&mut block)
            .with_context(|| format!("reading {}", file.display()))?;
        let Some(read_now) = block.get(..read).filter(|read_now| !read_now.is_empty()) else {
            break;
        };
        hasher.update(read_now);
    }
    Ok(hex(&hasher.finalize()))
}

fn downloaded(pin: &Pin) -> Result<PathBuf> {
    let folder = downloads_folder()?;
    fs::create_dir_all(&folder)?;
    let name = pin
        .url
        .rsplit('/')
        .next()
        .with_context(|| format!("{} names no file", pin.url))?;
    let archive = folder.join(name);
    if archive.is_file() && sha256_of(&archive)? == pin.sha256 {
        return Ok(archive);
    }
    let unfinished = folder.join(format!("{name}.part"));
    println!("fetch-tools: downloading {}", pin.url);
    let answer = ureq::get(pin.url)
        .call()
        .with_context(|| format!("downloading {}", pin.url))?;
    let mut body = answer.into_body().into_reader();
    let mut written = File::create(&unfinished)?;
    let mut block = vec![0_u8; BYTES_READ_AT_A_TIME];
    let mut megabytes_told = 0;
    let mut total: u64 = 0;
    loop {
        let read = body.read(&mut block).context("reading the download")?;
        let Some(read_now) = block.get(..read).filter(|read_now| !read_now.is_empty()) else {
            break;
        };
        written.write_all(read_now)?;
        total += u64::try_from(read).unwrap_or(0);
        let megabytes = total >> 20;
        if megabytes >= megabytes_told + MEGABYTES_BETWEEN_PROGRESS_LINES {
            megabytes_told = megabytes;
            println!("fetch-tools:   {megabytes} MB");
        }
    }
    written.sync_all()?;
    drop(written);
    fs::rename(&unfinished, &archive)?;
    Ok(archive)
}

pub fn extract_verified(pins: &[Pin], archives: &[PathBuf], tools: &Path) -> Result<()> {
    for (pin, archive) in pins.iter().zip(archives) {
        let found = sha256_of(archive)?;
        if found != pin.sha256 {
            bail!(
                "SHA-256 mismatch for {} in {}: the pin is {}, the file has {found}. Nothing \
                 was extracted.",
                pin.tool,
                archive.display(),
                pin.sha256
            );
        }
    }
    let unfinished = tools.with_extension("partial");
    if unfinished.exists() {
        fs::remove_dir_all(&unfinished)?;
    }
    let extracted = extract_all_into(pins, archives, &unfinished);
    if extracted.is_err() {
        remove_what_a_failed_extraction_left(&unfinished, tools);
        return extracted;
    }
    if tools.exists() {
        fs::remove_dir_all(tools)?;
    }
    fs::rename(&unfinished, tools)?;
    Ok(())
}

fn remove_what_a_failed_extraction_left(unfinished: &Path, tools: &Path) {
    if let Err(left) = fs::remove_dir_all(unfinished) {
        eprintln!(
            "fetch-tools: {} could not be removed: {left}",
            unfinished.display()
        );
    }
    if let Some(parent) = tools.parent()
        && fs::remove_dir(parent).is_ok()
    {
        eprintln!("fetch-tools: removed the empty {}", parent.display());
    }
}

fn extract_all_into(pins: &[Pin], archives: &[PathBuf], folder: &Path) -> Result<()> {
    fs::create_dir_all(folder)?;
    for (pin, archive) in pins.iter().zip(archives) {
        match pin.packed {
            Packed::AsZipUnder { folder: root } => extract_from_zip(pin, root, archive, folder)?,
            Packed::As7z => extract_from_7z(pin, archive, folder)?,
        }
    }
    let fetched: Vec<Fetched> = pins.iter().map(Fetched::from).collect();
    fs::write(
        folder.join(PINS_FILE),
        serde_json::to_string_pretty(&fetched)?,
    )?;
    Ok(())
}

fn extract_from_zip(pin: &Pin, root: &str, archive: &Path, folder: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
    for member in pin.members {
        let name = format!("{root}/{}", member.in_the_archive);
        let mut packed = zip
            .by_name(&name)
            .with_context(|| format!("{name} is missing from the archive of {}", pin.tool))?;
        let mut kept = File::create(folder.join(member.kept_as))?;
        io::copy(&mut packed, &mut kept)?;
        kept.sync_all()?;
    }
    Ok(())
}

fn extract_from_7z(pin: &Pin, archive: &Path, folder: &Path) -> Result<()> {
    let mut packed = ArchiveReader::open(archive, Password::empty())
        .with_context(|| format!("opening the archive of {}", pin.tool))?;
    for member in pin.members {
        let bytes = packed.read_file(member.in_the_archive).with_context(|| {
            format!(
                "{} is missing from the archive of {}",
                member.in_the_archive, pin.tool
            )
        })?;
        fs::write(folder.join(member.kept_as), bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{FFMPEG, LIBMPV, Member, Packed, Pin, extract_verified, hex, is_current};
    use crate::workspace;
    use sha2::{Digest, Sha256};
    use std::fs::{self, File};
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    const FFMPEG_MEMBERS: &[Member] = &[
        Member {
            in_the_archive: "bin/ffmpeg.exe",
            kept_as: "ffmpeg.exe",
        },
        Member {
            in_the_archive: "LICENSE",
            kept_as: "FFmpeg-LICENSE.txt",
        },
    ];
    const LIBMPV_MEMBERS: &[Member] = &[Member {
        in_the_archive: "libmpv-2.dll",
        kept_as: "libmpv-2.dll",
    }];

    fn zip_holding(archive: &Path, names: &[&str]) -> &'static str {
        let mut zip = ZipWriter::new(File::create(archive).unwrap());
        for name in names {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(format!("contents of {name}").as_bytes())
                .unwrap();
        }
        zip.finish().unwrap();
        hex(&Sha256::digest(fs::read(archive).unwrap())).leak()
    }

    fn pin(tool: &'static str, sha256: &'static str, members: &'static [Member]) -> Pin {
        Pin {
            tool,
            version: "1.0",
            licence: "GPL-3.0-or-later",
            built_by: "somebody",
            url: "https://example.invalid/tool.zip",
            sha256,
            source: "https://example.invalid/source",
            packed: Packed::AsZipUnder { folder: "build" },
            members,
        }
    }

    struct Fetched {
        _kept_until_the_test_ends: tempfile::TempDir,
        tools: PathBuf,
        pins: [Pin; 2],
        archives: Vec<PathBuf>,
    }

    fn two_archives_with(ffmpeg_members: &[&str]) -> Fetched {
        let folder = tempfile::tempdir().unwrap();
        let ffmpeg = folder.path().join("ffmpeg.zip");
        let libmpv = folder.path().join("libmpv.zip");
        let ffmpeg_sha256 = zip_holding(&ffmpeg, ffmpeg_members);
        let libmpv_sha256 = zip_holding(&libmpv, &["build/libmpv-2.dll"]);
        Fetched {
            tools: folder.path().join("target").join("tools"),
            pins: [
                pin("FFmpeg", ffmpeg_sha256, FFMPEG_MEMBERS),
                pin("libmpv", libmpv_sha256, LIBMPV_MEMBERS),
            ],
            archives: vec![ffmpeg, libmpv],
            _kept_until_the_test_ends: folder,
        }
    }

    fn files_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn ffmpeg_is_the_build_combine_and_upload_pins() {
        assert_eq!(FFMPEG.version, "9.0.2");
        assert_eq!(
            FFMPEG.sha256,
            "60f467265b1e312373dbcd92200c2618a74850f98d3d078e94296bb3fa2047ba"
        );
        assert!(
            FFMPEG
                .url
                .starts_with("https://github.com/GyanD/codexffmpeg/releases/download/")
        );
    }

    #[test]
    fn libmpv_is_fetched_from_roughcuts_own_release_and_is_the_build_the_player_takes() {
        let player = fs::read_to_string(
            workspace::root()
                .unwrap()
                .join("crates/rc-platform/src/mpv.rs"),
        )
        .unwrap();

        assert!(
            LIBMPV
                .url
                .starts_with("https://github.com/Zerdiox/rough_cut/releases/download/")
        );
        assert!(
            LIBMPV
                .source
                .starts_with("https://github.com/Zerdiox/rough_cut/releases/")
        );
        assert_eq!(
            LIBMPV.sha256,
            "9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5"
        );
        assert!(
            player.contains(&format!(
                "pub const PINNED_VERSION: &str = \"{}\";",
                LIBMPV.version
            )),
            "the player refuses every libmpv but its pinned version, which must be {}",
            LIBMPV.version
        );
    }

    #[test]
    fn archives_with_the_pinned_hashes_fill_the_tools_folder_and_say_what_was_fetched() {
        let fetched = two_archives_with(&["build/bin/ffmpeg.exe", "build/LICENSE"]);

        extract_verified(&fetched.pins, &fetched.archives, &fetched.tools).unwrap();

        assert_eq!(
            files_in(&fetched.tools),
            [
                "FFmpeg-LICENSE.txt",
                "ffmpeg.exe",
                "libmpv-2.dll",
                "pins.json"
            ]
        );
        assert_eq!(
            fs::read_to_string(fetched.tools.join("ffmpeg.exe")).unwrap(),
            "contents of build/bin/ffmpeg.exe"
        );
        let pins: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(fetched.tools.join("pins.json")).unwrap())
                .unwrap();
        assert_eq!(pins[0]["tool"], "FFmpeg");
        assert_eq!(pins[0]["sha256"], fetched.pins[0].sha256);
        assert_eq!(pins[1]["tool"], "libmpv");
        assert_eq!(pins[1]["source"], "https://example.invalid/source");
        assert_eq!(files_in(fetched.tools.parent().unwrap()), ["tools"]);
        assert!(is_current(&fetched.tools, &fetched.pins));
    }

    #[test]
    fn an_archive_that_was_changed_is_refused_and_nothing_is_left_behind() {
        let mut fetched = two_archives_with(&["build/bin/ffmpeg.exe", "build/LICENSE"]);
        fetched.pins[1].sha256 = "00";

        let refused = extract_verified(&fetched.pins, &fetched.archives, &fetched.tools)
            .unwrap_err()
            .to_string();

        assert!(refused.contains("SHA-256"), "{refused}");
        assert!(refused.contains("libmpv"), "{refused}");
        assert!(!fetched.tools.exists());
        assert!(!is_current(&fetched.tools, &fetched.pins));
    }

    #[test]
    fn an_archive_that_was_changed_leaves_the_tools_fetched_before_as_they_were() {
        let mut fetched = two_archives_with(&["build/bin/ffmpeg.exe", "build/LICENSE"]);
        fs::create_dir_all(&fetched.tools).unwrap();
        fs::write(fetched.tools.join("ffmpeg.exe"), "fetched before").unwrap();
        fetched.pins[0].sha256 = "00";

        assert!(extract_verified(&fetched.pins, &fetched.archives, &fetched.tools).is_err());

        assert_eq!(
            fs::read_to_string(fetched.tools.join("ffmpeg.exe")).unwrap(),
            "fetched before"
        );
    }

    #[test]
    fn an_archive_without_a_file_that_is_needed_is_refused_and_nothing_is_left_behind() {
        let fetched = two_archives_with(&["build/bin/ffmpeg.exe"]);

        let refused = extract_verified(&fetched.pins, &fetched.archives, &fetched.tools)
            .unwrap_err()
            .to_string();

        assert!(refused.contains("LICENSE"), "{refused}");
        assert!(!fetched.tools.exists());
    }

    #[test]
    fn tools_fetched_for_other_pins_or_with_a_file_missing_are_not_current() {
        let fetched = two_archives_with(&["build/bin/ffmpeg.exe", "build/LICENSE"]);
        extract_verified(&fetched.pins, &fetched.archives, &fetched.tools).unwrap();
        let mut bumped = fetched.pins;
        bumped[0].sha256 = "11";

        assert!(!is_current(&fetched.tools, &bumped));

        fs::remove_file(fetched.tools.join("libmpv-2.dll")).unwrap();
        assert!(!is_current(&fetched.tools, &fetched.pins));
    }
}

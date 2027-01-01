use crate::fetch_tools::{self, Fetched};
use crate::workspace;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::Instant;

pub const WINDOW_LOG: u32 = 27;
pub const PAYLOAD_FILE: &str = "tools.zst";
pub const MANIFEST_FILE: &str = "manifest.json";
const LEVEL: i32 = 19;
const PACKED_IN_THIS_ORDER: [&str; 3] = ["ffmpeg.exe", "ffprobe.exe", "libmpv-2.dll"];
const FETCH_FIRST: &str = "run `cargo xtask fetch-tools` first";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackedFile {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub bundle_id: String,
    pub zstd_window_log: u32,
    pub unpacked_bytes: u64,
    pub files: Vec<PackedFile>,
    pub tools: Vec<Fetched>,
}

pub fn bundle_folder() -> Result<PathBuf> {
    Ok(workspace::root()?.join("target").join("bundle"))
}

pub fn run() -> Result<ExitCode> {
    let bundle = bundle_folder()?;
    let started = Instant::now();
    let bundle_id = pack(&fetch_tools::tools_folder()?, &bundle)?;
    let packed_bytes = fs::metadata(bundle.join(PAYLOAD_FILE))?.len();
    println!(
        "pack-tools: bundle {bundle_id}, {PAYLOAD_FILE} {} MB, {:.0?}",
        packed_bytes >> 20,
        started.elapsed()
    );
    Ok(ExitCode::SUCCESS)
}

pub fn pack(tools: &Path, bundle: &Path) -> Result<String> {
    let fetched = fs::read_to_string(tools.join("pins.json"))
        .with_context(|| format!("{} holds no fetched tools; {FETCH_FIRST}", tools.display()))?;
    let fetched: Vec<Fetched> = serde_json::from_str(&fetched)?;

    fs::create_dir_all(bundle)?;
    let unfinished = bundle.join(format!("{PAYLOAD_FILE}.tmp"));
    let mut encoder = zstd::stream::write::Encoder::new(File::create(&unfinished)?, LEVEL)?;
    encoder.long_distance_matching(true)?;
    encoder.window_log(WINDOW_LOG)?;
    encoder.include_checksum(true)?;
    let workers = thread::available_parallelism().map_or(1, NonZero::get);
    encoder.multithread(u32::try_from(workers).unwrap_or(1))?;

    let mut hasher = blake3::Hasher::new();
    let mut files = Vec::new();
    let mut offset: u64 = 0;
    for name in PACKED_IN_THIS_ORDER {
        let bytes =
            fs::read(tools.join(name)).with_context(|| format!("reading {name}; {FETCH_FIRST}"))?;
        hasher.update(&bytes);
        encoder.write_all(&bytes)?;
        let size = u64::try_from(bytes.len())?;
        files.push(PackedFile {
            name: name.to_owned(),
            offset,
            size,
        });
        offset += size;
    }
    encoder.finish()?.sync_all()?;
    let bundle_id = hasher.finalize().to_hex().to_string();
    ensure_it_decodes_to_what_was_packed(&unfinished, &bundle_id)?;

    let manifest = Manifest {
        bundle_id: bundle_id.clone(),
        zstd_window_log: WINDOW_LOG,
        unpacked_bytes: offset,
        files,
        tools: fetched,
    };
    fs::rename(&unfinished, bundle.join(PAYLOAD_FILE))?;
    fs::write(
        bundle.join(MANIFEST_FILE),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(bundle_id)
}

fn ensure_it_decodes_to_what_was_packed(payload: &Path, bundle_id: &str) -> Result<()> {
    let mut decoder = zstd::stream::read::Decoder::new(File::open(payload)?)?;
    decoder.window_log_max(WINDOW_LOG)?;
    let mut hasher = blake3::Hasher::new();
    io::copy(&mut decoder, &mut hasher).context("decoding the payload just written")?;
    let id_of_what_it_decodes_to = hasher.finalize().to_hex().to_string();
    ensure!(
        id_of_what_it_decodes_to == bundle_id,
        "the packed payload does not decode to the tools that were packed ({id_of_what_it_decodes_to} != \
         {bundle_id})"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{MANIFEST_FILE, Manifest, PAYLOAD_FILE, PackedFile, WINDOW_LOG, pack};
    use std::fs::{self, File};
    use std::io::Read as _;
    use std::path::Path;

    const FFMPEG: &[u8] = b"the ffmpeg program";
    const FFPROBE: &[u8] = b"the ffprobe program, a little longer";
    const LIBMPV: &[u8] = b"the player library";

    fn fetched_tools_in(folder: &Path, ffmpeg: &[u8]) {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("ffmpeg.exe"), ffmpeg).unwrap();
        fs::write(folder.join("ffprobe.exe"), FFPROBE).unwrap();
        fs::write(folder.join("libmpv-2.dll"), LIBMPV).unwrap();
        fs::write(
            folder.join("pins.json"),
            r#"[{"tool":"FFmpeg","version":"9.9","licence":"GPL-3.0-or-later","built_by":"Gyan","url":"u","sha256":"x","source":"https://example.invalid/ffmpeg"},
                {"tool":"libmpv","version":"mpv v9","licence":"GPL-2.0-or-later","built_by":"shinchiro","url":"u","sha256":"y","source":"https://example.invalid/mpv"}]"#,
        )
        .unwrap();
    }

    fn manifest_in(bundle: &Path) -> Manifest {
        serde_json::from_str(&fs::read_to_string(bundle.join(MANIFEST_FILE)).unwrap()).unwrap()
    }

    fn unpacked(bundle: &Path) -> Vec<u8> {
        let mut decoder =
            zstd::stream::read::Decoder::new(File::open(bundle.join(PAYLOAD_FILE)).unwrap())
                .unwrap();
        decoder.window_log_max(WINDOW_LOG).unwrap();
        let mut bytes = Vec::new();
        decoder.read_to_end(&mut bytes).unwrap();
        bytes
    }

    fn file(name: &str, offset: u64, size: usize) -> PackedFile {
        PackedFile {
            name: name.to_owned(),
            offset,
            size: u64::try_from(size).unwrap(),
        }
    }

    #[test]
    fn the_manifest_says_where_each_of_the_three_tools_lies_and_what_they_are() {
        let folder = tempfile::tempdir().unwrap();
        let (tools, bundle) = (folder.path().join("tools"), folder.path().join("bundle"));
        fetched_tools_in(&tools, FFMPEG);

        let bundle_id = pack(&tools, &bundle).unwrap();

        let manifest = manifest_in(&bundle);
        assert_eq!(manifest.bundle_id, bundle_id);
        assert_eq!(manifest.zstd_window_log, WINDOW_LOG);
        assert_eq!(
            manifest.files,
            [
                file("ffmpeg.exe", 0, FFMPEG.len()),
                file("ffprobe.exe", 18, FFPROBE.len()),
                file("libmpv-2.dll", 54, LIBMPV.len()),
            ]
        );
        assert_eq!(manifest.unpacked_bytes, 72);
        assert_eq!(manifest.tools.len(), 2);
        assert_eq!(manifest.tools[0].tool, "FFmpeg");
        assert_eq!(manifest.tools[1].version, "mpv v9");
        assert_eq!(manifest.tools[1].source, "https://example.invalid/mpv");
    }

    #[test]
    fn the_payload_decodes_to_the_same_three_files_one_after_the_other() {
        let folder = tempfile::tempdir().unwrap();
        let (tools, bundle) = (folder.path().join("tools"), folder.path().join("bundle"));
        fetched_tools_in(&tools, FFMPEG);

        pack(&tools, &bundle).unwrap();

        assert_eq!(unpacked(&bundle), [FFMPEG, FFPROBE, LIBMPV].concat());
    }

    #[test]
    fn the_bundle_is_named_by_what_is_in_it() {
        let folder = tempfile::tempdir().unwrap();
        let tools = folder.path().join("tools");
        fetched_tools_in(&tools, FFMPEG);
        let first = pack(&tools, &folder.path().join("first")).unwrap();
        let again = pack(&tools, &folder.path().join("again")).unwrap();
        fetched_tools_in(&tools, b"another ffmpeg program");

        let changed = pack(&tools, &folder.path().join("changed")).unwrap();

        assert_eq!(first, again);
        assert_ne!(first, changed);
        assert_eq!(first.len(), 64);
    }

    #[test]
    fn tools_that_were_not_fetched_cannot_be_packed_and_the_failure_says_what_to_run() {
        let folder = tempfile::tempdir().unwrap();

        let unpacked = pack(&folder.path().join("tools"), &folder.path().join("bundle"))
            .unwrap_err()
            .to_string();

        assert!(unpacked.contains("cargo xtask fetch-tools"), "{unpacked}");
        assert!(!folder.path().join("bundle").join(PAYLOAD_FILE).exists());
    }
}

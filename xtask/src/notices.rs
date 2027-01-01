use crate::fetch_tools::{self, Fetched};
use crate::pack_tools;
use crate::workspace;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub const NOTICES_FILE: &str = "NOTICES.txt";
const FETCH_FIRST: &str = "run `cargo xtask fetch-tools` first";
const ROUGHCUT_SOURCE: &str = "https://github.com/Zerdiox/rough_cut";
const RULE: &str = "==============";
const NAMES_OF_LICENCE_FILES: [&str; 6] = [
    "LICENSE",
    "LICENCE",
    "COPYING",
    "NOTICE",
    "UNLICENSE",
    "COPYRIGHT",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolNotice {
    pub fetched: Fetched,
    pub files: &'static str,
    pub passed_on_under: &'static str,
    pub texts: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateNotice {
    pub name: String,
    pub version: String,
    pub licence: Option<String>,
    pub texts: Vec<Text>,
}

pub struct Notices<'a> {
    pub roughcut_version: &'a str,
    pub roughcut_licence: &'a str,
    pub tools: &'a [ToolNotice],
    pub crates: &'a [CrateNotice],
}

pub fn run() -> Result<ExitCode> {
    let written = write_notices()?;
    let bytes = fs::metadata(&written)?.len();
    println!("notices: wrote {} ({} KB)", written.display(), bytes / 1024);
    Ok(ExitCode::SUCCESS)
}

pub fn write_notices() -> Result<PathBuf> {
    let root = workspace::root()?;
    let tools = tool_notices(&fetch_tools::tools_folder()?)?;
    let crates = crate_notices(&root)?;
    ensure_every_crate_of_the_lockfile_is_listed(&root.join("Cargo.lock"), &crates)?;
    let roughcut_licence = fs::read_to_string(root.join("LICENSE")).context("reading LICENSE")?;
    let bundle = pack_tools::bundle_folder()?;
    fs::create_dir_all(&bundle)?;
    let written = bundle.join(NOTICES_FILE);
    fs::write(
        &written,
        render(&Notices {
            roughcut_version: env!("CARGO_PKG_VERSION"),
            roughcut_licence: &roughcut_licence,
            tools: &tools,
            crates: &crates,
        }),
    )?;
    Ok(written)
}

fn tool_notices(tools: &Path) -> Result<Vec<ToolNotice>> {
    let read = |name: &str| {
        fs::read_to_string(tools.join(name))
            .with_context(|| format!("reading {name}; {FETCH_FIRST}"))
    };
    let fetched: Vec<Fetched> = serde_json::from_str(&read("pins.json")?)?;
    fetched
        .into_iter()
        .map(|fetched| {
            Ok(if fetched.tool == fetch_tools::FFMPEG.tool {
                ToolNotice {
                    fetched,
                    files: "ffmpeg.exe and ffprobe.exe, separate programs",
                    passed_on_under: "the GNU General Public License version 3, as this build is licensed",
                    texts: vec![
                        Text {
                            title: "The build's own description and configuration".to_owned(),
                            text: read("FFmpeg-README.txt")?,
                        },
                        Text {
                            title: "The licence text shipped with the build".to_owned(),
                            text: read("FFmpeg-LICENSE.txt")?,
                        },
                    ],
                }
            } else {
                ToolNotice {
                    fetched,
                    files: "libmpv-2.dll, the player library of mpv, loaded by RoughCut",
                    passed_on_under: "the GNU General Public License version 3, which its licence \
                                      of version 2 or later allows; the text is RoughCut's own \
                                      licence above. The build compiles other libraries into the \
                                      one file, FFmpeg among them; the build scripts kept with \
                                      its source name them and their versions, and the archive \
                                      itself ships no licence text",
                    texts: Vec::new(),
                }
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    license: Option<String>,
    license_file: Option<String>,
    manifest_path: PathBuf,
}

fn crate_notices(root: &Path) -> Result<Vec<CrateNotice>> {
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let answered = Command::new(cargo)
        .current_dir(root)
        .args(["metadata", "--format-version", "1", "--locked"])
        .output()
        .context("running cargo metadata")?;
    ensure!(
        answered.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&answered.stderr)
    );
    let metadata: Metadata = serde_json::from_slice(&answered.stdout)?;
    let members: BTreeSet<&str> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let mut crates: Vec<CrateNotice> = metadata
        .packages
        .iter()
        .filter(|package| !members.contains(package.id.as_str()))
        .map(|package| CrateNotice {
            name: package.name.clone(),
            version: package.version.clone(),
            licence: package.license.clone(),
            texts: licence_texts_of(package),
        })
        .collect();
    crates.sort_by(|one, other| (&one.name, &one.version).cmp(&(&other.name, &other.version)));
    Ok(crates)
}

fn is_a_licence_file(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    NAMES_OF_LICENCE_FILES
        .iter()
        .any(|begins_with| name.starts_with(begins_with))
}

fn licence_texts_of(package: &Package) -> Vec<Text> {
    let Some(folder) = package.manifest_path.parent() else {
        return Vec::new();
    };
    let mut files: BTreeSet<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| is_a_licence_file(&entry.file_name().to_string_lossy()))
        .map(|entry| entry.path())
        .collect();
    if let Some(named) = &package.license_file {
        files.insert(folder.join(named));
    }
    files
        .into_iter()
        .filter_map(|file| {
            let bytes = fs::read(&file).ok()?;
            Some(Text {
                title: file.file_name()?.to_string_lossy().into_owned(),
                text: String::from_utf8_lossy(&bytes).into_owned(),
            })
        })
        .collect()
}

pub fn crates_of_the_lockfile(lockfile: &str) -> Vec<(String, String)> {
    lockfile
        .split("[[package]]")
        .skip(1)
        .filter_map(|package| {
            let field = |key: &str| {
                package.lines().find_map(|line| {
                    let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
                    Some(value.trim().trim_matches('"').to_owned())
                })
            };
            let _from_a_registry = field("source")?;
            Some((field("name")?, field("version")?))
        })
        .collect()
}

fn ensure_every_crate_of_the_lockfile_is_listed(
    lockfile: &Path,
    crates: &[CrateNotice],
) -> Result<()> {
    let locked = crates_of_the_lockfile(&fs::read_to_string(lockfile)?);
    let listed: BTreeSet<(&str, &str)> = crates
        .iter()
        .map(|listed| (listed.name.as_str(), listed.version.as_str()))
        .collect();
    let missing: Vec<String> = locked
        .iter()
        .filter(|(name, version)| !listed.contains(&(name.as_str(), version.as_str())))
        .map(|(name, version)| format!("{name} {version}"))
        .collect();
    ensure!(
        missing.is_empty(),
        "crates of Cargo.lock that the notices do not list: {missing:?}"
    );
    println!(
        "notices: {} crates listed, all {} crates of Cargo.lock among them",
        crates.len(),
        locked.len()
    );
    Ok(())
}

pub fn render(notices: &Notices<'_>) -> String {
    let mut text = String::new();
    said(
        &mut text,
        format_args!("RoughCut {}", notices.roughcut_version),
    );
    said(&mut text, format_args!("{RULE}"));
    said(
        &mut text,
        format_args!(
            "\nRoughCut is free software under the GNU General Public License version 3. Its \
             source is at {ROUGHCUT_SOURCE}.\nIt contains the video tools and the program \
             libraries named below; each is listed with its licence and where its source is.\n"
        ),
    );
    heading(&mut text, "The licence of RoughCut");
    said(
        &mut text,
        format_args!("{}", notices.roughcut_licence.trim_end()),
    );

    heading(&mut text, "Built-in video tools");
    for tool in notices.tools {
        let fetched = &tool.fetched;
        said(
            &mut text,
            format_args!(
                "\n{} {} ({})\n  Files: {}\n  Built by: {}\n  Licence: {}, passed on under \
                 {}.\n  The exact build: {}\n  SHA-256 of that archive: {}\n  Source of this \
                 exact build: {}",
                fetched.tool,
                fetched.version,
                fetched.licence,
                tool.files,
                fetched.built_by,
                fetched.licence,
                tool.passed_on_under,
                fetched.url,
                fetched.sha256,
                fetched.source
            ),
        );
        for shipped in &tool.texts {
            said(&mut text, format_args!("\n--- {} ---\n", shipped.title));
            said(&mut text, format_args!("{}", shipped.text.trim_end()));
        }
    }

    heading(&mut text, "Program libraries (Rust crates)");
    for listed in notices.crates {
        said(
            &mut text,
            format_args!(
                "\n{} {} ({})",
                listed.name,
                listed.version,
                listed.licence.as_deref().unwrap_or("no licence named")
            ),
        );
        if listed.texts.is_empty() {
            said(
                &mut text,
                format_args!("  This crate ships no licence file."),
            );
        }
        for shipped in &listed.texts {
            said(&mut text, format_args!("\n--- {} ---\n", shipped.title));
            said(&mut text, format_args!("{}", shipped.text.trim_end()));
        }
    }
    text
}

fn heading(text: &mut String, title: &str) {
    said(
        text,
        format_args!("\n\n{title}\n{}\n", "-".repeat(title.chars().count())),
    );
}

fn said(text: &mut String, line: std::fmt::Arguments<'_>) {
    if text.write_fmt(line).is_err() || writeln!(text).is_err() {
        text.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::{CrateNotice, Notices, Text, ToolNotice, crates_of_the_lockfile, render};
    use crate::fetch_tools::Fetched;

    fn tool(name: &str, version: &str, licence: &str, source: &str) -> ToolNotice {
        ToolNotice {
            fetched: Fetched {
                tool: name.to_owned(),
                version: version.to_owned(),
                licence: licence.to_owned(),
                built_by: format!("the builder of {name}"),
                url: format!("https://example.invalid/{name}.zip"),
                sha256: format!("hash-of-{name}"),
                source: source.to_owned(),
            },
            files: "two programs",
            passed_on_under: "the GNU General Public License version 3",
            texts: vec![Text {
                title: format!("What ships with {name}"),
                text: format!("configuration of {name}\n"),
            }],
        }
    }

    fn rendered() -> String {
        render(&Notices {
            roughcut_version: "0.1.0",
            roughcut_licence: "GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007\n",
            tools: &[
                tool(
                    "FFmpeg",
                    "9.0.2",
                    "GPL-3.0-or-later",
                    "https://example.invalid/ffmpeg-source",
                ),
                tool(
                    "libmpv",
                    "mpv v0.42.0-269-gafd386480",
                    "GPL-2.0-or-later",
                    "https://example.invalid/mpv-source",
                ),
            ],
            crates: &[
                CrateNotice {
                    name: "slint".to_owned(),
                    version: "1.19.1".to_owned(),
                    licence: Some("GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0".to_owned()),
                    texts: vec![Text {
                        title: "LICENSE.md".to_owned(),
                        text: "the licence text of slint\n".to_owned(),
                    }],
                },
                CrateNotice {
                    name: "textless".to_owned(),
                    version: "0.3.0".to_owned(),
                    licence: None,
                    texts: Vec::new(),
                },
            ],
        })
    }

    #[test]
    fn the_notices_begin_with_roughcut_its_version_and_its_licence() {
        let notices = rendered();

        assert!(notices.starts_with("RoughCut 0.1.0\n"), "{notices}");
        assert!(notices.contains("GNU General Public License version 3"));
        assert!(notices.contains("GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007"));
    }

    #[test]
    fn each_built_in_tool_is_named_with_its_build_its_licence_and_where_its_source_is() {
        let notices = rendered();

        for needed in [
            "FFmpeg 9.0.2",
            "GPL-3.0-or-later",
            "the builder of FFmpeg",
            "https://example.invalid/ffmpeg-source",
            "https://example.invalid/FFmpeg.zip",
            "hash-of-FFmpeg",
            "configuration of FFmpeg",
            "libmpv mpv v0.42.0-269-gafd386480",
            "GPL-2.0-or-later",
            "the builder of libmpv",
            "https://example.invalid/mpv-source",
            "hash-of-libmpv",
        ] {
            assert!(
                notices.contains(needed),
                "{needed} is missing from:\n{notices}"
            );
        }
    }

    #[test]
    fn each_crate_is_listed_with_its_version_its_licence_and_the_texts_it_ships() {
        let notices = rendered();

        assert!(
            notices.contains("slint 1.19.1 (GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0)")
        );
        assert!(notices.contains("the licence text of slint"));
        assert!(notices.contains("textless 0.3.0 (no licence named)"));
        assert!(notices.contains("ships no licence file"));
    }

    #[test]
    fn the_tools_come_before_the_crates() {
        let notices = rendered();

        let ffmpeg = notices.find("FFmpeg 9.0.2").unwrap();
        let libmpv = notices.find("libmpv mpv v0.42.0").unwrap();
        let first_crate = notices.find("slint 1.19.1").unwrap();
        assert!(ffmpeg < libmpv && libmpv < first_crate);
    }

    #[test]
    fn only_crates_from_a_registry_are_read_from_the_lockfile() {
        let lockfile = "version = 4\n\n[[package]]\nname = \"roughcut\"\nversion = \"0.1.0\"\ndependencies = [\n \"slint\",\n]\n\n[[package]]\nname = \"slint\"\nversion = \"1.19.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"abc\"\n";

        assert_eq!(
            crates_of_the_lockfile(lockfile),
            [("slint".to_owned(), "1.19.1".to_owned())]
        );
    }
}

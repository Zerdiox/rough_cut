use crate::fetch_tools;
use crate::notices;
use crate::pack_tools;
use crate::workspace;
use anyhow::{Context, Result, ensure};
use object::LittleEndian;
use object::pe::IMAGE_SUBSYSTEM_WINDOWS_CUI;
use object::read::pe::{ImageNtHeaders, ImageOptionalHeader, PeFile64};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

const EXE: &str = "roughcut.exe";
const BUNDLED: [&str; 3] = ["ffmpeg.exe", "ffprobe.exe", "libmpv-2.dll"];
const PARTS_OF_THE_VISUAL_C_RUNTIME: [&str; 4] = ["vcruntime", "msvcp", "concrt", "vccorlib"];
const PARTS_OF_THE_C_RUNTIME_OF_WINDOWS: [&str; 2] = ["api-ms-win-crt-", "ucrtbase"];
const NEEDED_BUT_NOT_PART_OF_WINDOWS: [&str; 1] = ["vulkan-1.dll"];
const PART_OF_WINDOWS_10: [&str; 44] = [
    "advapi32.dll",
    "avicap32.dll",
    "avrt.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "combase.dll",
    "comctl32.dll",
    "comdlg32.dll",
    "crypt32.dll",
    "d2d1.dll",
    "d3d11.dll",
    "d3d12.dll",
    "d3dcompiler_47.dll",
    "dcomp.dll",
    "dwmapi.dll",
    "dwrite.dll",
    "dxgi.dll",
    "gdi32.dll",
    "imm32.dll",
    "iphlpapi.dll",
    "kernel32.dll",
    "mmdevapi.dll",
    "msimg32.dll",
    "ncrypt.dll",
    "normaliz.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleaut32.dll",
    "opengl32.dll",
    "powrprof.dll",
    "propsys.dll",
    "secur32.dll",
    "setupapi.dll",
    "shcore.dll",
    "shell32.dll",
    "shlwapi.dll",
    "uiautomationcore.dll",
    "user32.dll",
    "userenv.dll",
    "uxtheme.dll",
    "version.dll",
    "winmm.dll",
    "wldap32.dll",
    "ws2_32.dll",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imports {
    pub at_start: BTreeSet<String>,
    pub at_first_use: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundled {
    pub name: String,
    pub imports: Imports,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judged {
    pub failures: Vec<String>,
    pub needs_the_pc_has_to_meet: Vec<String>,
}

fn begins_with_one_of(dll: &str, beginnings: &[&str]) -> bool {
    let dll = dll.to_ascii_lowercase();
    beginnings
        .iter()
        .any(|beginning| dll.starts_with(beginning))
}

pub fn is_part_of_windows(dll: &str) -> bool {
    let dll = dll.to_ascii_lowercase();
    if begins_with_one_of(&dll, &PARTS_OF_THE_VISUAL_C_RUNTIME)
        || begins_with_one_of(&dll, &PARTS_OF_THE_C_RUNTIME_OF_WINDOWS)
    {
        return false;
    }
    dll.starts_with("api-ms-win-")
        || dll.starts_with("ext-ms-")
        || PART_OF_WINDOWS_10.contains(&dll.as_str())
}

fn same_file(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}

pub fn judge(exe: &Imports, bundled: &[Bundled]) -> Judged {
    let is_in_the_bundle = |dll: &str| bundled.iter().any(|file| same_file(&file.name, dll));
    let mut judged = Judged::default();
    for dll in &exe.at_start {
        if !is_part_of_windows(dll) {
            judged.failures.push(format!(
                "the exe needs {dll} at its start, before anything is unpacked, and that is not \
                 part of Windows"
            ));
        }
    }
    for dll in &exe.at_first_use {
        if !is_part_of_windows(dll) && !is_in_the_bundle(dll) {
            judged.failures.push(format!(
                "the exe loads {dll} at its first use, and that is neither part of Windows nor in \
                 the bundle"
            ));
        }
    }
    for file in bundled {
        for dll in file
            .imports
            .at_start
            .iter()
            .chain(&file.imports.at_first_use)
        {
            if is_part_of_windows(dll)
                || begins_with_one_of(dll, &PARTS_OF_THE_C_RUNTIME_OF_WINDOWS)
                || is_in_the_bundle(dll)
            {
                continue;
            }
            let known = NEEDED_BUT_NOT_PART_OF_WINDOWS
                .iter()
                .any(|known| same_file(known, dll));
            if known {
                judged.needs_the_pc_has_to_meet.push(format!(
                    "{} needs {dll}, which is not part of Windows; graphics drivers install it",
                    file.name
                ));
            } else {
                judged.failures.push(format!(
                    "{} in the bundle needs {dll}, which is neither part of Windows nor in the \
                     bundle",
                    file.name
                ));
            }
        }
    }
    judged
}

pub fn imports_of(pe: &[u8]) -> Result<Imports> {
    let file = PeFile64::parse(pe).context("not a 64-bit Windows program or DLL")?;
    let mut imports = Imports::default();
    if let Some(table) = file.import_table().context("reading the import table")? {
        let mut descriptors = table.descriptors()?;
        while let Some(descriptor) = descriptors.next()? {
            let name = table.name(descriptor.name.get(LittleEndian))?;
            imports
                .at_start
                .insert(String::from_utf8_lossy(name).into_owned());
        }
    }
    let delayed = file
        .data_directories()
        .delay_load_import_table(pe, &file.section_table())
        .context("reading the table of DLLs loaded at first use")?;
    if let Some(table) = delayed {
        let mut descriptors = table.descriptors()?;
        while let Some(descriptor) = descriptors.next()? {
            let name = table.name(descriptor.dll_name_rva.get(LittleEndian))?;
            imports
                .at_first_use
                .insert(String::from_utf8_lossy(name).into_owned());
        }
    }
    Ok(imports)
}

pub fn opens_a_console(pe: &[u8]) -> Result<bool> {
    let file = PeFile64::parse(pe).context("not a 64-bit Windows program or DLL")?;
    Ok(file.nt_headers().optional_header().subsystem() == IMAGE_SUBSYSTEM_WINDOWS_CUI)
}

pub fn run() -> Result<ExitCode> {
    let root = workspace::root()?;
    fetch_tools::run()?;
    pack_tools::run()?;
    let notices = notices::write_notices()?;

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .current_dir(&root)
        .args([
            "build",
            "--release",
            "-p",
            "roughcut",
            "--features",
            "bundled-tools",
        ])
        .status()
        .context("running cargo build")?;
    ensure!(built.success(), "the release build failed");

    let dist = root.join("dist");
    fs::create_dir_all(&dist)?;
    let exe = dist.join(EXE);
    fs::copy(root.join("target").join("release").join(EXE), &exe).context("copying the exe")?;
    fs::copy(&notices, dist.join(notices::NOTICES_FILE)).context("copying the notices")?;
    let bytes = fs::metadata(&exe)?.len();
    println!(
        "dist: {} ({bytes} bytes, {} MB)",
        exe.display(),
        bytes >> 20
    );
    check_imports(&exe)
}

pub fn check_imports(exe: &Path) -> Result<ExitCode> {
    let read = |file: &Path| -> Result<Imports> {
        imports_of(&fs::read(file).with_context(|| format!("reading {}", file.display()))?)
            .with_context(|| format!("reading what {} imports", file.display()))
    };
    let of_the_exe = read(exe)?;
    let shows_a_console_beside_its_window = opens_a_console(&fs::read(exe)?)?;
    let tools = fetch_tools::tools_folder()?;
    let bundled = BUNDLED
        .iter()
        .map(|name| {
            Ok(Bundled {
                name: (*name).to_owned(),
                imports: read(&tools.join(name))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    println!(
        "check-imports: the exe needs {} DLLs at its start and loads {} at first use: {}",
        of_the_exe.at_start.len(),
        of_the_exe.at_first_use.len(),
        of_the_exe
            .at_first_use
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    );
    let judged = judge(&of_the_exe, &bundled);
    for need in &judged.needs_the_pc_has_to_meet {
        println!("check-imports: {need}");
    }
    if shows_a_console_beside_its_window {
        eprintln!(
            "check-imports: the exe is built as a console program, so Windows opens a console \
             window beside its own; a release build must not be"
        );
        return Ok(ExitCode::FAILURE);
    }
    if judged.failures.is_empty() {
        println!("check-imports: passed");
        return Ok(ExitCode::SUCCESS);
    }
    for failure in &judged.failures {
        eprintln!("check-imports: {failure}");
    }
    eprintln!(
        "check-imports: failed. Is `+crt-static` still set in .cargo/config.toml, and is every \
         DLL named here checked against Windows 10 before it is added to the list?"
    );
    Ok(ExitCode::FAILURE)
}

#[cfg(test)]
mod tests {
    use super::{Bundled, Imports, Judged, is_part_of_windows, judge, opens_a_console};
    use std::collections::BTreeSet;

    fn names(dlls: &[&str]) -> BTreeSet<String> {
        dlls.iter().map(|dll| (*dll).to_owned()).collect()
    }

    fn exe(at_start: &[&str], at_first_use: &[&str]) -> Imports {
        Imports {
            at_start: names(at_start),
            at_first_use: names(at_first_use),
        }
    }

    fn bundled(name: &str, at_start: &[&str]) -> Bundled {
        Bundled {
            name: name.to_owned(),
            imports: exe(at_start, &[]),
        }
    }

    const NOTHING: [&str; 0] = [];

    #[test]
    fn an_exe_that_plays_sound_through_windows_audio_dll_passes() {
        let judged = judge(
            &exe(&["KERNEL32.dll", "MMDevAPI.dll", "ole32.dll"], &[]),
            &[],
        );

        assert_eq!(judged, Judged::default());
        assert!(is_part_of_windows("mmdevapi.dll"));
    }

    #[test]
    fn an_exe_that_needs_the_c_runtime_as_a_dll_fails() {
        let judged = judge(
            &exe(
                &["VCRUNTIME140.dll", "api-ms-win-crt-runtime-l1-1-0.dll"],
                &[],
            ),
            &[],
        );

        assert_eq!(judged.failures.len(), 2, "{judged:?}");
        assert!(judged.failures[0].contains("VCRUNTIME140.dll"));
        assert!(!is_part_of_windows("ucrtbase.dll"));
    }

    #[test]
    fn a_dll_loaded_at_first_use_passes_when_it_is_in_the_bundle() {
        let judged = judge(
            &exe(&["kernel32.dll"], &["libmpv-2.dll"]),
            &[bundled("libmpv-2.dll", &["kernel32.dll"])],
        );

        assert_eq!(judged, Judged::default());
    }

    #[test]
    fn a_dll_loaded_at_first_use_that_is_missing_from_the_bundle_fails() {
        let judged = judge(&exe(&["kernel32.dll"], &["libmpv-2.dll"]), &[]);

        assert_eq!(
            judged.failures,
            [
                "the exe loads libmpv-2.dll at its first use, and that is neither part of Windows nor in the bundle"
            ]
        );
    }

    #[test]
    fn a_dll_that_is_in_the_bundle_but_needed_at_start_fails() {
        let judged = judge(
            &exe(&["libmpv-2.dll"], &[]),
            &[bundled("libmpv-2.dll", &NOTHING)],
        );

        assert_eq!(
            judged.failures,
            [
                "the exe needs libmpv-2.dll at its start, before anything is unpacked, and that is not part of Windows"
            ]
        );
    }

    #[test]
    fn a_bundled_dll_that_needs_vulkan_is_told_as_a_need_the_pc_has_to_meet() {
        let judged = judge(
            &exe(&["kernel32.dll"], &["libmpv-2.dll"]),
            &[bundled("libmpv-2.dll", &["KERNEL32.dll", "vulkan-1.dll"])],
        );

        assert_eq!(judged.failures, NOTHING);
        assert_eq!(
            judged.needs_the_pc_has_to_meet,
            [
                "libmpv-2.dll needs vulkan-1.dll, which is not part of Windows; graphics drivers install it"
            ]
        );
    }

    #[test]
    fn a_bundled_file_that_needs_anything_else_windows_does_not_ship_fails() {
        let judged = judge(
            &exe(&["kernel32.dll"], &[]),
            &[bundled("ffmpeg.exe", &["kernel32.dll", "avcodec-62.dll"])],
        );

        assert_eq!(
            judged.failures,
            [
                "ffmpeg.exe in the bundle needs avcodec-62.dll, which is neither part of Windows nor in the bundle"
            ]
        );
    }

    #[test]
    fn a_bundled_program_may_use_the_c_runtime_that_is_part_of_windows() {
        let judged = judge(
            &exe(&["kernel32.dll"], &[]),
            &[bundled(
                "ffmpeg.exe",
                &["api-ms-win-crt-runtime-l1-1-0.dll", "ucrtbase.dll"],
            )],
        );

        assert_eq!(judged, Judged::default());
    }

    #[test]
    fn a_bundled_program_that_needs_the_visual_c_runtime_fails() {
        let judged = judge(
            &exe(&["kernel32.dll"], &[]),
            &[bundled("ffmpeg.exe", &["VCRUNTIME140.dll", "MSVCP140.dll"])],
        );

        assert_eq!(judged.failures.len(), 2, "{judged:?}");
    }

    #[test]
    fn what_the_pinned_tools_need_of_windows_is_part_of_windows() {
        for dll in [
            "AVICAP32.dll",
            "AVRT.dll",
            "IPHLPAPI.DLL",
            "Normaliz.dll",
            "WLDAP32.dll",
            "MSIMG32.dll",
        ] {
            assert!(is_part_of_windows(dll), "{dll}");
        }
    }

    #[test]
    fn a_program_built_for_the_console_is_told_apart_from_one_built_for_windows() {
        let this_test_program = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let the_file_manager_of_windows = std::fs::read(r"C:\Windows\explorer.exe").unwrap();

        assert!(opens_a_console(&this_test_program).unwrap());
        assert!(!opens_a_console(&the_file_manager_of_windows).unwrap());
    }

    #[test]
    fn a_dll_new_to_this_list_is_not_taken_for_part_of_windows() {
        assert!(!is_part_of_windows("some-new-windows-11-only.dll"));
        assert!(is_part_of_windows("api-ms-win-core-synch-l1-2-0.dll"));
        assert!(is_part_of_windows("USER32.dll"));
    }
}

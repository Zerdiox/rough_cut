use anyhow::{Context, Result, bail};
use proc_macro2::{LexError, TokenStream, TokenTree};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::str::FromStr;

const CRATE_THAT_MAY_CONTAIN_UNSAFE: &str = "rc-platform";
const THE_BAN_ON_UNSAFE: &str = "unsafe_code";
const WHAT_KEEPS_THE_BAN: &str = "forbid";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Platform,
    Player,
    Tools,
    Exe,
    Xtask,
}

fn role(name: &str) -> Option<Role> {
    Some(match name {
        "rc-platform" => Role::Platform,
        "rc-player" => Role::Player,
        "rc-tools" => Role::Tools,
        "roughcut" => Role::Exe,
        "xtask" => Role::Xtask,
        _ => return None,
    })
}

fn may_depend_on(from: Role, to: Role) -> bool {
    match from {
        Role::Platform | Role::Xtask => false,
        Role::Player => to == Role::Platform,
        Role::Tools => to == Role::Player,
        Role::Exe => matches!(to, Role::Platform | Role::Player | Role::Tools),
    }
}

fn may_use_the_window_toolkit(role: Role) -> bool {
    matches!(role, Role::Platform | Role::Exe)
}

fn is_the_window_toolkit(name: &str) -> bool {
    name == "slint" || name == "slint-build" || name.starts_with("i-slint")
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
    resolve: Option<Resolve>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    id: String,
    manifest_path: PathBuf,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<NodeDep>,
}

#[derive(Deserialize)]
struct NodeDep {
    pkg: String,
    dep_kinds: Vec<DepKind>,
}

#[derive(Deserialize)]
struct DepKind {
    kind: Option<String>,
}

pub struct SourceFile {
    pub path: String,
    pub text: String,
}

pub fn run() -> Result<ExitCode> {
    let violations = violations()?;
    if violations.is_empty() {
        println!("check-deps: ok");
        return Ok(ExitCode::SUCCESS);
    }
    for violation in &violations {
        eprintln!("check-deps: {violation}");
    }
    Ok(ExitCode::FAILURE)
}

pub fn violations() -> Result<Vec<String>> {
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let answered = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--locked"])
        .output()
        .context("running cargo metadata")?;
    if !answered.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&answered.stderr)
        );
    }
    let metadata = std::str::from_utf8(&answered.stdout)?;
    let mut violations = check(metadata)?;
    for member in members_of(metadata)? {
        let manifest = fs::read_to_string(&member.manifest_path)
            .with_context(|| format!("reading {}", member.manifest_path.display()))?;
        let sources = sources_beside(&member.manifest_path)?;
        violations.extend(where_unsafe_is_let_in(&member.name, &manifest, &sources));
    }
    Ok(violations)
}

struct Member {
    name: String,
    manifest_path: PathBuf,
}

fn members_of(metadata_json: &str) -> Result<Vec<Member>> {
    let metadata: Metadata =
        serde_json::from_str(metadata_json).context("parsing cargo metadata")?;
    let members: BTreeSet<&str> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    Ok(metadata
        .packages
        .iter()
        .filter(|package| members.contains(package.id.as_str()))
        .map(|package| Member {
            name: package.name.clone(),
            manifest_path: package.manifest_path.clone(),
        })
        .collect())
}

fn sources_beside(manifest: &Path) -> Result<Vec<SourceFile>> {
    let folder = manifest
        .parent()
        .with_context(|| format!("{} lies in no folder", manifest.display()))?;
    let mut found = Vec::new();
    let build_script = folder.join("build.rs");
    if build_script.is_file() {
        found.push(read(&build_script)?);
    }
    collect_rust_files(&folder.join("src"), &mut found)?;
    Ok(found)
}

fn collect_rust_files(folder: &Path, found: &mut Vec<SourceFile>) -> Result<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(folder).with_context(|| format!("listing {}", folder.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            collect_rust_files(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(read(&path)?);
        }
    }
    Ok(())
}

fn read(file: &Path) -> Result<SourceFile> {
    Ok(SourceFile {
        path: file.display().to_string(),
        text: fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?,
    })
}

pub fn check(metadata_json: &str) -> Result<Vec<String>> {
    let metadata: Metadata =
        serde_json::from_str(metadata_json).context("parsing cargo metadata")?;
    let resolve = metadata
        .resolve
        .context("cargo metadata has no resolve graph")?;
    let names: HashMap<&str, &str> = metadata
        .packages
        .iter()
        .map(|package| (package.id.as_str(), package.name.as_str()))
        .collect();
    let nodes: HashMap<&str, &Node> = resolve
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), node))
        .collect();
    let members: BTreeSet<&str> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();

    let mut violations = Vec::new();
    for &member in &members {
        let from = name_of(&names, member);
        let Some(from_role) = role(from) else {
            violations.push(format!(
                "`{from}` is not in the dependency rule table (default deny)"
            ));
            continue;
        };
        let Some(node) = nodes.get(member) else {
            continue;
        };
        for dependency in &node.deps {
            let to = name_of(&names, &dependency.pkg);
            for kind in &dependency.dep_kinds {
                let kind = kind.kind.as_deref().unwrap_or("normal");
                if members.contains(dependency.pkg.as_str()) {
                    if !role(to).is_some_and(|to_role| may_depend_on(from_role, to_role)) {
                        violations.push(format!("`{from}` may not depend on `{to}` ({kind})"));
                    }
                } else if is_the_window_toolkit(to) && !may_use_the_window_toolkit(from_role) {
                    violations.push(format!(
                        "`{from}` may not depend on the window toolkit `{to}` ({kind})"
                    ));
                }
            }
        }
    }
    Ok(violations)
}

pub fn where_unsafe_is_let_in(name: &str, manifest: &str, sources: &[SourceFile]) -> Vec<String> {
    let mut violations = Vec::new();
    if !takes_the_workspace_lints(manifest) {
        violations.push(format!(
            "`{name}` does not take the workspace's lints, which ban unsafe code"
        ));
    }
    if name == CRATE_THAT_MAY_CONTAIN_UNSAFE {
        return violations;
    }
    for source in sources {
        match lines_that_let_unsafe_in(&source.text) {
            Ok(lines) => violations.extend(lines.into_iter().map(|line| {
                format!(
                    "`{name}` lets unsafe code in at {}:{line}; only \
                     `{CRATE_THAT_MAY_CONTAIN_UNSAFE}` may contain it",
                    source.path
                )
            })),
            Err(unreadable) => violations.push(format!(
                "`{name}` has {}, which could not be read as Rust: {unreadable}",
                source.path
            )),
        }
    }
    violations
}

fn takes_the_workspace_lints(manifest: &str) -> bool {
    let mut lines = manifest.lines().map(str::trim);
    lines.any(|line| line == "[lints]")
        && lines
            .take_while(|line| !line.starts_with('['))
            .any(|line| line.replace(' ', "") == "workspace=true")
}

fn lines_that_let_unsafe_in(text: &str) -> Result<Vec<usize>, LexError> {
    let mut lines = Vec::new();
    collect_lines_that_let_unsafe_in(TokenStream::from_str(text)?, None, &mut lines);
    lines.dedup();
    Ok(lines)
}

fn collect_lines_that_let_unsafe_in(
    tokens: TokenStream,
    said_before_the_group: Option<&str>,
    lines: &mut Vec<usize>,
) {
    let mut word_before = None;
    for token in tokens {
        match token {
            TokenTree::Ident(word) => {
                let said = word.to_string();
                let keeps_the_ban = said_before_the_group == Some(WHAT_KEEPS_THE_BAN);
                if said == "unsafe" || (said == THE_BAN_ON_UNSAFE && !keeps_the_ban) {
                    lines.push(word.span().start().line);
                }
                word_before = Some(said);
            }
            TokenTree::Group(group) => {
                collect_lines_that_let_unsafe_in(group.stream(), word_before.as_deref(), lines);
                word_before = None;
            }
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

fn name_of<'a>(names: &HashMap<&str, &'a str>, id: &'a str) -> &'a str {
    names.get(id).copied().unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::{SourceFile, check, where_unsafe_is_let_in};
    use serde_json::{Value, json};

    type Edge<'a> = (&'a str, &'a str, Option<&'a str>);

    const WORKSPACE: &[&str] = &["rc-platform", "rc-player", "rc-tools", "roughcut", "xtask"];
    const TAKES_THE_WORKSPACE_LINTS: &str =
        "[package]\nname = \"x\"\n\n[lints]\nworkspace = true\n";

    fn metadata(members: &[&str], externals: &[&str], edges: &[Edge]) -> String {
        let id_of = |name: &str| {
            if members.contains(&name) {
                format!("path+file:///ws/{name}#{name}@0.1.0")
            } else {
                format!("registry+https://github.com/rust-lang/crates.io-index#{name}@1.0.0")
            }
        };
        let all: Vec<&str> = members.iter().chain(externals).copied().collect();
        let packages: Vec<Value> = all
            .iter()
            .map(|name| {
                json!({
                    "name": name,
                    "id": id_of(name),
                    "manifest_path": format!("/ws/{name}/Cargo.toml"),
                })
            })
            .collect();
        let nodes: Vec<Value> = all
            .iter()
            .map(|name| {
                let dependencies: Vec<Value> = edges
                    .iter()
                    .filter(|(from, _, _)| from == name)
                    .map(|(_, to, kind)| {
                        json!({ "pkg": id_of(to), "dep_kinds": [{ "kind": kind, "target": null }] })
                    })
                    .collect();
                json!({ "id": id_of(name), "deps": dependencies })
            })
            .collect();
        json!({
            "packages": packages,
            "workspace_members": members.iter().map(|member| id_of(member)).collect::<Vec<_>>(),
            "resolve": { "nodes": nodes, "root": null },
            "version": 1,
        })
        .to_string()
    }

    fn violations(members: &[&str], externals: &[&str], edges: &[Edge]) -> Vec<String> {
        check(&metadata(members, externals, edges)).unwrap()
    }

    fn source(text: &str) -> Vec<SourceFile> {
        vec![SourceFile {
            path: "src/lib.rs".to_owned(),
            text: text.to_owned(),
        }]
    }

    #[test]
    fn the_graph_roughcut_has_passes() {
        let found = violations(
            WORKSPACE,
            &[
                "slint",
                "slint-build",
                "i-slint-backend-testing",
                "serde",
                "anyhow",
            ],
            &[
                ("rc-platform", "slint", None),
                ("rc-player", "rc-platform", None),
                ("rc-tools", "rc-player", None),
                ("rc-tools", "serde", None),
                ("roughcut", "rc-platform", None),
                ("roughcut", "rc-player", None),
                ("roughcut", "rc-tools", None),
                ("roughcut", "rc-player", Some("dev")),
                ("roughcut", "slint", None),
                ("roughcut", "slint-build", Some("build")),
                ("roughcut", "i-slint-backend-testing", Some("dev")),
                ("xtask", "anyhow", None),
            ],
        );

        assert_eq!(found, [""; 0]);
    }

    #[test]
    fn a_crate_the_table_does_not_know_is_denied() {
        let found = violations(&["rc-platform", "rc-mystery"], &[], &[]);

        assert_eq!(
            found,
            ["`rc-mystery` is not in the dependency rule table (default deny)"]
        );
    }

    #[test]
    fn the_player_may_not_depend_on_the_window_toolkit() {
        let found = violations(
            WORKSPACE,
            &["slint", "i-slint-backend-testing"],
            &[
                ("rc-player", "slint", None),
                ("rc-player", "i-slint-backend-testing", Some("dev")),
            ],
        );

        assert_eq!(
            found,
            [
                "`rc-player` may not depend on the window toolkit `slint` (normal)",
                "`rc-player` may not depend on the window toolkit `i-slint-backend-testing` (dev)",
            ]
        );
    }

    #[test]
    fn the_tools_and_the_developer_commands_may_not_depend_on_the_window_toolkit_either() {
        let found = violations(
            WORKSPACE,
            &["slint"],
            &[("rc-tools", "slint", None), ("xtask", "slint", None)],
        );

        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn the_platform_crate_depends_on_no_other_crate_of_the_workspace() {
        let found = violations(WORKSPACE, &[], &[("rc-platform", "rc-player", None)]);

        assert_eq!(
            found,
            ["`rc-platform` may not depend on `rc-player` (normal)"]
        );
    }

    #[test]
    fn the_player_uses_the_platform_but_neither_the_tools_nor_the_exe() {
        let found = violations(
            WORKSPACE,
            &[],
            &[
                ("rc-player", "rc-platform", None),
                ("rc-player", "rc-tools", None),
                ("rc-player", "roughcut", Some("dev")),
            ],
        );

        assert_eq!(
            found,
            [
                "`rc-player` may not depend on `rc-tools` (normal)",
                "`rc-player` may not depend on `roughcut` (dev)",
            ]
        );
    }

    #[test]
    fn the_tools_use_the_player_but_neither_the_platform_nor_the_exe() {
        let found = violations(
            WORKSPACE,
            &[],
            &[
                ("rc-tools", "rc-player", None),
                ("rc-tools", "rc-platform", None),
                ("rc-tools", "roughcut", None),
            ],
        );

        assert_eq!(
            found,
            [
                "`rc-tools` may not depend on `rc-platform` (normal)",
                "`rc-tools` may not depend on `roughcut` (normal)",
            ]
        );
    }

    #[test]
    fn the_developer_commands_depend_on_no_crate_of_the_workspace_and_none_on_them() {
        let found = violations(
            WORKSPACE,
            &[],
            &[("xtask", "rc-tools", None), ("roughcut", "xtask", None)],
        );

        assert_eq!(
            found,
            [
                "`roughcut` may not depend on `xtask` (normal)",
                "`xtask` may not depend on `rc-tools` (normal)",
            ]
        );
    }

    #[test]
    fn a_crate_outside_the_platform_crate_that_allows_unsafe_is_denied() {
        for letting_it_in in [
            "#![allow(unsafe_code)]",
            "#[expect(unsafe_code, reason = \"just this once\")]\nmod fast;",
            "fn read(at: *const u8) -> u8 {\n    unsafe { *at }\n}",
            "unsafe impl Send for Handle {}",
        ] {
            let found = where_unsafe_is_let_in(
                "rc-player",
                TAKES_THE_WORKSPACE_LINTS,
                &source(letting_it_in),
            );

            assert_eq!(found.len(), 1, "{letting_it_in}: {found:?}");
            assert!(found[0].contains("rc-player") && found[0].contains("src/lib.rs"));
        }
    }

    #[test]
    fn the_line_that_lets_unsafe_in_is_named() {
        let found = where_unsafe_is_let_in(
            "rc-tools",
            TAKES_THE_WORKSPACE_LINTS,
            &source("fn safe() {}\n\n#[allow(unsafe_code)]\nfn not_safe() {}\n"),
        );

        assert_eq!(
            found,
            ["`rc-tools` lets unsafe code in at src/lib.rs:3; only `rc-platform` may contain it"]
        );
    }

    #[test]
    fn forbidding_unsafe_or_writing_of_it_in_other_words_lets_nothing_in() {
        let found = where_unsafe_is_let_in(
            "roughcut",
            TAKES_THE_WORKSPACE_LINTS,
            &source(
                "#![forbid(unsafe_code)]\n#[forbid(unsafe_code)]\nmod app;\nconst SAID: &str = \"nothing is freed unsafely\";\nconst WORD: &str = \"unsafe\";\n// unsafe in a comment\n",
            ),
        );

        assert_eq!(found, [""; 0]);
    }

    #[test]
    fn a_source_that_cannot_be_read_as_rust_is_denied() {
        let found =
            where_unsafe_is_let_in("rc-tools", TAKES_THE_WORKSPACE_LINTS, &source("fn open( {"));

        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].starts_with("`rc-tools` has src/lib.rs, which could not be read as Rust"));
    }

    #[test]
    fn the_platform_crate_may_contain_unsafe() {
        let found = where_unsafe_is_let_in(
            "rc-platform",
            TAKES_THE_WORKSPACE_LINTS,
            &source(
                "#![expect(unsafe_code, reason = \"libmpv is C\")]\nfn call() { unsafe { go() } }",
            ),
        );

        assert_eq!(found, [""; 0]);
    }

    #[test]
    fn a_crate_that_does_not_take_the_workspace_lints_is_denied() {
        for manifest in [
            "[package]\nname = \"rc-tools\"\n",
            "[package]\nname = \"rc-tools\"\n\n[lints.rust]\nunsafe_code = \"allow\"\n",
            "[package]\nname = \"rc-tools\"\n\n[lints]\n\n[features]\nworkspace = true\n",
        ] {
            let found = where_unsafe_is_let_in("rc-tools", manifest, &[]);

            assert_eq!(
                found,
                ["`rc-tools` does not take the workspace's lints, which ban unsafe code"],
                "{manifest}"
            );
        }
    }

    #[test]
    fn the_platform_crate_takes_the_workspace_lints_too() {
        let found =
            where_unsafe_is_let_in("rc-platform", "[package]\nname = \"rc-platform\"\n", &[]);

        assert_eq!(
            found,
            ["`rc-platform` does not take the workspace's lints, which ban unsafe code"]
        );
    }
}

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub const FOLDER_VARIABLE: &str = "ROUGHCUT_TOOLS";
const WHERE_THE_DEVELOPER_COMMAND_PUTS_THEM: &str = "../../target/tools";

pub fn in_development() -> PathBuf {
    named_or_fetched(env::var_os(FOLDER_VARIABLE).as_deref())
}

pub fn named_or_fetched(named: Option<&OsStr>) -> PathBuf {
    match named.filter(|named| !named.is_empty()) {
        Some(named) => PathBuf::from(named),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join(WHERE_THE_DEVELOPER_COMMAND_PUTS_THEM),
    }
}

#[cfg(test)]
mod tests {
    use super::named_or_fetched;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn a_folder_that_is_named_is_where_the_tools_are_taken_from() {
        assert_eq!(
            named_or_fetched(Some(OsStr::new("D:/tools"))),
            PathBuf::from("D:/tools")
        );
    }

    #[test]
    fn without_a_name_the_tools_are_taken_from_where_the_developer_command_fetched_them() {
        for unnamed in [None, Some(OsStr::new(""))] {
            let folder = named_or_fetched(unnamed);

            assert!(folder.ends_with("target/tools"), "{}", folder.display());
            assert!(folder.is_absolute(), "{}", folder.display());
        }
    }
}

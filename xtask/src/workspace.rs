use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

pub fn root() -> Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .context("xtask lies in no folder of the workspace")
}

//! Small, independent text preferences. Replace a file only after the complete
//! new value has reached disk, including when the target already exists.
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub fn path(name: &str) -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("ShareY").join(name))
}

pub fn save(path: &Path, value: &str) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut file = NamedTempFile::new_in(dir)?;
    writeln!(file, "{value}")?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

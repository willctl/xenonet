//! Walking a folder one name at a time without following a link (the apply's
//! way to a destination). Not built yet.

use std::path::Path;

/// A folder's device and inode.
pub type Ident = (u64, u64);

#[derive(Debug)]
pub struct WalkError(pub String);

impl std::fmt::Display for WalkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// An open folder.
#[derive(Debug)]
pub struct Dir;

impl Dir {
    pub fn open_root(_path: &Path) -> std::io::Result<Dir> {
        Err(std::io::Error::other("not built yet"))
    }

    pub fn sub(&self, _name: &str) -> std::io::Result<Dir> {
        Err(std::io::Error::other("not built yet"))
    }

    pub fn ident(&self) -> std::io::Result<Ident> {
        Err(std::io::Error::other("not built yet"))
    }

    pub fn walk(&self, _names: &[&str], _protected: &[Ident], _make: bool) -> Result<Dir, WalkError> {
        Err(WalkError("not built yet".into()))
    }
}

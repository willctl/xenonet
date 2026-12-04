//! Walking a folder one name at a time without following a link: the way
//! the apply reaches a destination in the person's project folder.
//!
//! Each step opens one name relative to the folder before it (`openat`)
//! with `O_NOFOLLOW`, so a link anywhere on the way is an error, not a
//! detour, and a name swapped for a link between the check and the write
//! cannot lead out of the folder. A folder on the way whose device and inode
//! are a protected one's is refused whatever it is called, which covers the
//! letter case and Unicode forms a case-insensitive volume folds together.
//!
//! One name per step is as strict as `openat2` with `RESOLVE_BENEATH |
//! RESOLVE_NO_SYMLINKS`, and the same code runs on macOS and Linux.

#![expect(
    unsafe_code,
    reason = "openat, mkdirat, fstatat, renameat and unlinkat have no std form that takes a folder's descriptor; each call passes a NUL-free C string and checks its result"
)]

use std::ffi::CString;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// A folder's device and inode.
pub type Ident = (u64, u64);

/// Why a path could not be walked, in words for the person.
#[derive(Debug, PartialEq, Eq)]
pub struct WalkError {
    pub why: String,
    /// A folder on the way is not there (when none was to be made).
    pub missing: bool,
}

impl std::fmt::Display for WalkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl WalkError {
    fn said(why: String) -> Self {
        Self { why, missing: false }
    }
}

/// What a name is, without following it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Is {
    File,
    Folder,
    Link,
    Other,
}

/// What `stat` found of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    pub is: Is,
    pub ident: Ident,
    /// The permission bits (`st_mode & 0o7777`).
    pub mode: u32,
}

/// An open folder.
#[derive(Debug)]
pub struct Dir {
    fd: OwnedFd,
}

/// One name: not empty, not `.` or `..`, and no `/` or NUL.
fn one_name(name: &str) -> std::io::Result<CString> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{name:?} is not one name")));
    }
    CString::new(name).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "a name has a NUL"))
}

fn check(code: libc::c_int) -> std::io::Result<libc::c_int> {
    if code < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(code)
    }
}

impl Dir {
    /// The folder at `path`, not itself a link (the folders above it are
    /// the path's own: the caller passes the canonical one).
    pub fn open_root(path: &Path) -> std::io::Result<Dir> {
        let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path)?;
        Ok(Dir { fd: OwnedFd::from(file) })
    }

    /// Another handle on the same folder.
    #[must_use]
    pub fn try_clone(&self) -> Dir {
        Dir { fd: self.fd.try_clone().expect("a descriptor can be duplicated") }
    }

    fn raw(&self) -> RawFd {
        self.fd.as_raw_fd()
    }

    fn open_at(&self, name: &str, flags: libc::c_int, mode: libc::mode_t) -> std::io::Result<OwnedFd> {
        let c = one_name(name)?;
        // SAFETY: `c` is a NUL-terminated string that lives through the call, the
        // descriptor is open, and a negative result is turned into the error.
        let fd = check(unsafe { libc::openat(self.raw(), c.as_ptr(), flags | libc::O_CLOEXEC, libc::c_uint::from(mode)) })?;
        // SAFETY: openat returned this descriptor and nothing else owns it.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// The folder `name` in this one, never a link.
    pub fn sub(&self, name: &str) -> std::io::Result<Dir> {
        self.open_at(name, libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW, 0).map(|fd| Dir { fd })
    }

    /// The folder `name` in this one, made (0755) when it isn't there, and
    /// whether this call made it.
    pub fn make_sub(&self, name: &str) -> std::io::Result<(Dir, bool)> {
        match self.sub(name) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let c = one_name(name)?;
                // SAFETY: as in `open_at`.
                let made = match check(unsafe { libc::mkdirat(self.raw(), c.as_ptr(), 0o755) }) {
                    Ok(_) => true,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
                    Err(e) => return Err(e),
                };
                self.sub(name).map(|d| (d, made))
            }
            other => other.map(|d| (d, false)),
        }
    }

    /// Removes the folder `name`, which must be empty.
    pub fn rmdir(&self, name: &str) -> std::io::Result<()> {
        let c = one_name(name)?;
        // SAFETY: as in `open_at`.
        check(unsafe { libc::unlinkat(self.raw(), c.as_ptr(), libc::AT_REMOVEDIR) }).map(|_| ())
    }

    /// Makes `to` a second name for the file `from`, both in this folder
    /// (a hard link; `to` must not exist, and a link `from` is not followed).
    pub fn link(&self, from: &str, to: &str) -> std::io::Result<()> {
        let (a, b) = (one_name(from)?, one_name(to)?);
        // SAFETY: as in `open_at`, for both names; flag 0 never follows a link at `from`.
        check(unsafe { libc::linkat(self.raw(), a.as_ptr(), self.raw(), b.as_ptr(), 0) }).map(|_| ())
    }

    /// Renames `from` to `to`, both in this folder, and fails when `to` is
    /// there: the kernel's own no-replace rename where there is one
    /// (`renameatx_np` with `RENAME_EXCL` on macOS, `renameat2` with
    /// `RENAME_NOREPLACE` on Linux), a hard link and an unlink where there
    /// is not (a volume that can't), which fails on an existing name too.
    pub fn rename_new(&self, from: &str, to: &str) -> std::io::Result<()> {
        let (a, b) = (one_name(from)?, one_name(to)?);
        #[cfg(target_os = "macos")]
        {
            // SAFETY: as in `open_at`, for both names.
            match check(unsafe { libc::renameatx_np(self.raw(), a.as_ptr(), self.raw(), b.as_ptr(), libc::RENAME_EXCL) }) {
                Ok(_) => return Ok(()),
                Err(e) if matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EINVAL)) => {}
                Err(e) => return Err(e),
            }
        }
        #[cfg(target_os = "linux")]
        {
            // SAFETY: as in `open_at`, for both names; the flags are one the kernel defines.
            let code = unsafe { libc::syscall(libc::SYS_renameat2, self.raw(), a.as_ptr(), self.raw(), b.as_ptr(), libc::RENAME_NOREPLACE) };
            if code == 0 {
                return Ok(());
            }
            let e = std::io::Error::last_os_error();
            if !matches!(e.raw_os_error(), Some(libc::ENOSYS | libc::EINVAL | libc::ENOTSUP)) {
                return Err(e);
            }
        }
        self.rename_by_link(from, to)
    }

    /// The no-replace rename with no kernel help: a hard link, then the old
    /// name removed. When the old name can't be removed the new one is taken
    /// out again, so a failed rename never leaves both names behind.
    fn rename_by_link(&self, from: &str, to: &str) -> std::io::Result<()> {
        self.link(from, to)?;
        #[cfg(test)]
        let gone = if FAIL_UNLINK_FROM.with(std::cell::Cell::get) { Err(std::io::Error::other("a fault the test put here")) } else { self.unlink(from) };
        #[cfg(not(test))]
        let gone = self.unlink(from);
        if let Err(e) = gone {
            let _ = self.unlink(to);
            return Err(e);
        }
        Ok(())
    }

    /// This folder's device and inode.
    pub fn ident(&self) -> std::io::Result<Ident> {
        let meta = File::from(self.fd.try_clone()?).metadata()?;
        Ok((meta.dev(), meta.ino()))
    }

    /// What `name` is in this folder, or None when there is no such name;
    /// a link is reported as a link, not followed.
    pub fn stat(&self, name: &str) -> std::io::Result<Option<Stat>> {
        let c = one_name(name)?;
        // SAFETY: a zeroed `stat` is a valid buffer for fstatat to fill.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: as in `open_at`, and `st` is a live buffer of the right type.
        match check(unsafe { libc::fstatat(self.raw(), c.as_ptr(), &raw mut st, libc::AT_SYMLINK_NOFOLLOW) }) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
        let is = match st.st_mode & libc::S_IFMT {
            libc::S_IFREG => Is::File,
            libc::S_IFDIR => Is::Folder,
            libc::S_IFLNK => Is::Link,
            _ => Is::Other,
        };
        #[cfg_attr(target_os = "linux", expect(clippy::useless_conversion, reason = "dev_t and mode_t are u64 and u32 on Linux, i32 and u16 on macOS"))]
        let (dev, mode) = (u64::try_from(st.st_dev).unwrap_or(0), u32::from(st.st_mode & 0o7777));
        Ok(Some(Stat { is, ident: (dev, st.st_ino), mode }))
    }

    /// The plain file `name`, opened to read, never a link or a special file.
    pub fn open_file(&self, name: &str) -> std::io::Result<File> {
        // Non-blocking, so a pipe someone left under the name doesn't hang the open.
        let file = File::from(self.open_at(name, libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK, 0)?);
        if file.metadata()?.is_file() {
            Ok(file)
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{name:?} is not a plain file")))
        }
    }

    /// A new file `name` to write, which must not exist (`mode` as asked,
    /// before the umask).
    pub fn create_new(&self, name: &str, mode: u32) -> std::io::Result<File> {
        self.open_at(name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW, mode as libc::mode_t).map(File::from)
    }

    /// Renames `from` to `to`, both in this folder, replacing a plain file.
    pub fn rename(&self, from: &str, to: &str) -> std::io::Result<()> {
        let (a, b) = (one_name(from)?, one_name(to)?);
        // SAFETY: as in `open_at`, for both names.
        check(unsafe { libc::renameat(self.raw(), a.as_ptr(), self.raw(), b.as_ptr()) }).map(|_| ())
    }

    /// Makes the link `name` in this folder, pointing at `target`.
    pub fn symlink(&self, target: &Path, name: &str) -> std::io::Result<()> {
        use std::os::unix::ffi::OsStrExt;
        let n = one_name(name)?;
        let t = CString::new(target.as_os_str().as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "a path has a NUL"))?;
        // SAFETY: as in `open_at`, for both strings.
        check(unsafe { libc::symlinkat(t.as_ptr(), self.raw(), n.as_ptr()) }).map(|_| ())
    }

    /// The names in this folder.
    pub fn names(&self) -> std::io::Result<Vec<String>> {
        // SAFETY: the descriptor is open, and a negative result is turned into the error.
        let fd = check(unsafe { libc::dup(self.raw()) })?;
        // SAFETY: `fd` is a descriptor this call owns; on success the stream owns it from here
        // and closes it with `closedir`, and on failure it is closed below.
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let e = std::io::Error::last_os_error();
            // SAFETY: `fd` is the duplicate made above, not taken by a stream.
            unsafe { libc::close(fd) };
            return Err(e);
        }
        let mut out = Vec::new();
        // SAFETY: `stream` is open until `closedir`; each entry is read before the next call.
        unsafe {
            libc::rewinddir(stream);
            loop {
                let entry = libc::readdir(stream);
                if entry.is_null() {
                    break;
                }
                let name = std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()).to_string_lossy().into_owned();
                if name != "." && name != ".." {
                    out.push(name);
                }
            }
            libc::closedir(stream);
        }
        Ok(out)
    }

    /// Removes `name` and everything under it, never following a link
    /// (a link is removed, not what it names).
    pub fn remove_all(&self, name: &str) -> std::io::Result<()> {
        match self.stat(name)? {
            None => Ok(()),
            Some(s) if s.is == Is::Folder => {
                let sub = self.sub(name)?;
                for n in sub.names()? {
                    sub.remove_all(&n)?;
                }
                self.rmdir(name)
            }
            Some(_) => self.unlink(name),
        }
    }

    /// Removes the file `name` (not a folder; a link is removed, not followed).
    pub fn unlink(&self, name: &str) -> std::io::Result<()> {
        let c = one_name(name)?;
        // SAFETY: as in `open_at`.
        check(unsafe { libc::unlinkat(self.raw(), c.as_ptr(), 0) }).map(|_| ())
    }

    /// Goes down `names` from this folder one at a time without following a
    /// link, and returns the folder it ends in (this one, for no names).
    /// A folder on the way whose device and inode are in `protected` is
    /// refused. With `make`, a folder that isn't there is made.
    ///
    /// `guard` names config folders (`.vscode`, or `.github/workflows` for
    /// one inside another) that are refused by identity at every depth: after
    /// each folder is opened, each guarded name is looked up beside it in the
    /// folder it came from, and the folder is refused when it is the same
    /// folder as one of them. A volume that reads `.vſcode` as `.vscode`
    /// gives both names one device and inode.
    pub fn walk(&self, names: &[&str], protected: &[Ident], make: bool, guard: &[&str]) -> Result<Dir, WalkError> {
        self.walk_made(names, protected, make, guard).map(|(dir, _)| dir)
    }

    /// [`Dir::walk`], and the folders this walk made, each as the folder it
    /// is in and its name, in the order made.
    /// A walk that fails takes the folders it made back out (those still empty).
    pub fn walk_made(&self, names: &[&str], protected: &[Ident], make: bool, guard: &[&str]) -> Result<(Dir, Vec<(Dir, String)>), WalkError> {
        let mut made: Vec<(Dir, String)> = Vec::new();
        match self.walk_into(names, protected, make, guard, &mut made) {
            Ok(dir) => Ok((dir, made)),
            Err(e) => {
                for (parent, name) in made.iter().rev() {
                    let _ = parent.rmdir(name);
                }
                Err(e)
            }
        }
    }

    fn walk_into(&self, names: &[&str], protected: &[Ident], make: bool, guard: &[&str], made: &mut Vec<(Dir, String)>) -> Result<Dir, WalkError> {
        let mut here = Dir { fd: self.fd.try_clone().map_err(|e| WalkError::said(e.to_string()))? };
        let mut above: Option<Dir> = None;
        let mut path = String::new();
        for name in names {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(name);
            let next = if make { here.make_sub(name) } else { here.sub(name).map(|d| (d, false)) };
            let (next, new) = next.map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => WalkError { why: format!("{path} is not a folder in your project"), missing: true },
                _ if matches!(e.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) => {
                    WalkError::said(format!("{path} is a link or not a folder in your project, and a link is never followed"))
                }
                _ => WalkError::said(format!("{path} could not be opened: {e}")),
            })?;
            if new {
                made.push((Dir { fd: here.fd.try_clone().map_err(|e| WalkError::said(e.to_string()))? }, (*name).to_owned()));
            }
            let id = next.ident().map_err(|e| WalkError::said(format!("{path} could not be read: {e}")))?;
            if protected.contains(&id) || here.is_guarded(above.as_ref(), id, guard) {
                return Err(WalkError::said(format!("{path} is a protected folder of your project (the same folder as one of its config folders, whatever its name)")));
            }
            above = Some(std::mem::replace(&mut here, next));
        }
        Ok(here)
    }

    /// Whether the folder with identity `next`, opened from this one, is a
    /// guarded one (see [`Dir::walk`]). `above` is the folder this one was
    /// opened from.
    fn is_guarded(&self, above: Option<&Dir>, next: Ident, guard: &[&str]) -> bool {
        let same = |dir: &Dir, name: &str, want: Ident| matches!(dir.stat(name), Ok(Some(s)) if s.is == Is::Folder && s.ident == want);
        guard.iter().any(|g| match g.split_once('/') {
            None => same(self, g, next),
            Some((outer, inner)) => above.zip(self.ident().ok()).is_some_and(|(up, me)| same(up, outer, me)) && same(self, inner, next),
        })
    }
}

/// An exclusive lock on a folder, held until this is dropped.
#[derive(Debug)]
pub struct FolderLock {
    _folder: File,
}

/// How long a lock is waited for before it counts as held. A process the
/// service forks in the moment a lock is open keeps a copy of its descriptor
/// until it runs its program, which closes it (close-on-exec): a lock just
/// let go can look held for that long, so a free one is never refused.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// An exclusive `flock` on `file`, waited for up to [`LOCK_WAIT`]: `Ok(None)`
/// when another holder still has it then.
fn flock_soon(file: File) -> std::io::Result<Option<FolderLock>> {
    let until = std::time::Instant::now() + LOCK_WAIT;
    loop {
        // SAFETY: the descriptor is open for the call; a failure is read from errno.
        match check(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }) {
            Ok(_) => return Ok(Some(FolderLock { _folder: file })),
            Err(e) if e.raw_os_error() == Some(libc::EWOULDBLOCK) => {
                if std::time::Instant::now() >= until {
                    return Ok(None);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e),
        }
    }
}

/// Takes an exclusive `flock` on the folder at `path` (not a link), waiting
/// at most two seconds: `Ok(None)` when another holder has it. The lock
/// goes when the returned value is dropped or the process ends.
pub fn lock_folder(path: &Path) -> std::io::Result<Option<FolderLock>> {
    let folder = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path)?;
    flock_soon(folder)
}

/// Takes an exclusive `flock` on the lock file at `path` (made private to
/// the person when it isn't there, never followed if it is a link), waiting
/// at most two seconds: `Ok(None)` when another holder has it.
pub fn lock_file(path: &Path) -> std::io::Result<Option<FolderLock>> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path)?;
    flock_soon(file)
}

/// `prefix` and 16 hex characters from the system's random numbers: a name
/// nobody can guess to put something there first.
pub fn random_name(prefix: &str) -> String {
    use std::fmt::Write as _;
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes.iter().fold(prefix.to_owned(), |mut name, b| {
        let _ = write!(name, "{b:02x}");
        name
    })
}

#[cfg(test)]
thread_local! {
    /// A test has the removal of the old name fail in the link-and-unlink rename.
    static FAIL_UNLINK_FROM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_rename_leaves_no_new_name_behind_when_the_old_one_cannot_be_removed() {
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp").join(format!("xn-nofollow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("dir");
        std::fs::write(root.join("from"), "f").expect("file");
        let dir = Dir::open_root(&root).expect("root");
        // The fault is injected where the unlink would be; the real code path runs up to it.
        FAIL_UNLINK_FROM.with(|c| c.set(true));
        let err = dir.rename_by_link("from", "to");
        FAIL_UNLINK_FROM.with(|c| c.set(false));
        assert!(err.is_err());
        assert!(root.join("from").exists() && !root.join("to").exists(), "the added file must not be left under its new name");
        dir.rename_by_link("from", "to").expect("works without the fault");
        assert!(!root.join("from").exists() && root.join("to").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}

//! What every app's run in a cell shares: the staged file lists, the
//! manifest and what changed against it, the run itself (clone the prepared
//! cell, stage the project, set up as root, run the wrapper as the cell's
//! user, make sure nothing of the cell's user runs, copy the result out,
//! remove the cell), and the helpers those steps use. What an app adds is a
//! [`Job`]: its wrapper, its sign-in, and the files and folders it needs.

use super::{check_plain, host, on_own_thread, stage_project, CellRunner, Guard, GUEST_IN};
use adytum::exec::Output;
use adytum::{CellName, CellSpec, Cells, Driver, ExecOpts, Resources};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;
use xenonet_engine::confine::{check_project_unchanged, CellPlan, ConfineError};

/// One staged file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// What was copied into the cell: path, size and SHA-256 of every file.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Manifest {
    pub files: Vec<Entry>,
}

/// What a run changed, as paths relative to the project, against the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Changes {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

/// Every plain file under `dir` as (path with `/`, size, SHA-256), sorted.
pub(super) fn files_of(dir: &Path) -> std::io::Result<Vec<Entry>> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<Entry>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &rel, out)?;
            } else if kind.is_file() {
                // Streamed: a file of any size is hashed in blocks.
                let mut file = std::fs::File::open(entry.path())?;
                let (mut hash, mut size, mut block) = (Sha256::new(), 0u64, [0u8; 16 * 1024]);
                loop {
                    let n = file.read(&mut block)?;
                    if n == 0 {
                        break;
                    }
                    hash.update(&block[..n]);
                    size += n as u64;
                }
                let sha256 = hash.finalize().iter().fold(String::new(), |mut h, b| {
                    let _ = write!(h, "{b:02x}");
                    h
                });
                out.push(Entry { path: rel, size, sha256 });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

impl Manifest {
    /// The manifest of a folder.
    pub fn of(dir: &Path) -> std::io::Result<Manifest> {
        Ok(Manifest { files: files_of(dir)? })
    }

    /// What `result` has changed against this manifest. The project's own
    /// `.git` is not compared: the run's is removed before the copy out.
    pub fn changes(&self, result: &Path) -> std::io::Result<Changes> {
        let skip = |path: &str| path == ".git" || path.starts_with(".git/");
        let before: BTreeMap<&str, &str> = self.files.iter().filter(|f| !skip(&f.path)).map(|f| (f.path.as_str(), f.sha256.as_str())).collect();
        let after = files_of(result)?;
        let after: BTreeMap<&str, &str> = after.iter().filter(|f| !skip(&f.path)).map(|f| (f.path.as_str(), f.sha256.as_str())).collect::<BTreeMap<_, _>>();
        let mut changes = Changes::default();
        for (path, sha) in &after {
            match before.get(path) {
                None => changes.added.push((*path).to_owned()),
                Some(was) if was != sha => changes.changed.push((*path).to_owned()),
                Some(_) => {}
            }
        }
        changes.removed = before.keys().filter(|p| !after.contains_key(*p)).map(|p| (*p).to_owned()).collect();
        Ok(changes)
    }
}

/// What a run of an app in a cell left.
#[derive(Debug)]
pub struct Outcome {
    pub cell: String,
    pub status: Option<i32>,
    pub timed_out: bool,
    /// The app's own output.
    pub stdout: Vec<u8>,
    /// The end of what it wrote to standard error, with control characters made spaces.
    pub stderr: String,
    /// A fresh folder holding the project as the cell left it.
    pub result: PathBuf,
    pub manifest: Manifest,
    pub changes: Changes,
    pub removed: bool,
}

/// A path or a line the guest made, as one safe line of text: control
/// characters and the invisible ones that reorder or hide text (bidi
/// controls, zero-width characters) are made spaces.
pub(super) fn plain(text: &str) -> String {
    text.chars().map(|c| if super::unsafe_char(c) { ' ' } else { c }).take(300).collect()
}

/// Options that carry the token on standard input. Adytum's `ExecOpts` shows
/// its bytes in `Debug` and can't be changed from here, so the token's
/// options are held in this until the call that runs them, and a `{:?}` of
/// them says nothing. No other code formats an `ExecOpts` (a test holds to it).
pub(super) struct Hidden(pub(super) ExecOpts);

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExecOpts(hidden)")
    }
}

/// The cell's unprivileged user.
pub(super) const CELL_USER: &str = "cell";

/// How many times the cell's programs are killed before one that keeps
/// coming back is given up on.
const KILL_TRIES: usize = 10;

/// Runs one program in the guest as root.
pub(super) async fn as_root(driver: &dyn Driver, name: &CellName, argv: &[&str]) -> Result<Output, ConfineError> {
    let argv: Vec<String> = argv.iter().map(|a| (*a).to_owned()).collect();
    driver.exec(name, &argv, ExecOpts { deadline: Some(Duration::from_mins(2)), ..ExecOpts::root() }).await.map_err(host)
}

/// Stops every program of the cell's user, from the kernel's side: a signal
/// to all of the user's processes at once, so one that forks can't outrun
/// it, and again until none is left, up to [`KILL_TRIES`] times.
pub(super) async fn stop_programs(driver: &dyn Driver, name: &CellName) -> Result<(), ConfineError> {
    let said = |what: &str, out: &Output| ConfineError::Host(format!("{what} failed: {}", plain(out.stderr_lossy().trim())));
    for _ in 0..KILL_TRIES {
        // 0 when it signalled some, 1 when there was none to signal.
        let killed = as_root(driver, name, &["runuser", "-u", CELL_USER, "--", "kill", "-KILL", "-1"]).await?;
        if killed.timed_out || !matches!(killed.status, Some(0 | 1)) {
            return Err(said("stopping the cell's programs", &killed));
        }
        let left = as_root(driver, name, &["pgrep", "-u", CELL_USER]).await?;
        match left.status {
            Some(1) if !left.timed_out => return Ok(()),
            Some(0) if !left.timed_out => tokio::time::sleep(Duration::from_millis(100)).await,
            _ => return Err(said("looking for the cell's programs", &left)),
        }
    }
    Err(ConfineError::Host("the cell's programs could not all be stopped, so nothing is copied out of the cell".into()))
}

/// Whether `path` is a folder (not a link to one) owned by `user`: the start
/// point is tested, not followed.
pub(super) async fn require_folder_of(driver: &dyn Driver, name: &CellName, path: &str, user: &str) -> Result<(), ConfineError> {
    let out = as_root(driver, name, &["find", "-P", path, "-maxdepth", "0", "-type", "d", "-user", user, "-print"]).await?;
    if out.success() && out.stdout_lossy().trim_end_matches('\n') == path {
        Ok(())
    } else {
        Err(ConfineError::Host(format!("{} is not a plain folder owned by {user} any more, so nothing is copied out of the cell", plain(path))))
    }
}

/// What `install` writes as root, from standard input.
pub(super) fn root_file(path: &str, text: &str) -> (Vec<String>, ExecOpts) {
    let argv = ["install", "-m", "0644", "-o", "root", "-g", "root", "/dev/stdin", path].map(String::from).to_vec();
    (argv, ExecOpts { stdin: Some(text.as_bytes().to_vec()), deadline: Some(Duration::from_mins(1)), ..ExecOpts::root() })
}

/// What one app's run needs besides what every run does. The runner calls
/// these in order: the folders as the cell's user, then (after the project is
/// copied in) the setup as root, then the wrapper with the sign-in first.
pub(super) trait Job: Sync {
    /// The plan: the wrapper is its program and the prompt its standard input.
    fn plan(&self) -> &CellPlan;
    /// The app this job runs: a plan made for another app is refused.
    fn app(&self) -> &'static str;
    /// The one program that is handed the sign-in; any other plan is refused.
    fn wrapper(&self) -> &'static str;
    /// Whether the sign-in is one line the wrapper can read.
    fn signed_in(&self) -> bool;
    /// The sign-in, then the prompt, as the wrapper reads them. Used only in
    /// the exec call.
    fn stdin(&self) -> Vec<u8>;
    /// Text the run wrote that is kept, with the sign-in and anything shaped
    /// like a key taken out.
    fn redact(&self, text: &str) -> String;
    /// Folders the cell's user makes before anything is copied in.
    fn folders(&self) -> Vec<String>;
    /// What is done as root once the project is in the cell, from the folder
    /// as the guest has it.
    fn setup(&self, guest: &Guest<'_>) -> Result<Vec<Setup>, ConfineError>;
}

/// The project as the cell has it.
pub(super) struct Guest<'a> {
    pub folder: &'a str,
    /// Whether the staged copy has `.git` as a folder.
    pub git_is_folder: bool,
}

/// One thing done in the guest before the run: an argument list and what
/// goes to its standard input.
pub(super) struct Setup {
    pub what: &'static str,
    pub argv: Vec<String>,
    pub stdin: Option<Vec<u8>>,
    pub root: bool,
    /// What judges the step's output, for a step that is a check and not a
    /// write: its words refuse the run.
    pub check: Option<fn(&Output) -> Result<(), String>>,
}

impl Setup {
    /// A file written as root, mode 0644, owned by root.
    pub fn root_file(what: &'static str, path: &str, text: &str) -> Setup {
        let (argv, opts) = root_file(path, text);
        Setup { what, argv, stdin: opts.stdin, root: true, check: None }
    }

    /// A program run as root.
    pub fn as_root(what: &'static str, argv: &[&str]) -> Setup {
        Setup { what, argv: argv.iter().map(|a| (*a).to_owned()).collect(), stdin: None, root: true, check: None }
    }

    /// A program run as the cell's user whose output `check` judges.
    pub fn checked(what: &'static str, argv: Vec<String>, check: fn(&Output) -> Result<(), String>) -> Setup {
        Setup { what, argv, stdin: None, root: false, check: Some(check) }
    }
}

impl CellRunner {
    /// Runs the job's plan in a clone of the prepared cell: the program is
    /// the app's wrapper, the sign-in goes in first on standard input and then
    /// the prompt, and what comes back is the result folder, the manifest and
    /// the changes. The cell is removed however this ends.
    pub(super) fn run_job(&self, job: &dyn Job) -> Result<Outcome, ConfineError> {
        on_own_thread(|| self.run_job_async(job))
    }

    async fn run_job_async(&self, job: &dyn Job) -> Result<Outcome, ConfineError> {
        let plan = job.plan();
        // The only program that is handed the sign-in: any other would
        // take its first line, the sign-in, for something else.
        if plan.program != job.wrapper() {
            return Err(ConfineError::ProgramRefused { program: plan.program.clone() });
        }
        if plan.app != job.app() {
            return Err(ConfineError::Host(format!("a plan made for {} was given to a run of {}, so nothing was made", plan.app, job.app())));
        }
        if !job.signed_in() {
            return Err(super::secret::no_sign_in(&plan.app));
        }
        check_project_unchanged(plan)?;
        let (prepared, lock) = self.prepared_for_run(&plan.wall, &plan.app)?;
        let from: CellName = prepared.cell.parse().map_err(host)?;
        let name = self.new_name()?;
        let stage = self.fresh_stage(&name)?;
        let result = self.job_cell(job, &from, &name, &stage, lock).await;
        let _ = std::fs::remove_dir_all(stage.join("in"));
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&stage);
        }
        result
    }

    /// The cell's whole life, as `run_cell`'s, but from a clone.
    async fn job_cell(&self, job: &dyn Job, from: &CellName, name: &CellName, stage: &Path, lock: std::fs::File) -> Result<Outcome, ConfineError> {
        let cells = self.cells()?;
        cells.reconcile().await.map_err(host)?;
        let spec = CellSpec {
            name: name.clone(),
            kind: self.kind.clone(),
            parent: None,
            wall: job.plan().wall.clone(),
            resources: Resources::default(),
            ports: Vec::new(),
            mounts: Vec::new(),
            sealed: true,
            network: None,
            clone_from: Some(from.clone()),
        };
        cells.create(&spec).await.map_err(host)?;
        // Cloned: a prepare may work again.
        drop(lock);
        let mut guard = Guard { drivers: self.drivers.clone(), home: self.home.clone(), name: name.clone(), armed: true };
        let ran = self.job_in(&cells, name, job, stage).await;
        let removal = guard.remove(&cells).await;
        match (ran, removal) {
            (Ok(mut out), Ok(())) => {
                out.removed = true;
                Ok(out)
            }
            (Ok(out), Err(why)) => Err(ConfineError::NotRemoved {
                cell: name.to_string(),
                why,
                result: format!("exit status {:?}, {} changes", out.status, out.changes.added.len() + out.changes.changed.len() + out.changes.removed.len()),
            }),
            (Err(e), Ok(())) => Err(e),
            (Err(e), Err(why)) => Err(ConfineError::NotRemoved { cell: name.to_string(), why, result: e.to_string() }),
        }
    }

    async fn job_in(&self, cells: &Cells, name: &CellName, job: &dyn Job, stage: &Path) -> Result<Outcome, ConfineError> {
        let plan = job.plan();
        cells.start(name).await.map_err(host)?;
        let driver = cells.driver_of(name).map_err(host)?;
        let folder = Self::project_folder_name(&plan.project)?;
        let guest = format!("{GUEST_IN}/{folder}");
        let as_cell = |deadline: Duration| ExecOpts { deadline: Some(deadline), ..ExecOpts::default() };
        let exec_ok = |what: &str, out: Output| {
            if out.success() {
                Ok(())
            } else {
                Err(ConfineError::Host(format!("{what}: {}", plain(out.stderr_lossy().trim()))))
            }
        };
        let mut mkdir: Vec<String> = ["mkdir", "-p", "--"].map(String::from).to_vec();
        mkdir.extend(job.folders());
        let made = driver.exec(name, &mkdir, as_cell(Duration::from_mins(2))).await.map_err(host)?;
        exec_ok("the cell's home could not be made", made)?;

        // What goes in, and what was sent, by hash.
        let staged = stage.join("in");
        std::fs::create_dir(&staged).map_err(|e| ConfineError::Host(format!("the staged copy could not be made: {e}")))?;
        stage_project(&plan.project, &staged, &plan.copy_exclude).map_err(|e| ConfineError::Host(format!("the project could not be staged: {e}")))?;
        let git_is_folder = std::fs::symlink_metadata(staged.join(".git")).is_ok_and(|m| m.is_dir());
        let manifest = Manifest::of(&staged).map_err(|e| ConfineError::Host(format!("the staged copy could not be listed: {e}")))?;
        // The folder the copy lands in is made by root, in a folder of root's:
        // the cell's user owns the project folder and not the one above it, so
        // it can't swap that folder for a link that root's cleanup would follow.
        for argv in [["install", "-d", "-o", "root", "-g", "root", "-m", "0755", GUEST_IN], ["install", "-d", "-o", CELL_USER, "-g", CELL_USER, "-m", "0755", guest.as_str()]] {
            let made = as_root(&*driver, name, &argv).await?;
            exec_ok("the folder for the project could not be made", made)?;
        }
        driver.copy_in(name, &staged, &guest, None).await.map_err(host)?;

        // What the run is held to, root-owned in folders the cell's user
        // cannot write, so nothing in the folder or the temp folder is loaded
        // in its place.
        for step in job.setup(&Guest { folder: &guest, git_is_folder })? {
            let opts = ExecOpts { stdin: step.stdin, deadline: Some(Duration::from_mins(1)), root: step.root, ..ExecOpts::default() };
            let out = driver.exec(name, &step.argv, opts).await.map_err(host)?;
            match step.check {
                Some(check) => check(&out).map_err(ConfineError::Host)?,
                None => exec_ok(step.what, out)?,
            }
        }

        // The driver runs it as the cell's user. `env -i` empties whatever
        // the guest's login gave, then names exactly the plan's variables.
        let mut argv: Vec<String> = ["env", "-i", "-C"].map(String::from).to_vec();
        argv.push(guest.clone());
        argv.extend(plan.env.iter().map(|(k, v)| format!("{k}={v}")));
        argv.push(plan.program.clone());
        argv.extend(plan.args.iter().cloned());
        // The one place the sign-in meets the prompt.
        let opts = Hidden(ExecOpts { stdin: Some(job.stdin()), deadline: Some(plan.deadline.unwrap_or(super::DEFAULT_DEADLINE)), ..ExecOpts::default() });
        let out = driver.exec(name, &argv, opts.0).await.map_err(host)?;

        // Nothing of the cell's user runs from here, and nothing it left
        // that is not a plain file or folder, nor its own git folder (whose
        // hooks and config a host's git would run), is brought out. Root only
        // touches the folder once it is known to be the cell's own folder
        // inside root's, and tests each path without following a link.
        stop_programs(&*driver, name).await?;
        require_folder_of(&*driver, name, &guest, CELL_USER).await?;
        require_folder_of(&*driver, name, GUEST_IN, "root").await?;
        let git = format!("{guest}/.git");
        let removed = as_root(&*driver, name, &["rm", "-rf", "--", &git]).await?;
        exec_ok("removing the run's .git failed", removed)?;
        let found = as_root(&*driver, name, &["find", "-P", &guest, "-mindepth", "0", "!", "(", "-type", "f", "-o", "-type", "d", ")", "-print", "-quit"]).await?;
        if !found.success() {
            return Err(ConfineError::Host(format!("looking at what the run left failed: {}", plain(found.stderr_lossy().trim()))));
        }
        if let Some(first) = found.stdout_lossy().lines().next().filter(|l| !l.trim().is_empty()) {
            return Err(ConfineError::ResultRefused { path: plain(first.trim()) });
        }
        let readable = as_root(&*driver, name, &["find", "-P", &guest, "(", "-type", "f", "-o", "-type", "d", ")", "-exec", "chmod", "u+rwX,go+rX", "--", "{}", "+"]).await?;
        exec_ok("the result could not be made readable", readable)?;

        let dest = stage.join("out");
        std::fs::create_dir(&dest).map_err(|e| ConfineError::Host(format!("the folder for the result could not be made (it must not exist): {e}")))?;
        driver.copy_out(name, &guest, &dest).await.map_err(host)?;
        check_plain(&dest)?;
        let changes = manifest.changes(&dest).map_err(|e| ConfineError::Host(format!("the result could not be compared with what was staged: {e}")))?;
        let stderr: String =
            job.redact(&out.stderr_lossy()).chars().rev().take(2000).collect::<Vec<_>>().into_iter().rev().map(|c| if c.is_control() && c != '\n' { ' ' } else { c }).collect();
        Ok(Outcome {
            cell: name.to_string(),
            status: out.status,
            timed_out: out.timed_out,
            stdout: job.redact(&String::from_utf8_lossy(&out.stdout)).into_bytes(),
            stderr,
            result: dest,
            manifest,
            changes,
            removed: false,
        })
    }
}

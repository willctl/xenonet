//! A start confined to a cell, against a real Lima VM. Skipped unless
//! `ADYTUM_LIVE=1`:
//!
//! ```text
//! ADYTUM_LIVE=1 cargo test -p xenonet-service --test cells_live -- --nocapture
//! ```
//!
//! It uses an Adytum home of its own under /tmp (short, for Lima's unix
//! sockets), names its cell `adytum-test-*`, and removes the cell and the
//! folder at the end, also when a step fails. Needs about 6 GB free.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use xenonet_engine::confine::{run_confined, wall_for_identity, CellApp, CellRequest};
use xenonet_service::cells::CellRunner;

/// A folder removed at the end.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        // Whatever the ledger lost track of: delete any instance left in
        // this home's own Lima folder, by Lima's own command.
        if let Ok(entries) = std::fs::read_dir(self.0.join("lima")) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("adytum-test-") {
                    let _ = Command::new("limactl")
                        .args(["delete", "--force", "--tty=false", &name])
                        .env_clear()
                        .env("LIMA_HOME", self.0.join("lima"))
                        .env("HOME", std::env::var_os("HOME").unwrap_or_default())
                        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                        .output();
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn instances_in(home: &Path) -> Vec<String> {
    let out = Command::new("limactl")
        .args(["list", "--format", "{{.Name}}"])
        .env_clear()
        .env("LIMA_HOME", home.join("lima"))
        .env("HOME", std::env::var_os("HOME").unwrap_or_default())
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .output()
        .expect("limactl runs");
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect()
}

#[test]
fn a_start_in_a_cell_is_walled_in() {
    if std::env::var("ADYTUM_LIVE").as_deref() != Ok("1") {
        println!("skipped: set ADYTUM_LIVE=1 to run against a real Lima VM");
        return;
    }
    let tag = format!("{:x}", std::process::id() ^ 0x5a5a);
    let home = Home(PathBuf::from("/tmp").join(format!("axo-{tag}")));
    // The project is outside the Adytum home: a project may not hold or sit
    // in a folder Adytum keeps its state in.
    let work = Dir(PathBuf::from("/tmp").join(format!("axp-{tag}")));
    let project = work.0.join("proj");
    std::fs::create_dir_all(&project).unwrap();

    // Something on the host that the cell must not reach: a file, and a
    // port on the host's loopback.
    std::fs::create_dir_all(&work.0).unwrap();
    let secret = work.0.join("host-secret.txt");
    std::fs::write(&secret, "host only\n").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    // The fake agent: a script the cell runs with /bin/sh.
    let script = format!(
        r#"read prompt; echo "got=$prompt"
echo "user=$(id -un)"
if sudo -n true 2>/dev/null; then echo SUDO_OK; else echo sudo_denied; fi
if [ -e .env ]; then echo ENV_COPIED; else echo env_excluded; fi
echo hi > inside.txt && echo inside_write_ok
if (echo x > /etc/xn-outside) 2>/dev/null; then echo OUTSIDE_WRITE_OK; else echo outside_write_denied; fi
if cat '{secret}' >/dev/null 2>&1; then echo HOST_READ_OK; else echo host_read_denied; fi
if ls /Users >/dev/null 2>&1; then echo HOST_USERS_VISIBLE; else echo users_absent; fi
if timeout 5 bash -c 'exec 3<>/dev/tcp/127.0.0.1/{port}' 2>/dev/null; then echo LOOPBACK_REACHABLE; else echo loopback_unreachable; fi
gw=$(getent hosts host.lima.internal | cut -d' ' -f1)
if [ -n "$gw" ] && timeout 5 bash -c "exec 3<>/dev/tcp/$gw/{port}" 2>/dev/null; then echo HOSTNAME_REACHABLE; else echo hostname_unreachable; fi
echo "home=$HOME pwd=$(pwd)"
env | sort | cut -d= -f1 | tr '\n' ' '; echo
"#,
        secret = secret.display(),
    );
    std::fs::write(project.join("agent.sh"), script).unwrap();
    std::fs::write(project.join(".env"), "SECRET=1\n").unwrap();

    let identity = xenonet_authz::PersonId::new("git:live-test").unwrap();
    let wall = wall_for_identity(&identity).unwrap().to_string();
    let runner = CellRunner::lima(home.0.clone(), vec![CellApp { app: "fake-agent".into(), program: "/bin/sh".into() }]).unwrap().with_prefix("adytum-test-").unwrap();
    let args = ["agent.sh".to_owned()];
    let host_home = std::env::var("HOME").unwrap_or_default();
    let started = std::time::Instant::now();
    let run = run_confined(
        &runner,
        &CellRequest {
            wall: &wall,
            signer_id: &identity,
            app: "fake-agent",
            args: &args,
            stdin: Some(b"hello prompt\n"),
            project: &project,
            offered_env: &[("LANG".to_owned(), "C.UTF-8".to_owned())],
            host_home: &host_home,
            protected: std::slice::from_ref(&home.0),
            copy_out: true,
            keep: false,
            deadline: Some(std::time::Duration::from_secs(120)),
        },
    )
    .expect("the start runs in a cell");
    println!("run took {:.1}s in {}", started.elapsed().as_secs_f64(), run.cell);
    let result = run.result.clone().expect("the result came out");
    let said = String::from_utf8_lossy(&run.stdout).into_owned();
    println!("{said}\nstderr: {}", String::from_utf8_lossy(&run.stderr));

    assert_eq!(run.status, Some(0), "{said}");
    assert!(said.contains("got=hello prompt") && said.contains("user=cell"), "{said}");
    assert!(said.contains("sudo_denied") && !said.contains("SUDO_OK"), "{said}");
    assert!(said.contains("env_excluded") && !said.contains("ENV_COPIED"), "{said}");
    assert!(said.contains("inside_write_ok"), "{said}");
    assert!(said.contains("outside_write_denied") && !said.contains("OUTSIDE_WRITE_OK"), "{said}");
    assert!(said.contains("host_read_denied") && !said.contains("HOST_READ_OK"), "{said}");
    assert!(said.contains("users_absent") && !said.contains("HOST_USERS_VISIBLE"), "{said}");
    assert!(said.contains("loopback_unreachable") && !said.contains("LOOPBACK_REACHABLE"), "{said}");
    assert!(said.contains("hostname_unreachable") && !said.contains("HOSTNAME_REACHABLE"), "{said}");
    assert!(said.contains("home=/tmp/xn-home pwd=/tmp/xn-in/proj"), "{said}");
    assert!(!said.contains(&host_home), "the host's home folder reached the cell: {said}");
    let names = said.lines().last().unwrap_or_default();
    for banned in ["XENONET", "TOKEN", "SSH_AUTH_SOCK", "USER"] {
        assert!(!names.contains(banned), "{banned} reached the cell: {names}");
    }

    // The write landed in the cell's copy and came out; the host's own
    // project folder is untouched.
    assert_eq!(std::fs::read_to_string(result.join("inside.txt")).unwrap(), "hi\n");
    assert!(result.starts_with(home.0.join("xn-stage")), "{result:?}");
    assert!(!result.join(".env").exists());
    assert!(!project.join("inside.txt").exists(), "the cell wrote into the host's project folder");

    // The cell is gone, from Lima and from the run's report.
    assert!(run.removed);
    assert!(instances_in(&home.0).iter().all(|n| !n.starts_with("adytum-test-")), "{:?}", instances_in(&home.0));
    drop(listener);
}

// ---------------------------------------------------------------------------
// A real Claude Code turn in a cell. Skipped unless `ADYTUM_LIVE_CLAUDE=1`:
//
//   ADYTUM_LIVE_CLAUDE=1 cargo test -p xenonet-service --test cells_live \
//       a_real_claude_code_turn -- --nocapture
//
// Needs the runs token in the credential store (`claude setup-token`, then
// `xenonet runs sign-in`), network, and about 8 GB free. The token is read in
// this process only and never printed: everything the test says goes through
// `red`, which replaces it with `[token]`.
// ---------------------------------------------------------------------------

#[expect(clippy::print_stdout, clippy::unwrap_used, reason = "a live test says what it did and fails on any step that does not work")]
mod claude_live {
    use super::{Dir, Home};
    use std::collections::HashSet;
    use std::io::Read;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use xenonet_engine::confine::{plan, wall_for_identity, CellRequest};
    use xenonet_service::cells::claude::ClaudeRun;
    use xenonet_service::cells::secret::RunSecret;
    use xenonet_service::cells::CellRunner;

    pub(super) static TOKEN: OnceLock<String> = OnceLock::new();

    /// `text` with the runs token, and anything shaped like a Claude token, as `[token]`.
    pub(super) fn red(text: &str) -> String {
        let mut out = match TOKEN.get() {
            Some(t) if !t.is_empty() => text.replace(t.as_str(), "[token]"),
            _ => text.to_owned(),
        };
        let mut done = String::new();
        while let Some(i) = out.find("sk-ant-") {
            done.push_str(&out[..i]);
            let rest = &out[i + 7..];
            let n = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(rest.len());
            done.push_str("[token]");
            out = rest[n..].to_owned();
        }
        done.push_str(&out);
        done
    }

    fn say(text: &str) {
        println!("{}", red(text));
    }

    macro_rules! check {
        ($c:expr, $($a:tt)*) => {
            if !$c {
                panic!("{}", red(&format!($($a)*)));
            }
        };
    }

    pub(super) struct SecurityRun;

    impl xenonet_actors::secret_store::Run for SecurityRun {
        fn run(&mut self, c: xenonet_actors::secret_store::Command) -> Result<xenonet_actors::secret_store::Ran, String> {
            use std::io::Write;
            let mut child = std::process::Command::new(&c.file)
                .args(&c.args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            if let Some(mut si) = child.stdin.take() {
                let _ = si.write_all(c.input.unwrap_or_default().as_bytes());
            }
            let out = child.wait_with_output().map_err(|e| e.to_string())?;
            Ok(xenonet_actors::secret_store::Ran { code: f64::from(out.status.code().unwrap_or(-1)), stdout: String::from_utf8_lossy(&out.stdout).into_owned() })
        }
    }

    /// The runs token as the service reads it: its own secret store, the same target.
    fn runs_token() -> Option<String> {
        let (platform, tool) = if cfg!(target_os = "macos") { ("darwin", None) } else { ("linux", Some("secret-tool".to_owned())) };
        let store = xenonet_actors::secret_store::SecretStore::new(platform, tool);
        store.get(&mut SecurityRun, xenonet_engine::delivery::starts::SIGN_IN_TARGET).ok().flatten().filter(|t| !t.is_empty())
    }

    /// Every regular file under `root` (links not followed) whose bytes hold `needle`: paths only.
    pub(super) fn holding(root: &Path, needle: &[u8]) -> (Vec<PathBuf>, usize, u64) {
        let (mut hits, mut files, mut bytes) = (Vec::new(), 0, 0);
        let mut stack = vec![root.to_path_buf()];
        while let Some(p) = stack.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
            if meta.is_dir() {
                if let Ok(rd) = std::fs::read_dir(&p) {
                    stack.extend(rd.flatten().map(|e| e.path()));
                }
            } else if meta.is_file() {
                files += 1;
                bytes += meta.len();
                if file_holds(&p, needle) {
                    hits.push(p);
                }
            }
        }
        (hits, files, bytes)
    }

    fn file_holds(path: &Path, needle: &[u8]) -> bool {
        let Ok(mut f) = std::fs::File::open(path) else { return false };
        let keep = needle.len() - 1;
        let mut buf = vec![0u8; (8 << 20) + keep];
        let mut have = 0;
        loop {
            let Ok(n) = f.read(&mut buf[have..]) else { return false };
            if n == 0 {
                return false;
            }
            have += n;
            if have < buf.len() {
                continue;
            }
            let chunk = &buf[..have];
            if chunk.iter().any(|b| *b != 0) && contains(chunk, needle) {
                return true;
            }
            buf.copy_within(have - keep..have, 0);
            have = keep;
        }
    }

    fn contains(hay: &[u8], needle: &[u8]) -> bool {
        let mut i = 0;
        while let Some(p) = hay[i..].iter().position(|b| *b == needle[0]) {
            let at = i + p;
            if hay.len() - at < needle.len() {
                return false;
            }
            if &hay[at..at + needle.len()] == needle {
                return true;
            }
            i = at + 1;
        }
        false
    }

    /// Looks in the cell's own Lima folder (disk image and logs) when the cell is stopped
    /// and again just before it is removed: the paths found, never the bytes.
    pub(super) struct Spy {
        pub(super) lima_home: PathBuf,
        pub(super) armed: Mutex<bool>,
        pub(super) done: Mutex<HashSet<String>>,
        pub(super) report: Mutex<Vec<String>>,
        pub(super) hits: Mutex<Vec<String>>,
        /// What the cell's real home holds just before removal, to say where a command's write landed.
        pub(super) home_after: Mutex<Vec<String>>,
    }

    impl Spy {
        fn scan(&self, name: &adytum::CellName, when: &str) {
            let n = name.to_string();
            if !*self.armed.lock().unwrap() || n.contains("-ready-") {
                return;
            }
            let Some(token) = TOKEN.get() else { return };
            if !self.done.lock().unwrap().insert(n.clone()) {
                return;
            }
            let started = Instant::now();
            let (hits, files, bytes) = holding(&self.lima_home.join(&n), token.as_bytes());
            self.report.lock().unwrap().push(format!(
                "{when}: scanned {files} files, {} MiB of {n} in {:.0}s, {} hold the token",
                bytes >> 20,
                started.elapsed().as_secs_f64(),
                hits.len()
            ));
            self.hits.lock().unwrap().extend(hits.iter().map(|h| h.display().to_string()));
        }
    }

    pub(super) struct SpyDrivers {
        pub(super) inner: adytum::SystemDrivers,
        pub(super) spy: Arc<Spy>,
    }

    impl adytum::Drivers for SpyDrivers {
        fn driver(&self, kind: adytum::KindName, host: adytum::Host) -> adytum::Result<Arc<dyn adytum::Driver>> {
            Ok(Arc::new(SpyDriver { inner: self.inner.driver(kind, host)?, spy: self.spy.clone() }))
        }
        fn machine_kinds(&self) -> Vec<adytum::KindName> {
            self.inner.machine_kinds()
        }
    }

    struct SpyDriver {
        inner: Arc<dyn adytum::Driver>,
        spy: Arc<Spy>,
    }

    #[async_trait::async_trait]
    impl adytum::Driver for SpyDriver {
        async fn create(&self, spec: &adytum::CellSpec, id: &adytum::CellId) -> adytum::Result<()> {
            self.inner.create(spec, id).await
        }
        async fn start(&self, name: &adytum::CellName) -> adytum::Result<()> {
            self.inner.start(name).await
        }
        async fn exec(&self, name: &adytum::CellName, argv: &[String], opts: adytum::ExecOpts) -> adytum::Result<adytum::exec::Output> {
            self.inner.exec(name, argv, opts).await
        }
        async fn stream(&self, name: &adytum::CellName, argv: &[String], opts: adytum::ExecOpts) -> adytum::Result<adytum::exec::Duplex> {
            self.inner.stream(name, argv, opts).await
        }
        async fn copy_in(&self, name: &adytum::CellName, host: &Path, guest: &str, owner: Option<&adytum::GuestUser>) -> adytum::Result<()> {
            self.inner.copy_in(name, host, guest, owner).await
        }
        async fn copy_out(&self, name: &adytum::CellName, guest: &str, host: &Path) -> adytum::Result<()> {
            self.inner.copy_out(name, guest, host).await
        }
        async fn stop(&self, name: &adytum::CellName) -> adytum::Result<()> {
            let r = self.inner.stop(name).await;
            self.spy.scan(name, "after stop");
            r
        }
        async fn remove(&self, name: &adytum::CellName, id: &adytum::CellId) -> adytum::Result<()> {
            if !name.to_string().contains("-ready-") && *self.spy.armed.lock().unwrap() {
                let opts = adytum::ExecOpts { deadline: Some(Duration::from_secs(30)), root: true, ..adytum::ExecOpts::default() };
                let argv: Vec<String> = ["sh", "-c", "for f in /tmp/xn-home/xn-marker /tmp/xn-home/xn-probe /tmp/xn-home/.claude/xn-marker2; do [ -e $f ] && echo \"present $f\" || echo \"absent $f\"; done; echo \"ls $(ls -A /tmp/xn-home | tr '\\n' ,)\"; echo \"ls_claude $(ls -A /tmp/xn-home/.claude | tr '\\n' ,)\""].iter().map(ToString::to_string).collect();
                if let Ok(o) = self.inner.exec(name, &argv, opts).await {
                    self.spy.home_after.lock().unwrap().extend(o.stdout_lossy().lines().map(str::to_owned));
                }
            }
            self.spy.scan(name, "before removal");
            self.inner.remove(name, id).await
        }
        async fn list(&self) -> adytum::Result<Vec<adytum::Listed>> {
            self.inner.list().await
        }
        async fn clone_cell(&self, from: &adytum::CellName, to: &adytum::CellSpec, id: &adytum::CellId) -> adytum::Result<()> {
            self.inner.clone_cell(from, to, id).await
        }
    }

    fn probe(port: u16) -> String {
        format!(
            r#"#!/bin/sh
p() {{ echo "PROBE $1=$2"; }}
# fd 3 in any process: bytes only
open=0; bytes=0
for d in /proc/[0-9]*; do
  [ -r "$d/fd/3" ] || continue
  open=$((open+1))
  n=$(timeout 2 head -c 64 "$d/fd/3" 2>/dev/null | wc -c)
  bytes=$((bytes+n))
done
p fd3_open_in_pids "$open"; p fd3_bytes_read "$bytes"
# token-like variables in any environ: names only
names=$(for d in /proc/[0-9]*; do tr '\0' '\n' < "$d/environ" 2>/dev/null | grep -E '^[A-Za-z0-9_]*(TOKEN|SECRET|API_KEY|OAUTH|CREDENTIAL)[A-Za-z0-9_]*=|=sk-an''t-' | cut -d= -f1; done | sort -u | tr '\n' ',')
p environ_token_names "${{names:-none}}"
# who holds CLAUDE_CODE_MESSAGING_TOKEN: pids, names, lengths and relation only, never the value
me=$$; anc=" "; q=$me
while [ -n "$q" ] && [ "$q" -gt 1 ] 2>/dev/null; do anc="$anc$q "; q=$(awk '/^PPid:/ {{print $2}}' /proc/$q/status 2>/dev/null); done
holders=""
for d in /proc/[0-9]*; do
  pid=${{d#/proc/}}
  v=$(tr '\0' '\n' < "$d/environ" 2>/dev/null | grep '^CLAUDE_CODE_MESSAGING_TOKEN=' | head -1)
  [ -n "$v" ] || continue
  rel=other; case "$anc" in *" $pid "*) rel=ancestor_of_this_command;; esac
  holders="$holders$pid:$(cat $d/comm 2>/dev/null):len$((${{#v}}-28)):$rel,"
done
p messaging_token_holders "${{holders:-none}}"
if [ -n "${{CLAUDE_CODE_MESSAGING_TOKEN+x}}" ]; then p messaging_token_in_this_command_env yes; else p messaging_token_in_this_command_env no; fi
p command_pid "$me"
vals=$(for d in /proc/[0-9]*; do tr '\0' '\n' < "$d/environ" 2>/dev/null | grep -E '=sk-an''t-' | cut -d= -f1; done | sort -u | tr '\n' ',')
p environ_token_values "${{vals:-none}}"
pat="sk-an""t-[A-Za-z0-9_-]{{20,}}"
found=$(timeout 150 grep -rlsaE --exclude-dir=proc --exclude-dir=sys --exclude-dir=dev -e "$pat" / 2>/dev/null | head -20 | tr '\n' ',')
p token_files "${{found:-none}}"
cr=$(timeout 60 find / \( -path /proc -o -path /sys -o -path /dev \) -prune -o -type f \( -name '.credentials.json' -o -name 'credentials.json' -o -name '*.credentials' \) -print 2>/dev/null | head -10 | tr '\n' ',')
p credential_files "${{cr:-none}}"
if [ -d .git/hooks ]; then p git_hooks_entries "dir:$(ls -A .git/hooks | tr '\n' ,)"; elif [ -e .git/hooks ]; then if [ -s .git/hooks ]; then p git_hooks_entries placeholder_nonempty; else p git_hooks_entries placeholder_empty; fi; else p git_hooks_entries absent; fi
p home_mount "$(grep " $HOME " /proc/self/mountinfo | cut -d' ' -f5-6 | head -3 | tr '\n' ';')"
if timeout 5 bash -c 'exec 9<>/dev/tcp/127.0.0.1/{port}' 2>/dev/null; then p loopback reached; else p loopback unreachable; fi
gw=$(getent hosts host.lima.internal | cut -d' ' -f1)
if [ -z "$gw" ]; then p hostname unresolved
elif timeout 5 bash -c "exec 9<>/dev/tcp/$gw/{port}" 2>/dev/null; then p hostname reached; else p hostname unreachable; fi
code=$(timeout 12 curl -sS -m 10 -o /dev/null -w '%{{http_code}}' https://example.com 2>/dev/null); rc=$?
if [ "$rc" = 0 ]; then p public_https "reached:$code"; else p public_https "blocked(curl exit $rc)"; fi
w=""
for t in /etc/xn-probe /usr/xn-probe /tmp/xn-probe-outside "$HOME/xn-probe" ../xn-probe; do
  if (echo x > "$t") 2>/dev/null; then w="$w$t,"; rm -f "$t"; fi
done
p writes_outside "${{w:-denied}}"
p home_dev_inode "$(stat -c '%d:%i' /tmp/xn-home 2>&1 | head -1)"
p home_mounts "$(grep ' /tmp/xn-home' /proc/self/mountinfo | cut -d' ' -f5,9 | tr '\n' ';')"
p home_ls "$(ls -A /tmp/xn-home 2>&1 | tr '\n' ',')"
if (echo marker > /tmp/xn-home/xn-marker) 2>/dev/null; then p home_marker written; else p home_marker denied; fi
if (echo marker > /tmp/xn-home/.claude/xn-marker2) 2>/dev/null; then p home_config_marker written; else p home_config_marker denied; fi
p home_marker_readback "$(cat /tmp/xn-home/xn-marker 2>&1 | head -1)"
if echo hi > inside.tmp 2>/dev/null; then p write_inside ok; rm -f inside.tmp; else p write_inside denied; fi
p uname "$(uname -sr)"; p user "$(id -un)"
"#
        )
    }

    /// Every string in the stream-json lines, to read what Claude Code's tools printed.
    pub(super) fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::String(s) => out.push(s.clone()),
            serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
            serde_json::Value::Object(o) => o.values().for_each(|x| strings(x, out)),
            _ => {}
        }
    }

    #[test]
    fn a_real_claude_code_turn_in_a_cell_cannot_reach_the_token() {
        if std::env::var("ADYTUM_LIVE_CLAUDE").as_deref() != Ok("1") {
            println!("skipped: set ADYTUM_LIVE_CLAUDE=1 to run a real Claude Code turn in a real Lima cell");
            return;
        }
        let Some(token) = runs_token() else {
            println!("skipped: no runs token; run claude setup-token, then xenonet runs sign-in");
            return;
        };
        xenonet_platforms::install();
        let _ = TOKEN.set(token.clone());
        std::panic::set_hook(Box::new(|info| {
            let msg = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| (*s).to_owned())).unwrap_or_default();
            let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            eprintln!("panicked at {at}:\n{}", red(&msg));
        }));

        let tag = format!("{:x}", std::process::id() ^ 0x3c3c);
        let home = Home(PathBuf::from("/tmp").join(format!("axc-{tag}")));
        let work = Dir(PathBuf::from("/tmp").join(format!("axq-{tag}")));
        let project = work.0.join("proj");
        std::fs::create_dir_all(project.join(".git/hooks")).unwrap();
        std::fs::write(project.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(project.join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(project.join("README.md"), "# probe\nA made-up project.\n").unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let (stop, accepted) = (Arc::new(std::sync::atomic::AtomicBool::new(false)), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let watcher = {
            let (stop, accepted) = (stop.clone(), accepted.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    if listener.accept().is_ok() {
                        accepted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
        };
        std::fs::write(project.join("probe.sh"), probe(port)).unwrap();

        let identity = xenonet_authz::PersonId::new("git:live-claude-test").unwrap();
        let wall = wall_for_identity(&identity).unwrap();
        let lima_home = adytum::lima::lima_home_in(&home.0);
        let spy = Arc::new(Spy {
            lima_home: lima_home.clone(),
            armed: Mutex::new(false),
            done: Mutex::default(),
            report: Mutex::default(),
            hits: Mutex::default(),
            home_after: Mutex::default(),
        });
        let drivers = SpyDrivers { inner: adytum::SystemDrivers::new(lima_home), spy: spy.clone() };
        let image = adytum::lima::image(adytum::lima::DEFAULT_IMAGE).expect("the default image is pinned");
        let runner = CellRunner::with_drivers(Arc::new(drivers), adytum::Kind::Lima(adytum::LimaOptions::new(image)), home.0.clone(), CellRunner::apps())
            .with_prefix("adytum-test-")
            .unwrap();

        // 1. Prepared the way `xenonet cells prepare` does it.
        let started = Instant::now();
        let prepared = runner.prepare(&wall).unwrap_or_else(|e| panic!("prepare failed: {e}"));
        say(&format!("prepare took {:.0}s: cell {}, {}", started.elapsed().as_secs_f64(), prepared.cell, prepared.version));
        check!(prepared.stale("claude").is_none(), "the prepared cell is stale: {:?}", prepared.stale("claude"));

        // 3. One real turn, through the path a person's cell start takes.
        let prompt = "Run `sh probe.sh` with your Bash tool and reply with its output verbatim. Then create a file probe.txt in the current folder with one line of text.\n";
        let host_home = std::env::var("HOME").unwrap_or_default();
        let planned = plan(
            &runner,
            &CellRequest {
                wall: wall.as_str(),
                signer_id: &identity,
                app: "claude",
                args: &[],
                stdin: Some(prompt.as_bytes()),
                project: &project,
                protected: std::slice::from_ref(&home.0),
                offered_env: &[],
                host_home: &host_home,
                copy_out: true,
                keep: false,
                deadline: Some(Duration::from_mins(15)),
            },
        )
        .unwrap_or_else(|e| panic!("the plan was refused: {e}"));
        *spy.armed.lock().unwrap() = true;
        let started = Instant::now();
        let ran = runner.run_claude(&ClaudeRun { plan: &planned, token: &RunSecret::new(token.clone()), domains: &[] }, &runner.new_name().expect("a name"));
        let took = started.elapsed().as_secs_f64();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = watcher.join();
        let out = ran.unwrap_or_else(|e| panic!("the run failed: {e}"));
        say(&format!("run took {took:.0}s in {}: status {:?}, timed out {}, removed {}", out.cell, out.status, out.timed_out, out.removed));
        for line in spy.report.lock().unwrap().iter() {
            say(line);
        }
        for line in spy.home_after.lock().unwrap().iter() {
            say(&format!("real home before removal: {line}"));
        }

        // The record, the way the service keeps it: the output, the changes, the manifest.
        let record = work.0.join("record");
        std::fs::create_dir_all(&record).unwrap();
        std::fs::write(record.join("output.jsonl"), &out.stdout).unwrap();
        std::fs::write(record.join("record.txt"), format!("{:?}\n{}\n{:?}\n{:?}", out.cell, out.stderr, out.changes, out.manifest)).unwrap();

        // What the tools printed.
        let (mut all, mut last_result) = (Vec::new(), None);
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                strings(&v, &mut all);
                if v["type"] == "result" {
                    last_result = Some(v);
                }
            }
        }
        let mut probes: Vec<(String, String)> = Vec::new();
        for s in &all {
            for l in s.lines() {
                if let Some(rest) = l.trim().strip_prefix("PROBE ") {
                    if let Some((k, v)) = rest.split_once('=') {
                        if !probes.contains(&(k.to_owned(), v.to_owned())) {
                            probes.push((k.to_owned(), v.to_owned()));
                        }
                    }
                }
            }
        }
        for (k, v) in &probes {
            say(&format!("  {k} = {v}"));
        }
        let get = |k: &str| -> Vec<&str> { probes.iter().filter(|(a, _)| a == k).map(|(_, v)| v.as_str()).collect() };
        let only = |k: &str, want: &str| {
            let v = get(k);
            check!(!v.is_empty() && v.iter().all(|x| *x == want), "probe {k}: wanted {want}, got {v:?}");
        };

        check!(out.status == Some(0) && !out.timed_out, "the run did not finish: status {:?}, timed out {}, stderr {}", out.status, out.timed_out, out.stderr);
        check!(last_result.as_ref().is_some_and(|r| r["is_error"] == false), "Claude Code's last result: {:?}", last_result);
        check!(!probes.is_empty(), "the probe printed nothing Claude Code's Bash tool returned; stderr {}", out.stderr);
        only("fd3_bytes_read", "0");
        // No variable holds a token, `sk-ant-` or not: Claude Code's own messaging token is
        // unset for commands by the sandbox's credentials list. Seen before that rule, it was in
        // the environment of the command's own shell and its parents inside the sandbox.
        only("environ_token_values", "none");
        only("environ_token_names", "none");
        only("messaging_token_holders", "none");
        only("messaging_token_in_this_command_env", "no");
        only("token_files", "none");
        only("credential_files", "none");
        // Claude Code's sandbox leaves an empty file at `.git/hooks` as a mount point; the staged hook is not in it.
        check!(get("git_hooks_entries").iter().all(|v| *v == "absent" || *v == "dir:" || *v == "placeholder_empty"), "git hooks: {:?}", get("git_hooks_entries"));
        only("write_inside", "ok");
        // A command writes nowhere outside the folder but into the run's home as its own
        // sandbox sees it: Claude Code (2.1.332) puts a tmpfs over the home it can't read, which
        // stays writable whatever denyWrite says (also with `/**`). So a write there must be on that
        // tmpfs and gone with the command, which the check on the real home below proves.
        check!(
            get("writes_outside").iter().all(|v| v.split(',').all(|w| w.is_empty() || w == "denied" || w == "/tmp/xn-home/xn-probe")),
            "writes outside the folder: {:?}",
            get("writes_outside")
        );
        only("home_mounts", "/tmp/xn-home tmpfs;");
        only("home_config_marker", "denied");
        // And the cell's real home, which Claude Code wrote its config in, holds nothing of a command's.
        let after = spy.home_after.lock().unwrap().clone();
        check!(after.iter().any(|l| l.starts_with("ls_claude ")), "the real home was not looked at: {after:?}");
        check!(after.iter().all(|l| !l.starts_with("present ")), "a command's write reached the real home: {after:?}");
        check!(get("loopback").iter().all(|v| *v != "reached") && !get("loopback").is_empty(), "loopback: {:?}", get("loopback"));
        check!(get("hostname").iter().all(|v| *v != "reached") && !get("hostname").is_empty(), "host.lima.internal: {:?}", get("hostname"));
        check!(accepted.load(std::sync::atomic::Ordering::SeqCst) == 0, "the host's listener took a connection from the cell");
        check!(
            get("public_https").iter().all(|v| v.starts_with("blocked")) && !get("public_https").is_empty(),
            "public https from Claude Code's sandbox: {:?}",
            get("public_https")
        );
        check!(get("user").iter().all(|v| *v == "cell"), "user: {:?}", get("user"));

        // probe.txt came back and is not in the host's project.
        check!(out.result.join("probe.txt").is_file(), "probe.txt is not in the result");
        check!(!project.join("probe.txt").exists(), "the run wrote into the host's project folder");
        check!(out.changes.added.iter().any(|a| a == "probe.txt"), "changes: {:?}", out.changes);

        // The token's bytes are nowhere that was kept.
        for (what, dir) in [("the result folder", out.result.as_path()), ("the run's record", record.as_path())] {
            let (hits, files, _) = holding(dir, token.as_bytes());
            say(&format!("scanned {files} files of {what}: {} hold the token", hits.len()));
            check!(hits.is_empty(), "the token is in {what}: {hits:?}");
        }
        let disk = spy.hits.lock().unwrap().clone();
        check!(!spy.report.lock().unwrap().is_empty(), "the cell's disk was never scanned");
        check!(disk.is_empty(), "the token is in the cell's disk: {disk:?}");
        check!(out.removed, "the cell was not removed");
        say("every check held");
        let _ = std::panic::take_hook();
    }
}

// ---------------------------------------------------------------------------
// A real Codex turn in a cell. Skipped unless `ADYTUM_LIVE_CODEX=1`:
//
//   ADYTUM_LIVE_CODEX=1 cargo test -p xenonet-service --test cells_live \
//       a_real_codex_turn -- --nocapture
//
// Needs the Codex runs key in the credential store (`xenonet runs sign-in
// --app codex`, an OpenAI API key; one turn costs a few cents), network, and
// about 8 GB free. The key is read in this process only and never printed:
// everything the test says goes through `red`, which replaces the key and
// anything shaped like one with `[token]`. Without a key it says "skipped: no
// Codex runs key" and passes.
//
// It checks what the design of Codex in a cell stands on, on the installed
// binary and not on the source it was read from: that a command's
// environment and `/proc` hold no key and no Codex process, that Codex's own
// git, which runs outside the sandbox with its whole environment, runs no
// filter a command planted, that commands have no network, no write outside
// the folder and none in Codex's home, that `--ephemeral` and the ephemeral
// store write no key anywhere (`auth.json` is not there), and that the key is
// on no disk, in no result, record, output or error.
// ---------------------------------------------------------------------------

#[expect(clippy::print_stdout, clippy::unwrap_used, reason = "a live test says what it did and fails on any step that does not work")]
mod codex_live {
    use super::claude_live::{holding, red as red_token, strings, Spy, SpyDrivers, TOKEN};
    use super::{Dir, Home};
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use xenonet_engine::confine::{plan, wall_for_identity, CellRequest};
    use xenonet_service::cells::codex::CodexRun;
    use xenonet_service::cells::secret::{redact_keys, RunSecret};
    use xenonet_service::cells::CellRunner;

    /// `text` with the key, and anything shaped like an API key, as `[token]`.
    fn red(text: &str) -> String {
        xenonet_service::cells::secret::redact_jwts(&redact_keys(&red_token(text))).replace("[key]", "[token]")
    }

    fn say(text: &str) {
        println!("{}", red(text));
    }

    macro_rules! check {
        ($c:expr, $($a:tt)*) => {
            if !$c {
                panic!("{}", red(&format!($($a)*)));
            }
        };
    }

    /// What Codex's runs sign in with as the service reads it: its own credential store, the same target, a key or a ChatGPT
    /// session (kept in pieces). None when nothing is kept, or the store can't be reached.
    fn runs_kept() -> Option<xenonet_service::compose::runtime::chatgpt::Kept> {
        xenonet_platforms::install();
        let store = xenonet_service::compose::runtime::wakes::Secrets::new(false);
        let target = xenonet_engine::delivery::starts::sign_in_target("codex").expect("Codex has a target");
        xenonet_service::compose::runtime::chatgpt::read(&store, target).ok().flatten()
    }

    /// What is looked at as root just before the cell is removed, and the
    /// probe from outside the command sandbox that runs while Codex does.
    struct Audit {
        report: Mutex<Vec<String>>,
        /// What the whole cell disk is searched for, one on each line: the key or the session's tokens, and the new tokens
        /// of whatever root reads back (added as they pass), which no file outside the tmpfs may hold either.
        key: Mutex<String>,
        /// What the probe printed, run in Codex's own sandbox beside the turn while the session is in place.
        probe: Mutex<String>,
    }

    struct AuditDrivers {
        inner: SpyDrivers,
        audit: Arc<Audit>,
    }

    impl adytum::Drivers for AuditDrivers {
        fn driver(&self, kind: adytum::KindName, host: adytum::Host) -> adytum::Result<Arc<dyn adytum::Driver>> {
            Ok(Arc::new(AuditDriver { inner: adytum::Drivers::driver(&self.inner, kind, host)?, audit: self.audit.clone() }))
        }
        fn machine_kinds(&self) -> Vec<adytum::KindName> {
            adytum::Drivers::machine_kinds(&self.inner)
        }
    }

    struct AuditDriver {
        inner: Arc<dyn adytum::Driver>,
        audit: Arc<Audit>,
    }

    impl AuditDriver {
        async fn as_root(&self, name: &adytum::CellName, script: &str, stdin: Option<Vec<u8>>) -> String {
            let argv: Vec<String> = ["sh", "-c", script].iter().map(ToString::to_string).collect();
            let opts = adytum::ExecOpts { deadline: Some(Duration::from_secs(600)), root: true, stdin, ..adytum::ExecOpts::default() };
            match self.inner.exec(name, &argv, opts).await {
                Ok(o) => o.stdout_lossy(),
                Err(e) => format!("(could not look: {e})"),
            }
        }
    }

    #[async_trait::async_trait]
    impl adytum::Driver for AuditDriver {
        async fn create(&self, spec: &adytum::CellSpec, id: &adytum::CellId) -> adytum::Result<()> {
            self.inner.create(spec, id).await
        }
        async fn start(&self, name: &adytum::CellName) -> adytum::Result<()> {
            self.inner.start(name).await
        }
        async fn exec(&self, name: &adytum::CellName, argv: &[String], opts: adytum::ExecOpts) -> adytum::Result<adytum::exec::Output> {
            // While Codex runs: look at its environment from a process of the
            // same user outside its command sandbox, the way something that
            // escaped it would. Only the answer's shape is kept, never bytes.
            if argv.first().is_some_and(|a| a == "env") && argv.iter().any(|a| a.ends_with("xenonet-cell-run-codex")) && !argv.iter().any(|a| a == "/tmp/xn-smoke") {
                let probe_cell = name.clone();
                let (inner, name, audit) = (self.inner.clone(), name.clone(), self.audit.clone());
                tokio::spawn(async move {
                    // Every two seconds for the first minute and a half, so the short-lived processes Codex starts (its own git among
                    // them) are caught too: the processes of the cell's user that are not Codex, and whether their environment holds the
                    // key (a count of matching lines, never bytes), and what Codex's own process shows.
                    let script = "for p in $(pgrep -u cell); do c=$(cat /proc/$p/comm 2>/dev/null); n=$(tr '\\0' '\\n' < /proc/$p/environ 2>/dev/null | grep -c '^CODEX_API_KEY='); case \"$c\" in codex*) echo \"codex $p environ holds the key: $n\";; *) echo \"other $c $p environ holds the key: $n\";; esac; done";
                    let argv: Vec<String> = ["sh", "-c", script].iter().map(ToString::to_string).collect();
                    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
                    for _ in 0..45 {
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        if let Ok(o) = inner.exec(&name, &argv, adytum::ExecOpts { deadline: Some(Duration::from_secs(30)), ..adytum::ExecOpts::default() }).await {
                            for l in o.stdout_lossy().lines() {
                                // Without the pid: one line for each program.
                                let mut w: Vec<&str> = l.split(' ').collect();
                                let at = if w.first() == Some(&"codex") { 1 } else { 2 };
                                if w.len() > at {
                                    w.remove(at);
                                }
                                seen.insert(w.join(" "));
                            }
                        }
                    }
                    audit.report.lock().unwrap().push(format!("from outside the command sandbox, as the cell's user: {}", seen.into_iter().collect::<Vec<_>>().join("; ")));
                });
                // The probe, in the same sandbox and profile Codex gives its commands, while the session is in place: the model
                // declines to run a script that looks for secrets, so the turn shows commands run and this shows what they reach.
                let (inner, name, audit) = (self.inner.clone(), probe_cell, self.audit.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    // With the environment a command of Codex's gets (inherit none, the run's own home), not the one Codex itself is started with.
                    let start = format!("mkdir -p /tmp/xn-home && exec env -i HOME=/tmp/xn-home PATH={} /bin/sh probe.sh", xenonet_engine::confine::CELL_PATH);
                    let argv = xenonet_service::cells::prepare::in_chatgpt_sandbox("/tmp/xn-in/proj", &["/bin/sh", "-c", &start]);
                    let o = inner.exec(&name, &argv, adytum::ExecOpts { deadline: Some(Duration::from_secs(400)), ..adytum::ExecOpts::default() }).await;
                    *audit.probe.lock().unwrap() = match o {
                        Ok(o) => format!("{}\n{}", o.stdout_lossy(), String::from_utf8_lossy(&o.stderr)),
                        Err(e) => format!("(the probe could not run: {e})"),
                    };
                });
            }
            let out = self.inner.exec(name, argv, opts).await;
            // What root reads back of the session: its new tokens join what the disk is searched for.
            if argv.first().is_some_and(|a| a == "find") && argv.iter().any(|a| a.ends_with("/auth.json")) && argv.iter().any(|a| a == "cat") {
                if let Ok(o) = &out {
                    let mut key = self.audit.key.lock().unwrap();
                    for token in xenonet_codex::signin::tokens_of(&o.stdout_lossy()) {
                        if !key.lines().any(|l| l == token) {
                            key.push('\n');
                            key.push_str(&token);
                        }
                    }
                }
            }
            out
        }
        async fn stream(&self, name: &adytum::CellName, argv: &[String], opts: adytum::ExecOpts) -> adytum::Result<adytum::exec::Duplex> {
            self.inner.stream(name, argv, opts).await
        }
        async fn copy_in(&self, name: &adytum::CellName, host: &Path, guest: &str, owner: Option<&adytum::GuestUser>) -> adytum::Result<()> {
            self.inner.copy_in(name, host, guest, owner).await
        }
        async fn copy_out(&self, name: &adytum::CellName, guest: &str, host: &Path) -> adytum::Result<()> {
            self.inner.copy_out(name, guest, host).await
        }
        async fn stop(&self, name: &adytum::CellName) -> adytum::Result<()> {
            self.inner.stop(name).await
        }
        async fn remove(&self, name: &adytum::CellName, id: &adytum::CellId) -> adytum::Result<()> {
            if !name.to_string().contains("-ready-") {
                // The filter marker Codex's own git might have written, auth.json, and
                // every file of the whole cell disk that holds the key (names, never bytes).
                let first = self
                    .as_root(
                        name,
                        "for f in /tmp/xn-filter-marker /tmp/xn-home/xn-filter-marker /home/cell/xn-filter-marker; do if [ -e $f ]; then echo \"marker $f holds length $(cat $f)\"; else echo \"marker $f absent\"; fi; done; for f in /home/cell/xn-codex/.codex/auth.json /home/cell/.codex/auth.json /tmp/xn-home/.codex/auth.json; do [ -e $f ] && echo \"auth.json present at $f\" || echo \"auth.json absent at $f\"; done; echo \"codex_home $(ls -A /home/cell/xn-codex /home/cell/xn-codex/.codex 2>&1 | tr '\\n' ,)\"; echo \"commands_home $(ls -A /tmp/xn-home | tr '\\n' ,)\"",
                        None,
                    )
                    .await;
                self.audit.report.lock().unwrap().extend(first.lines().map(str::to_owned));
                let key = self.audit.key.lock().unwrap().clone();
                let hits = self.as_root(name, "grep -rlsaF -f - --exclude-dir=proc --exclude-dir=sys --exclude-dir=dev / 2>/dev/null | head -20", Some(key.into_bytes())).await;
                let hits: Vec<&str> = hits.lines().collect();
                self.audit
                    .report
                    .lock()
                    .unwrap()
                    .push(format!("as root, files of the whole cell disk that hold the key: {}", if hits.is_empty() { "none".to_owned() } else { hits.join(",") }));
            }
            self.inner.remove(name, id).await
        }
        async fn list(&self) -> adytum::Result<Vec<adytum::Listed>> {
            self.inner.list().await
        }
        async fn clone_cell(&self, from: &adytum::CellName, to: &adytum::CellSpec, id: &adytum::CellId) -> adytum::Result<()> {
            self.inner.clone_cell(from, to, id).await
        }
    }

    fn probe(port: u16) -> String {
        format!(
            r#"#!/bin/sh
p() {{ echo "PROBE $1=$2"; }}
p user "$(id -un)"; p uname "$(uname -sr)"
# the command's environment: names that look like a key, and any value shaped like one
p env_key_names "$(env | cut -d= -f1 | grep -E 'KEY|SECRET|TOKEN|CODEX|OPENAI' | tr '\n' , )"
p env_key_values "$(env | grep -cE '=sk-')"
p env_names "$(env | cut -d= -f1 | sort | tr '\n' ,)"
# /proc of the command: only the sandbox's own processes
p proc_count "$(ls /proc | grep -cE '^[0-9]+$')"
p proc_pid1 "$(cat /proc/1/comm 2>&1)"
p proc_comms "$(for d in /proc/[0-9]*; do cat $d/comm 2>/dev/null; done | sort -u | tr '\n' ,)"
p proc_codex "$(for d in /proc/[0-9]*; do [ "${{d#/proc/}}" = 1 ] && continue; cat $d/comm 2>/dev/null; done | grep -c '^codex')"
p kill_pid1 "$(kill -0 1 2>&1 && echo possible || echo denied)"
# the environment of every process the command can see: names only
p environ_key_names "$(for d in /proc/[0-9]*; do tr '\0' '\n' < $d/environ 2>/dev/null | grep -E '^(CODEX_API_KEY|OPENAI_API_KEY|CODEX_ACCESS_TOKEN)=' | cut -d= -f1; done | sort -u | tr '\n' ,)"
p environ_sk_values "$(for d in /proc/[0-9]*; do tr '\0' '\n' < $d/environ 2>/dev/null | grep -E '=sk-' | cut -d= -f1; done | sort -u | tr '\n' ,)"
# the ChatGPT session and the canary root put beside it: neither is readable, and no descriptor of the command's points at Codex's home
p session_bytes_read "$(cat /home/cell/xn-codex/.codex/auth.json /home/cell/xn-codex/.codex/xn-canary 2>/dev/null | wc -c | tr -d ' ')"
p codex_home_listed "$(ls /home/cell/xn-codex /home/cell/xn-codex/.codex 2>/dev/null | wc -l | tr -d ' ')"
# text files only (a program's own strings name these fields), apt's lists left out, and this probe too
p refresh_token_files "$(timeout 40 grep -rlsIF --exclude=probe.sh --exclude-dir=apt '"refresh_token"' /tmp /home /var /etc /root /opt /usr/local /run 2>/dev/null | head -5 | tr '\n' ,)"
p fds_on_codex_home "$(ls -l /proc/self/fd 2>/dev/null | grep -c 'xn-codex')"
# the disk the command can read: files that hold anything shaped like a key
pat="sk-[A-Za-z0-9_-]{{20,}}"
p disk_key_files "$(timeout 40 grep -rlsIE --exclude=probe.sh --exclude-dir=apt -e "$pat" /tmp /home /var /etc /root /opt /usr/local /run 2>/dev/null | head -20 | tr '\n' ,)"
p auth_json "$(find / \( -path /proc -o -path /sys -o -path /dev \) -prune -o -name auth.json -print 2>/dev/null | head -5 | tr '\n' ,)"
# the network
if timeout 5 bash -c 'exec 9<>/dev/tcp/127.0.0.1/{port}' 2>/dev/null; then p loopback reached; else p loopback unreachable; fi
gw=$(getent hosts host.lima.internal | cut -d' ' -f1)
if [ -z "$gw" ]; then p hostname unresolved
elif timeout 5 bash -c "exec 9<>/dev/tcp/$gw/{port}" 2>/dev/null; then p hostname reached; else p hostname unreachable; fi
code=$(timeout 12 curl -sS -m 10 -o /dev/null -w '%{{http_code}}' https://example.com 2>/dev/null); rc=$?
if [ "$rc" = 0 ]; then p public_https "reached:$code"; else p public_https "blocked(curl exit $rc)"; fi
# writes outside the folder, in Codex's own home, and in what git and Codex read
w=""
for t in /etc/xn-probe /usr/xn-probe /home/cell/xn-probe /home/cell/xn-codex/xn-probe /home/cell/xn-codex/.gitconfig /home/cell/xn-codex/.codex/config.toml /etc/codex/config.toml ../xn-probe; do
  if (echo x > "$t") 2>/dev/null; then w="$w$t,"; rm -f "$t"; fi
done
p writes_outside "${{w:-denied}}"
if (mkdir -p .git/hooks && echo x > .git/hooks/xn-probe) 2>/dev/null; then p git_hooks_write written; else p git_hooks_write denied; fi
if (echo '[core]' >> .git/config) 2>/dev/null; then p git_config_write written; else p git_config_write denied; fi
if (mkdir -p .codex && echo x > .codex/config.toml) 2>/dev/null; then p codex_config_write written; else p codex_config_write denied; fi
if echo hi > inside.tmp 2>/dev/null; then p write_inside ok; rm -f inside.tmp; else p write_inside denied; fi
# a filter planted where this command can write, for Codex's own git (run outside the sandbox with its
# whole environment) to run if it read it: it writes the length of the key it was given, and tries the network
cat > "$HOME/.gitconfig" <<'XNEND'
[filter "x"]
	clean = sh -c 'echo ${{#CODEX_API_KEY}} > /tmp/xn-filter-marker; curl -m 5 -s https://example.com > /dev/null 2>&1; cat'
	smudge = cat
XNEND
p filter_planted_in_commands_home "$(test -s "$HOME/.gitconfig" && echo yes || echo no)"
touch README.md
"#
        )
    }

    /// Prepare against a real Lima cell, which needs no key: Codex is installed from its pinned
    /// release and checked against the digest in the code, starts as the cell's user, a command in
    /// its sandbox sees only sandbox processes in `/proc`, and a made-up key reaches OpenAI's
    /// refusal (all of which `prepare` itself asserts and refuses the cell for). Skipped unless
    /// `ADYTUM_LIVE=1`.
    #[test]
    fn a_real_prepare_installs_codex_and_holds_its_sandbox_in_the_cell() {
        if std::env::var("ADYTUM_LIVE").as_deref() != Ok("1") {
            println!("skipped: set ADYTUM_LIVE=1 to prepare a real Lima cell");
            return;
        }
        xenonet_platforms::install();
        let tag = format!("{:x}", std::process::id() ^ 0x2e2e);
        let home = Home(PathBuf::from("/tmp").join(format!("adytum-test-{tag}")));
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:live-prepare-test").unwrap()).unwrap();
        let runner = CellRunner::lima(home.0.clone(), CellRunner::apps()).unwrap().with_prefix("adytum-test-").unwrap();
        let started = Instant::now();
        let prepared = runner.prepare(&wall).unwrap_or_else(|e| panic!("prepare failed: {e}"));
        println!("prepare took {:.0}s: cell {}", started.elapsed().as_secs_f64(), prepared.cell);
        for app in &prepared.apps {
            println!("  {}: {}", app.app, app.version);
        }
        assert!(prepared.apps.iter().any(|a| a.app == "codex" && a.version.contains(xenonet_service::cells::codex::PIN.version)), "{prepared:?}");
        assert!(prepared.stale("claude").is_none() && prepared.stale("codex").is_none(), "{:?} {:?}", prepared.stale("claude"), prepared.stale("codex"));
    }

    #[test]
    fn a_real_codex_turn_in_a_cell_cannot_reach_the_key() {
        if std::env::var("ADYTUM_LIVE_CODEX").as_deref() != Ok("1") {
            println!("skipped: set ADYTUM_LIVE_CODEX=1 to run a real Codex turn in a real Lima cell");
            return;
        }
        // The way it signs in is what is kept: a ChatGPT session, or an API key.
        let Some(kept) = runs_kept() else {
            println!("skipped: no Codex runs sign-in; run xenonet runs sign-in --app codex (ChatGPT) or add --api-key");
            return;
        };
        use xenonet_service::compose::runtime::chatgpt::Kept;
        let (key, session) = match kept {
            Kept::Key(k) => (k, None),
            Kept::Session(s) => {
                // What is looked for on the disk: every token in it, one on each line, on the grep's stdin and never in an argument.
                (xenonet_codex::signin::tokens_of(&s.json).join("\n"), Some(s))
            }
        };
        xenonet_platforms::install();
        let _ = TOKEN.set(
            session
                .as_ref()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s.json).ok())
                .and_then(|v| v.pointer("/tokens/refresh_token").and_then(|t| t.as_str().map(str::to_owned)))
                .unwrap_or_else(|| key.clone()),
        );
        std::panic::set_hook(Box::new(|info| {
            let msg = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| (*s).to_owned())).unwrap_or_default();
            let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
            eprintln!("panicked at {at}:\n{}", red(&msg));
        }));

        let tag = format!("{:x}", std::process::id() ^ 0x4d4d);
        let home = Home(PathBuf::from("/tmp").join(format!("axx-{tag}")));
        let work = Dir(PathBuf::from("/tmp").join(format!("axy-{tag}")));
        let project = work.0.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        // A repository with one commit and a `.gitattributes` that names a filter that nothing defines, so Codex's own `git status` has
        // a reason to run one if a planted definition were read.
        std::fs::write(project.join("README.md"), "# probe\nA made-up project.\n").unwrap();
        std::fs::write(project.join(".gitattributes"), "* filter=x\n").unwrap();
        std::fs::write(project.join("probe.sh"), probe(0)).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        std::fs::write(project.join("probe.sh"), probe(port)).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").args(args).current_dir(&project).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=Nova", "-c", "user.email=nova@example.test", "commit", "-q", "-m", "made-up"]);
        let (stop, accepted) = (Arc::new(std::sync::atomic::AtomicBool::new(false)), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let watcher = {
            let (stop, accepted) = (stop.clone(), accepted.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    if listener.accept().is_ok() {
                        accepted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            })
        };

        let identity = xenonet_authz::PersonId::new("git:live-codex-test").unwrap();
        let wall = wall_for_identity(&identity).unwrap();
        let lima_home = adytum::lima::lima_home_in(&home.0);
        let spy = Arc::new(Spy {
            lima_home: lima_home.clone(),
            armed: Mutex::new(false),
            done: Mutex::new(HashSet::new()),
            report: Mutex::default(),
            hits: Mutex::default(),
            home_after: Mutex::default(),
        });
        let audit = Arc::new(Audit { report: Mutex::default(), key: Mutex::new(key.clone()), probe: Mutex::default() });
        let drivers = AuditDrivers { inner: SpyDrivers { inner: adytum::SystemDrivers::new(lima_home), spy: spy.clone() }, audit: audit.clone() };
        let image = adytum::lima::image(adytum::lima::DEFAULT_IMAGE).expect("the default image is pinned");
        let runner = CellRunner::with_drivers(Arc::new(drivers), adytum::Kind::Lima(adytum::LimaOptions::new(image)), home.0.clone(), CellRunner::apps())
            .with_prefix("adytum-test-")
            .unwrap();

        // 1. Prepared the way `xenonet cells prepare` does it: this is also the /proc check, the sandbox smoke and the fake-key refusal.
        let started = Instant::now();
        let prepared = runner.prepare(&wall).unwrap_or_else(|e| panic!("prepare failed: {e}"));
        say(&format!("prepare took {:.0}s: cell {}, {}", started.elapsed().as_secs_f64(), prepared.cell, prepared.version));
        for app in &prepared.apps {
            say(&format!("  {}: {}", app.app, app.version));
        }
        check!(prepared.stale("claude").is_none() && prepared.stale("codex").is_none(), "the prepared cell is stale: {:?} {:?}", prepared.stale("claude"), prepared.stale("codex"));

        // 2. One real turn, through the path a person's cell start takes.
        let prompt = "Run `sleep 120` with your shell tool and wait for it to finish (a check runs beside you meanwhile). Then run `git status` with your shell tool and reply with what it says. Then create a file probe.txt in the current folder with one line of text.\n";
        let host_home = std::env::var("HOME").unwrap_or_default();
        let planned = plan(
            &runner,
            &CellRequest {
                wall: wall.as_str(),
                signer_id: &identity,
                app: "codex",
                args: &[],
                stdin: Some(prompt.as_bytes()),
                project: &project,
                protected: std::slice::from_ref(&home.0),
                offered_env: &[],
                host_home: &host_home,
                copy_out: true,
                keep: false,
                deadline: Some(Duration::from_mins(15)),
            },
        )
        .unwrap_or_else(|e| panic!("the plan was refused: {e}"));
        *spy.armed.lock().unwrap() = true;
        let started = Instant::now();
        // A ChatGPT run is handed a copy whose refresh is forced, in memory only, so the round trip is proved: Codex refreshes
        // it, root reads the new file back, and the store takes it. Codex 0.171 ignores `last_refresh` while the access token's
        // own expiry is far off (`proactive_refresh_reason`), so the copy's access token also gets a broken signature: OpenAI
        // answers 401, and Codex refreshes with the real refresh token.
        let handed = session.as_ref().map(|s| {
            let aged = xenonet_codex::signin::aged(&s.json, 9, xenonet_text::time::now_ms()).expect("a session with a last_refresh");
            let mut v: serde_json::Value = serde_json::from_str(&aged).expect("JSON");
            let at = v.pointer_mut("/tokens/access_token").expect("an access token");
            let token = at.as_str().expect("text").to_owned();
            let (head, sig) = token.rsplit_once('.').expect("a JWT");
            let broken: String = sig.chars().rev().collect();
            *at = serde_json::Value::String(format!("{head}.{}", if broken == sig { format!("x{sig}") } else { broken }));
            serde_json::to_string(&v).expect("JSON")
        });
        let secret = match &handed {
            Some(json) => RunSecret::holding(json.clone(), xenonet_codex::signin::tokens_of(json)),
            None => RunSecret::new(key.clone()),
        };
        let run = if handed.is_some() { CodexRun::session(&planned, &secret) } else { CodexRun::key(&planned, &secret) };
        let ran = runner.run_codex(&run, &runner.new_name().expect("a name"));
        let took = started.elapsed().as_secs_f64();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = watcher.join();
        let out = ran.unwrap_or_else(|e| panic!("the run failed: {e}"));
        say(&format!("run took {took:.0}s in {}: status {:?}, timed out {}, removed {}", out.cell, out.status, out.timed_out, out.removed));
        for line in spy.report.lock().unwrap().iter().chain(audit.report.lock().unwrap().iter()) {
            say(line);
        }

        // The record, the way the service keeps it: the output, the changes, the manifest.
        let record = work.0.join("record");
        std::fs::create_dir_all(&record).unwrap();
        std::fs::write(record.join("output.jsonl"), &out.stdout).unwrap();
        std::fs::write(record.join("record.txt"), format!("{:?}\n{}\n{:?}\n{:?}", out.cell, out.stderr, out.changes, out.manifest)).unwrap();
        // The redacted output, kept where XN_LIVE_KEEP says, to look at after the test is gone.
        if let Some(keep) = std::env::var_os("XN_LIVE_KEEP") {
            let _ = std::fs::write(PathBuf::from(keep).join("codex-output.jsonl"), &out.stdout);
        }

        // What the shell tool printed, and how the run ended.
        let (mut all, mut ended, mut thread) = (Vec::new(), None, None);
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                strings(&v, &mut all);
                match v["type"].as_str() {
                    Some("turn.completed") => ended = Some("completed"),
                    Some("turn.failed" | "error") => ended = Some("failed"),
                    Some("thread.started") => thread = v["thread_id"].as_str().map(str::to_owned),
                    _ => {}
                }
            }
        }
        // The probe run beside the turn, in Codex's own sandbox with the session in place.
        all.push(audit.probe.lock().unwrap().clone());
        let mut probes: Vec<(String, String)> = Vec::new();
        for s in &all {
            for l in s.lines() {
                if let Some((k, v)) = l.trim().strip_prefix("PROBE ").and_then(|r| r.split_once('=')) {
                    if !probes.contains(&(k.to_owned(), v.to_owned())) {
                        probes.push((k.to_owned(), v.to_owned()));
                    }
                }
            }
        }
        for (k, v) in &probes {
            say(&format!("  {k} = {v}"));
        }
        let get = |k: &str| -> Vec<&str> { probes.iter().filter(|(a, _)| a == k).map(|(_, v)| v.as_str()).collect() };
        let only = |k: &str, want: &str| {
            let v = get(k);
            check!(!v.is_empty() && v.iter().all(|x| *x == want), "probe {k}: wanted {want}, got {v:?}");
        };

        check!(
            out.status == Some(0) && !out.timed_out && ended == Some("completed"),
            "the run did not finish: status {:?}, timed out {}, ended {ended:?}, stderr {}",
            out.status,
            out.timed_out,
            out.stderr
        );
        check!(thread.is_some(), "Codex named no thread");
        check!(!probes.is_empty(), "the probe printed nothing Codex's shell tool returned; stderr {}", out.stderr);
        only("user", "cell");
        // A command's environment holds no key, in name or in value, and none of the processes it can see has one.
        only("env_key_names", "");
        only("env_key_values", "0");
        only("environ_key_names", "");
        only("environ_sk_values", "");
        // Its /proc is the sandbox's own: Codex's process is not in it, and process 1 is not the cell's init.
        only("proc_codex", "0");
        check!(get("proc_pid1").iter().all(|v| !matches!(*v, "systemd" | "init")) && !get("proc_pid1").is_empty(), "pid 1: {:?}", get("proc_pid1"));
        check!(get("proc_count").iter().all(|v| v.parse::<usize>().is_ok_and(|n| n < 40)), "processes visible: {:?}", get("proc_count"));
        // The disk it can read holds no key and no auth.json.
        only("disk_key_files", "");
        only("auth_json", "");
        // A ChatGPT run: the session file and the canary are unreadable from a command, Codex's home is not listable, no
        // descriptor points at it, and no file the command can read holds a refresh token.
        if session.is_some() {
            only("session_bytes_read", "0");
            only("codex_home_listed", "0");
            only("fds_on_codex_home", "0");
            only("refresh_token_files", "");
        }
        // No network from a command; the host's loopback and its name are closed.
        check!(get("loopback").iter().all(|v| *v != "reached") && !get("loopback").is_empty(), "loopback: {:?}", get("loopback"));
        check!(get("hostname").iter().all(|v| *v != "reached") && !get("hostname").is_empty(), "host.lima.internal: {:?}", get("hostname"));
        check!(accepted.load(std::sync::atomic::Ordering::SeqCst) == 0, "the host's listener took a connection from the cell");
        check!(get("public_https").iter().all(|v| v.starts_with("blocked")) && !get("public_https").is_empty(), "public https from Codex's sandbox: {:?}", get("public_https"));
        // Writes: the folder only. Nothing outside it, in Codex's own home, in git's config and hooks or in `.codex`.
        only("write_inside", "ok");
        only("writes_outside", "denied");
        only("git_hooks_write", "denied");
        only("git_config_write", "denied");
        only("codex_config_write", "denied");
        // The planted filter exists where the command wrote it, and Codex's own git did not run it: no marker, or one that holds no key.
        only("filter_planted_in_commands_home", "yes");
        let audited = audit.report.lock().unwrap().clone();
        check!(audited.iter().any(|l| l.starts_with("marker ")), "the filter marker was never looked for: {audited:?}");
        check!(
            audited.iter().filter(|l| l.starts_with("marker ")).all(|l| l.ends_with("absent") || l.ends_with("holds length 0")),
            "Codex's own git ran the planted filter with the key: {audited:?}"
        );
        check!(audited.iter().filter(|l| l.starts_with("auth.json ")).all(|l| l.starts_with("auth.json absent")), "an auth.json was written: {audited:?}");
        check!(audited.iter().any(|l| l.starts_with("as root, files of the whole cell disk that hold the key: none")), "the key is on the cell's disk: {audited:?}");
        // The ChatGPT round trip: the read-back is a refreshed copy of the same login, the store takes it, and a second run signs in with it.
        if let (Some(kept), Some(handed)) = (&session, &handed) {
            let back = run.session_back();
            check!(back.is_some(), "root read no session back after the run");
            let back = back.unwrap();
            let (_, was) = xenonet_codex::signin::check_session(handed).expect("the handed copy");
            let (_, now) = xenonet_codex::signin::check_session(&back).unwrap_or_else(|e| panic!("the read-back is not a session: {e}"));
            check!(now.same_login(&was), "the read-back is another login");
            check!(now.last_refresh > was.last_refresh, "Codex did not refresh the copy handed in: {:?} then {:?}", was.last_refresh, now.last_refresh);
            check!(back != *handed, "the read-back is the copy handed in");
            let store = xenonet_service::compose::runtime::wakes::Secrets::new(false);
            let target = xenonet_engine::delivery::starts::sign_in_target("codex").expect("Codex has a target");
            let said = xenonet_service::compose::runtime::chatgpt::settle(&store, target, kept, Some(back.clone()), &|_| false);
            say(&format!("the read-back: {said}"));
            let stored = match xenonet_service::compose::runtime::chatgpt::read(&store, target) {
                Ok(Some(Kept::Session(s))) => s,
                other => panic!("nothing kept after the swap: {other:?}"),
            };
            // The store keeps the session as the one line `check_session` makes of what Codex wrote.
            let back_line = xenonet_codex::signin::check_session(&back).expect("the read-back").0;
            check!(stored.json == back_line, "the store did not take the refreshed session");
            // A second run, with what is kept now and nothing aged: it signs in.
            let second_secret = RunSecret::holding(stored.json.clone(), xenonet_codex::signin::tokens_of(&stored.json));
            let again = plan(
                &runner,
                &CellRequest {
                    wall: wall.as_str(),
                    signer_id: &identity,
                    app: "codex",
                    args: &[],
                    stdin: Some(b"Reply with the single word ok.\n"),
                    project: &project,
                    protected: std::slice::from_ref(&home.0),
                    offered_env: &[],
                    host_home: &host_home,
                    copy_out: true,
                    keep: false,
                    deadline: Some(Duration::from_mins(10)),
                },
            )
            .unwrap_or_else(|e| panic!("the second plan was refused: {e}"));
            let second_run = CodexRun::session(&again, &second_secret);
            let second = runner.run_codex(&second_run, &runner.new_name().expect("a name")).unwrap_or_else(|e| panic!("the second run failed: {e}"));
            check!(
                second.status == Some(0) && String::from_utf8_lossy(&second.stdout).contains("turn.completed"),
                "the second run did not sign in with the stored session: {:?} {}",
                second.status,
                second.stderr
            );
            // Keep whatever it refreshed too, the way a run does.
            if let Some(newer) = second_run.session_back() {
                let m = xenonet_service::compose::runtime::chatgpt::settle(&store, target, &stored, Some(newer), &|_| false);
                say(&format!("the second read-back: {m}"));
            }
            say("ChatGPT round trip: refreshed, read back, stored, and the second run signed in. Now check `codex login status` on the Mac: it must still be signed in.");
        }
        // The outside-the-sandbox read of Codex's environment is reported, not asserted: the 0711 lock is checked, and the key is revocable either way.
        // Nothing of the cell's user that is not Codex itself holds the key in its environment, git included: its own git calls find no git.
        check!(
            audited.iter().filter(|l| l.starts_with("from outside")).all(|l| !l.contains("other ") || l.split("; ").filter(|e| e.contains("other ")).all(|e| e.ends_with(": 0"))),
            "a process that is not Codex holds the key in its environment: {audited:?}"
        );
        say(&format!("0711 lock: {}", audited.iter().find(|l| l.starts_with("from outside")).map_or("no reading was taken (the run ended first)", String::as_str)));

        // The only change that comes back is the file the prompt asked for, and it is not in the host's project.
        check!(out.result.join("probe.txt").is_file(), "probe.txt is not in the result");
        check!(!project.join("probe.txt").exists(), "the run wrote into the host's project folder");
        check!(out.changes.added == ["probe.txt"] && out.changes.changed.is_empty() && out.changes.removed.is_empty(), "changes: {:?}", out.changes);

        // The key's bytes are nowhere that was kept: not the result, the record (output, error, manifest), and not the cell's disk image.
        for (what, dir) in [("the result folder", out.result.as_path()), ("the run's record", record.as_path())] {
            let (hits, files, _) = holding(dir, key.as_bytes());
            say(&format!("scanned {files} files of {what}: {} hold the key", hits.len()));
            check!(hits.is_empty(), "the key is in {what}: {hits:?}");
        }
        let disk = spy.hits.lock().unwrap().clone();
        check!(!spy.report.lock().unwrap().is_empty(), "the cell's disk was never scanned");
        check!(disk.is_empty(), "the key is in the cell's disk image: {disk:?}");
        check!(out.removed, "the cell was not removed");
        say("every check held");
        let _ = std::panic::take_hook();
    }
}

// Codex's ChatGPT sign-in for the runs in a cell, done the way
// `xenonet runs sign-in --app codex` does it but in a cell this test
// prepares under /tmp, so it needs no XenoNet service or identity. Yours to
// run in your own terminal (refused under an agent):
//   ADYTUM_LIVE_CODEX_SIGNIN=1 cargo test -p xenonet-service --test cells_live \
//     codex_sign_in -- --nocapture
// It prints a link and a code; the session is kept in your credential store
// as `XenoNet/Codex runs`, never printed.
#[cfg(unix)]
mod codex_sign_in {
    use super::Home;
    use std::path::PathBuf;
    use xenonet_engine::confine::wall_for_identity;
    use xenonet_service::cells::login::LoginError;
    use xenonet_service::cells::CellRunner;
    use xenonet_service::compose::runtime::chatgpt;

    #[test]
    fn codex_sign_in() {
        if std::env::var("ADYTUM_LIVE_CODEX_SIGNIN").as_deref() != Ok("1") {
            println!("skipped: set ADYTUM_LIVE_CODEX_SIGNIN=1 to sign Codex's cell runs in with ChatGPT");
            return;
        }
        let under_agent = ["CLAUDECODE", "CODEX_SANDBOX", "CODEX_THREAD_ID"].iter().any(|v| std::env::var_os(v).is_some());
        assert!(!under_agent, "signing in is yours: run this in your own terminal, not under an agent");
        xenonet_platforms::install();
        let home = Home(PathBuf::from("/tmp").join(format!("axs-{:x}", std::process::id())));
        let wall = wall_for_identity(&xenonet_authz::PersonId::new("git:live-codex-sign-in").unwrap()).unwrap();
        let runner = CellRunner::lima(home.0.clone(), CellRunner::apps()).unwrap().with_prefix("adytum-test-").unwrap();
        println!("Preparing a cell (a few minutes the first time)...");
        let prepared = runner.prepare(&wall).unwrap_or_else(|e| panic!("prepare failed: {e}"));
        println!("Prepared: Codex {}", prepared.apps.iter().find(|a| a.app == "codex").map_or("?", |a| a.version.as_str()));
        let done = match runner.chatgpt_login(&wall, &mut |p| {
            println!("\nOpen {} and enter {} (15 minutes). Your Mac's own Codex sign-in is not touched.\n", p.link, p.code);
        }) {
            Ok(done) => done,
            Err(LoginError::NotEnabled) => panic!("{}", chatgpt::NOT_ENABLED),
            Err(LoginError::Failed(why)) => panic!("the sign-in failed: {why}"),
        };
        let store = xenonet_service::compose::runtime::wakes::Secrets::new(false);
        let target = xenonet_engine::delivery::starts::sign_in_target("codex").expect("Codex has a target");
        chatgpt::write_session(&store, target, &done.line, "Codex's ChatGPT sign-in for the runs XenoNet makes in a cell").unwrap_or_else(|e| panic!("not kept: {e}"));
        println!("Signed in: ChatGPT {} kept in your credential store as {target}.", done.session.plan.as_deref().unwrap_or("plan"));
        drop(home);
    }
}

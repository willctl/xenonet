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

    static TOKEN: OnceLock<String> = OnceLock::new();

    /// `text` with the runs token, and anything shaped like a Claude token, as `[token]`.
    fn red(text: &str) -> String {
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

    struct SecurityRun;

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
    fn holding(root: &Path, needle: &[u8]) -> (Vec<PathBuf>, usize, u64) {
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
    struct Spy {
        lima_home: PathBuf,
        armed: Mutex<bool>,
        done: Mutex<HashSet<String>>,
        report: Mutex<Vec<String>>,
        hits: Mutex<Vec<String>>,
        /// What the cell's real home holds just before removal, to say where a command's write landed.
        home_after: Mutex<Vec<String>>,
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

    struct SpyDrivers {
        inner: adytum::SystemDrivers,
        spy: Arc<Spy>,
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
    fn strings(v: &serde_json::Value, out: &mut Vec<String>) {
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
        let ran = runner.run_claude(&ClaudeRun { plan: &planned, token: &RunSecret::new(token.clone()), domains: &[] });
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

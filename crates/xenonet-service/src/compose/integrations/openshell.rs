//! Agents in OpenShell sandboxes. Every command is argv, never shell code
//! built from input: the task stays a literal argument, a project goes up
//! only when you confirm it, and a sandbox is never retried or deleted
//! behind your back. The commands and the records are the host's
//! (`ShellHost`).

use crate::compose::integrations::b64;
use crate::compose::integrations::common::{clean, fail, has_credential, sandbox_gone, text, Fail, Tickets};
use crate::compose::integrations::reviews::{self, ReviewHost};
use adytum::openshell as shell;
use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::rc::Rc;
use xenonet_os::error::Failure;
use xenonet_os::files;
use xenonet_os::nodepath::NATIVE;
use xenonet_text::text::display;
use xenonet_text::text::truthy;

/// The label every sandbox of this integration carries, and is listed by.
const JOB_LABEL: &str = "xenonet-job";

/// How long creating a sandbox may take. OpenShell pulls the image first and
/// itself gives up after five minutes without progress, so XenoNet waits
/// longer: stopped earlier, the pull goes on and the job is recorded as one
/// nobody knows the end of.
const CREATE_MS: u32 = 10 * 60 * 1000;

/// A refusal from the OpenShell driver, as the HTTP error it has always
/// been: what the machine can't do (native OpenShell on Windows) is
/// unavailable, the rest a bad request.
fn refused(e: adytum::Error) -> Fail {
    let (status, code) = match &e {
        adytum::Error::Unsupported { .. } => (409, "unavailable"),
        _ => (400, "bad-request"),
    };
    Fail { status, code: code.into(), message: e.to_string() }
}

/// wsl.exe, where Windows keeps it.
pub fn wsl_file(system_root: Option<&str>) -> String {
    shell::wsl_program(system_root)
}

/// The WSL distributions `wsl --list --quiet` printed, as profiles.
pub fn wsl_profiles(stdout: &str) -> Value {
    Value::Array(shell::parse_wsl_list(stdout).iter().map(|d| json!({ "backend": "wsl", "distro": d.as_str() })).collect())
}

/// The profile a request names, held to the machine it runs on.
fn profile_of(profile: &Value, platform: &str) -> Result<shell::Profile, Fail> {
    let backend = profile.get("backend").filter(|v| !v.is_null());
    if backend.and_then(Value::as_str) == Some("wsl") {
        if platform != "win32" {
            return fail("WSL profiles are available on Windows only.");
        }
        let distro = text(profile.get("distro"), "WSL distribution", 80)?;
        return Ok(shell::Profile::Wsl(shell::Distro::new(&distro).map_err(refused)?));
    }
    if backend.is_some_and(|b| truthy(Some(b)) && b.as_str() != Some("native")) {
        return fail("Choose native or WSL execution.");
    }
    Ok(shell::Profile::Native)
}

fn host_of(platform: &str, system_root: Option<&str>) -> shell::Host {
    shell::Host::new(platform == "win32", system_root.map(str::to_owned))
}

/// How an OpenShell command runs for a profile.
fn invoke(profile: &Value, args: &[String], platform: &str, system_root: Option<&str>) -> Result<shell::Invocation, Fail> {
    profile_of(profile, platform)?.invocation(&host_of(platform, system_root), args).map_err(refused)
}

/// How an OpenShell command runs for a profile: { file, args }.
pub fn command(profile: &Value, args: &[Value], platform: &str, system_root: Option<&str>) -> Result<Value, Fail> {
    let args: Vec<String> = args.iter().map(display).collect();
    let run = invoke(profile, &args, platform, system_root)?;
    Ok(json!({ "file": run.file, "args": run.args }))
}

fn root_of(dir: &str) -> bool {
    if cfg!(windows) {
        let d = dir.trim_end_matches(['\\', '/']);
        d.len() <= 2 || dir == "\\" || dir == "/"
    } else {
        dir == "/"
    }
}

/// A project folder, resolved: a directory, and not a filesystem's root.
pub fn source_dir(value: Option<&Value>) -> Result<String, Fail> {
    let dir = files::realpath(&text(value, "Project folder", 1024)?)?;
    let is_dir = std::fs::metadata(&dir).map_err(|e| files::FsError::of(e, "stat", &dir))?.is_dir();
    if !is_dir || root_of(&dir) {
        return fail("Choose a project directory, not a filesystem root.");
    }
    Ok(dir)
}

fn read_policy(value: Option<&Value>) -> Result<Option<shell::PolicyFile>, Fail> {
    if !truthy(value) {
        return Ok(None);
    }
    let file = files::realpath(&text(value, "Policy file", 1024)?)?;
    match shell::PolicyFile::read(std::path::Path::new(&file)) {
        Ok(p) => Ok(Some(p)),
        Err(adytum::Error::Io { source, .. }) => Err(files::FsError::of(source, "open", &file).into()),
        Err(e) => Err(refused(e)),
    }
}

/// A policy file, resolved and read: { file, content, hash }, or null.
pub fn policy_file(value: Option<&Value>) -> Result<Value, Fail> {
    Ok(read_policy(value)?.map_or(Value::Null, |p| json!({ "file": p.path.to_string_lossy(), "content": p.content, "hash": p.hash })))
}

/// One OpenShell integration: its tickets, where it runs, and the program
/// that collects text inside a sandbox.
pub struct OpenShell {
    pub tickets: Tickets,
    pub platform: String,
    pub system_root: Option<String>,
    pub collect_text: String,
}

pub type Shared = Rc<RefCell<OpenShell>>;

fn failure(f: Fail) -> Failure {
    if f.status == 0 {
        let mut m = Map::new();
        if !f.code.is_empty() {
            m.insert("code".into(), json!(f.code));
        }
        return Failure::with(f.message, m);
    }
    let mut m = Map::new();
    m.insert("status".into(), json!(f.status));
    m.insert("code".into(), json!(f.code));
    m.insert("integration".into(), json!(true));
    Failure::with(f.message, m)
}

/// What the sandbox jobs wait on: OpenShell's commands, the jobs'
/// records, and the text reviews (whose git, snapshots and time are the
/// `ReviewHost`'s).
#[async_trait(?Send)]
pub trait ShellHost: ReviewHost {
    /// A command run for at most `timeout_ms`: `{ stdout, stderr }`, or
    /// why it failed (its `code`, `stderr` and `stdout` with it).
    async fn run(&self, file: &str, args: &[String], timeout_ms: f64) -> Result<Value, Failure>;
    async fn records_list(&self) -> Result<Value, Failure>;
    async fn records_add(&self, value: &Value) -> Result<Value, Failure>;
    async fn records_update(&self, id: &Value, fields: &Value) -> Result<Value, Failure>;
    /// The text reviews the jobs share.
    fn reviews(&self) -> reviews::Shared;
    /// XenoNet's environment, which the reviews' git starts from.
    fn env(&self) -> Map<String, Value>;
}

/// Why a command didn't answer: what it failed with (its message, code and
/// stderr), or a refusal of XenoNet's own.
enum CallErr {
    Thrown(Failure),
    Own(Fail),
}

impl CallErr {
    fn code(&self) -> String {
        match self {
            CallErr::Thrown(e) => e.code().unwrap_or("").to_string(),
            CallErr::Own(f) => f.code.clone(),
        }
    }
    fn stderr(&self) -> String {
        match self {
            CallErr::Thrown(e) => e.field("stderr").map_or_else(String::new, display),
            CallErr::Own(_) => String::new(),
        }
    }
    fn thrown(self) -> Failure {
        match self {
            CallErr::Thrown(e) => e,
            CallErr::Own(f) => failure(f),
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().map(display).collect()
}

fn values(args: &[String]) -> Value {
    Value::Array(args.iter().map(|a| json!(a)).collect())
}

// A command's time limit, from its options: 15 seconds unless they say.
fn timeout_of(options: &Value) -> f64 {
    options["timeout"].as_f64().unwrap_or(15000.0)
}

async fn call(host: &dyn ShellHost, s: &Shared, profile: &Value, args: &[String], options: Value) -> Result<Value, CallErr> {
    let run = {
        let o = s.borrow();
        invoke(profile, args, &o.platform, o.system_root.as_deref())
    };
    let run = run.map_err(CallErr::Own)?;
    host.run(&run.file, &run.args, timeout_of(&options)).await.map_err(CallErr::Thrown)
}

fn parsed(text: &str) -> Result<Value, CallErr> {
    xenonet_text::json::parse(text).map_err(|e| CallErr::Own(Fail { status: 0, code: String::new(), message: e.message }))
}

fn name_of(name: &str) -> Result<shell::SandboxName, Failure> {
    shell::SandboxName::new(name).map_err(|e| failure(refused(e)))
}

fn job_label(name: &str) -> Result<shell::Label, Failure> {
    shell::Label::new(JOB_LABEL, name).map_err(|e| failure(refused(e)))
}

/// A host path as `openshell` sees it: the same path, or what `wslpath` says
/// for a WSL profile.
async fn linux_path(host: &dyn ShellHost, s: &Shared, profile: &Value, file: &str) -> Result<String, Failure> {
    if profile.get("backend").and_then(Value::as_str) != Some("wsl") {
        return Ok(file.to_string());
    }
    let run = {
        let o = s.borrow();
        let wsl = profile_of(profile, &o.platform).map_err(failure)?;
        wsl.path_translation(&host_of(&o.platform, o.system_root.as_deref()), file).map_err(|e| failure(refused(e)))?
    };
    let Some(run) = run else { return Ok(file.to_string()) };
    let out = host.run(&run.file, &run.args, 15000.0).await?;
    shell::parse_wslpath(&display(&out["stdout"])).map_err(|e| failure(refused(e)))
}

/// A new sandbox's name, of the 19 characters OpenShell takes at most.
fn sandbox_name() -> String {
    format!("xeno-{}", &b64::uuid().replace('-', "")[..14])
}

/// What a sandbox runs: the agent, the arguments of its headless turn, and
/// the task. The task follows `--`, or Pi, Codex and Claude Code each read one
/// that starts with a dash as an option. Pi still reads an argument that
/// starts with @ as a file to attach, `--` or not, so such a task goes in with
/// a space before it, which none of the three minds.
fn agent_command(agent: &str, headless: &[String], request: &str) -> Vec<String> {
    let task = if request.starts_with('@') { format!(" {request}") } else { request.to_owned() };
    std::iter::once(agent.to_owned()).chain(headless.iter().cloned()).chain(["--".to_owned(), task]).collect()
}

async fn job(host: &dyn ShellHost, id: &Value) -> Result<Value, Failure> {
    let list = host.records_list().await?;
    list.as_array()
        .into_iter()
        .flatten()
        .find(|r| xenonet_text::value::same(r.get("id"), Some(id)) && r.get("kind").and_then(Value::as_str) == Some("sandbox"))
        .cloned()
        .ok_or_else(|| failure(Fail { status: 404, code: "missing".into(), message: "No such sandbox job.".into() }))
}

async fn update(host: &dyn ShellHost, id: &Value, fields: Value) -> Result<Value, Failure> {
    host.records_update(id, &fields).await
}

/// status(profile): whether OpenShell and its gateway answer.
pub async fn status(host: &dyn ShellHost, s: &Shared, profile: &Value) -> Result<Value, Failure> {
    let backend = profile.get("backend").cloned().unwrap_or(Value::Null);
    let experimental = backend.as_str() == Some("wsl");
    let version = call(host, s, profile, &shell::version(), Value::Null).await;
    let listed = match &version {
        Ok(_) => call(host, s, profile, &shell::list(), Value::Null).await.is_ok(),
        Err(_) => false,
    };
    Ok(match (version, listed) {
        (Ok(v), true) => json!({ "ready": true, "version": clean(v.get("stdout"), 160), "backend": backend, "experimental": experimental }),
        _ => {
            json!({ "ready": false, "backend": backend, "experimental": experimental, "reason": "OpenShell or its active gateway is unavailable. Configure the gateway in this execution environment, then check again." })
        }
    })
}

/// preview(body): what a launch would run, step by step, and its ticket.
pub async fn preview(host: &dyn ShellHost, s: &Shared, body: &Value) -> Result<Value, Failure> {
    let t = host.now().await;
    s.borrow_mut().tickets.check(t).map_err(failure)?;
    let platform = s.borrow().platform.clone();
    let profile = json!({
        "backend": body.get("backend").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!(if platform == "win32" { "wsl" } else { "native" })),
        "distro": body.get("distro").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!("")),
    });
    {
        let o = s.borrow();
        invoke(&profile, &[], &o.platform, o.system_root.as_deref()).map_err(failure)?;
    }
    let f = |m: &str| failure(Fail { status: 400, code: "bad-request".into(), message: m.into() });
    // The agents a sandbox runs: the apps the registry gives the arguments
    // of a headless turn.
    let headless = body.get("agent").and_then(Value::as_str).and_then(xenonet_adapter::apps::app).and_then(|a| Some((a.id.clone(), a.headless.as_ref()?)));
    let (agent, headless) = headless.ok_or_else(|| f("Choose Pi, Codex or Claude Code."))?;
    let request = text(body.get("request"), "Task", 2000).map_err(failure)?;
    if has_credential(&request) {
        return Err(f("Attach credentials through an OpenShell provider, not the task."));
    }
    let image = text(body.get("image"), "Image", 240).map_err(failure)?;
    let image_ref = shell::ImageRef::new(&image).map_err(|e| failure(refused(e)))?;
    let provider = if truthy(body.get("provider")) { text(body.get("provider"), "Provider", 80).map_err(failure)? } else { String::new() };
    let provider_ref = if provider.is_empty() { None } else { Some(shell::ProviderName::new(&provider).map_err(|e| failure(refused(e)))?) };
    let source = if truthy(body.get("source")) { Some(source_dir(body.get("source")).map_err(failure)?) } else { None };
    if source.is_some() && body.get("upload") != Some(&json!(true)) {
        return Err(f("Confirm the project upload before previewing."));
    }
    let review = body.get("review") == Some(&json!(true));
    if review && source.is_none() {
        return Err(f("Choose a Git project for text change review."));
    }
    let policy_read = read_policy(body.get("policy")).map_err(failure)?;
    let policy = policy_read.as_ref().map_or(Value::Null, |p| json!({ "file": p.path.to_string_lossy(), "content": p.content, "hash": p.hash }));
    let baseline = if review { Some(reviews::prepare(host, &host.reviews(), &json!(source), &host.env()).await?) } else { None };
    let name = sandbox_name();
    let sandbox = shell::SandboxName::for_create(&name).map_err(|e| failure(refused(e)))?;
    let policy_path = if policy.is_null() { None } else { Some(linux_path(host, s, &profile, &display(&policy["file"])).await?) };
    let agent_args = agent_command(&agent, headless, &request);
    let collect = s.borrow().collect_text.clone();
    let mut create = shell::Create { name: sandbox.clone(), image: image_ref, label: Some(job_label(&name)?), provider: provider_ref, policy: policy_path, command: Vec::new() };
    let mut rest: Vec<Vec<String>> = Vec::new();
    if let Some(source) = &source {
        // OpenShell takes no create --upload together with a command:
        // the agent waits for the separate upload, and the task stays argv.
        let ready = format!("/tmp/{name}.ready");
        let workdir = if baseline.is_some() { "/workspace/project".to_string() } else { format!("/workspace/project/{}", NATIVE.basename(source, None)) };
        let cmd = if baseline.is_some() {
            r#"while [ ! -e "$1" ]; do sleep 1; done; shift; cd "$1" || exit 1; shift; "$@" < /dev/null; while :; do sleep 60; done"#
        } else {
            r#"while [ ! -e "$1" ]; do sleep 1; done; shift; cd "$1" || exit 1; shift; exec "$@" < /dev/null"#
        };
        create.command = ["/bin/sh", "-c", cmd, "xenonet-upload", ready.as_str(), workdir.as_str()].map(String::from).into_iter().chain(agent_args.iter().cloned()).collect();
        let sh = |script: &str, extra: &[&str]| {
            let mut v: Vec<String> = ["/bin/sh", "-c", script].map(String::from).to_vec();
            v.extend(extra.iter().map(|e| (*e).to_owned()));
            v
        };
        let node = |timeout: Option<u32>, args: &[&str]| shell::exec(&sandbox, timeout, &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
        rest.push(shell::exec(&sandbox, None, &sh("test ! -e /workspace/project", &[])));
        if baseline.is_some() {
            rest.push(node(None, &["/usr/local/bin/node", "--version"]));
        }
        let from = baseline.as_ref().map_or_else(|| source.clone(), |b| display(&b["upload"]));
        let up = linux_path(host, s, &profile, &from).await?;
        rest.push(shell::upload(&sandbox, &up, if baseline.is_some() { "/workspace" } else { "/workspace/project" }, baseline.is_some()).map_err(|e| failure(refused(e)))?);
        if baseline.is_some() {
            rest.push(node(Some(30), &["/usr/local/bin/node", "-e", collect.as_str()]));
        }
        rest.push(shell::exec(&sandbox, None, &sh(": > \"$1\"", &["xenonet-start", ready.as_str()])));
    } else {
        // Detached print-mode agents can wait for piped stdin to end.
        create.command = ["/bin/sh", "-c", "exec \"$@\" < /dev/null", "xenonet-print"].map(String::from).into_iter().chain(agent_args.iter().cloned()).collect();
    }
    let mut steps = vec![values(&shell::create(&create).map_err(|e| failure(refused(e)))?)];
    steps.extend(rest.iter().map(|r| values(r)));
    let value = json!({ "profile": profile, "name": name, "image": image, "agent": agent, "provider": provider, "source": source, "policy": policy, "steps": steps, "reviewId": baseline.as_ref().map_or(Value::Null, |b| b["id"].clone()), "taskHash": b64::sha256_hex(request.as_bytes()) });
    let commands: Vec<Value> = {
        let o = s.borrow();
        steps.iter().map(|st| command(&profile, st.as_array().map_or(&[][..], Vec::as_slice), &o.platform, o.system_root.as_deref())).collect::<Result<_, _>>().map_err(failure)?
    };
    let scope = baseline.as_ref().map(|b| {
        let mut m: Map<String, Value> = b.as_object().cloned().unwrap_or_default();
        m.shift_remove("upload");
        Value::Object(m)
    });
    let t = host.now().await;
    // Issued before the match, so the borrow ends before forgetting the
    // review awaits.
    let issued = s.borrow_mut().tickets.issue(value, t);
    let issued = match issued {
        Ok(i) => i,
        Err(e) => {
            if baseline.is_some() {
                let _ = host.reviews().borrow_mut().forget(&baseline.as_ref().map_or(Value::Null, |b| b["id"].clone()));
            }
            return Err(failure(e));
        }
    };
    let review_note = if baseline.is_some() {
        "Text review uploads only the frozen manifest below. The image needs /usr/local/bin/node. Its sandbox stays running after the agent exits until you delete it. A local baseline and retrieved changes stay on this computer until you forget the local review. "
    } else {
        ""
    };
    let mut out: Map<String, Value> = issued.as_object().cloned().unwrap_or_default();
    out.insert("command".into(), commands[0].clone());
    out.insert("commands".into(), Value::Array(commands));
    out.insert("baseline".into(), scope.unwrap_or(Value::Null));
    out.insert("policy".into(), policy.get("content").cloned().unwrap_or(Value::Null));
    out.insert("source".into(), json!(source));
    out.insert("note".into(), json!(format!("The selected image must contain the agent and /bin/sh. Print-mode stdin is closed. Uploads also need sleep and an unused /workspace/project path. Steps run in order; the agent waits for upload and starts in /workspace/project. {review_note}Existing providers can add network access. Inspect and delete the sandbox when finished.")));
    Ok(Value::Object(out))
}

/// launch(ticket): the previewed steps, in order, with the job recorded.
pub async fn launch(host: &dyn ShellHost, s: &Shared, ticket: &Value) -> Result<Value, Failure> {
    let list = host.records_list().await?;
    let live = list.as_array().into_iter().flatten().filter(|r| r.get("kind").and_then(Value::as_str) == Some("sandbox") && !sandbox_gone(r)).count();
    if live >= 64 {
        return Err(failure(Fail { status: 409, code: "busy".into(), message: "Delete or reconcile an old sandbox before launching another (64 maximum).".into() }));
    }
    let t = host.now().await;
    let value = s.borrow_mut().tickets.take(&display(ticket), t).map_err(failure)?;
    let changed = |m: &str| failure(Fail { status: 409, code: "changed".into(), message: m.into() });
    if truthy(value.get("source")) && source_dir(value.get("source")).map_err(failure)? != display(&value["source"]) {
        return Err(changed("The project folder changed. Preview again."));
    }
    if truthy(value.get("policy")) {
        let now_policy = read_policy(value["policy"].get("file")).map_err(failure)?;
        let previewed =
            shell::PolicyFile { path: display(&value["policy"]["file"]).into(), content: display(&value["policy"]["content"]), hash: display(&value["policy"]["hash"]) };
        match now_policy {
            Some(now) => previewed.unchanged_since(&now).map_err(|_| changed("The policy changed. Preview again."))?,
            None => return Err(changed("The policy changed. Preview again.")),
        }
    }
    if truthy(value.get("reviewId")) {
        reviews::launch(host, &host.reviews(), &value["reviewId"]).await?;
    }
    let steps: Vec<Value> = value["steps"].as_array().cloned().unwrap_or_default();
    let provider = value.get("provider").filter(|p| truthy(Some(p))).cloned().unwrap_or(Value::Null);
    let policy_hash = value.get("policy").and_then(|p| p.get("hash")).filter(|h| !h.is_null()).cloned().unwrap_or(Value::Null);
    let record = host.records_add(&json!({ "kind": "sandbox", "status": "creating", "name": value["name"], "profile": value["profile"], "image": value["image"], "agent": value["agent"], "provider": provider, "source": value["source"], "policyHash": policy_hash, "taskHash": value["taskHash"], "reviewId": value["reviewId"], "execution": "unknown", "launchSteps": steps.len(), "completedSteps": 0 })).await?;
    let collect = s.borrow().collect_text.clone();
    let mut completed = 0;
    let run = async {
        for (i, step) in steps.iter().enumerate() {
            let args = strings(step);
            let collecting = args.iter().any(|a| a == &collect);
            let options = if collecting { json!({ "timeout": 120000, "maxBuffer": 8 * 1024 * 1024 }) } else { json!({ "timeout": if i == 0 { CREATE_MS } else { 120000 } }) };
            let response = call(host, s, &value["profile"], &args, options).await?;
            if truthy(value.get("reviewId")) && collecting {
                let got = parsed(&display(&response["stdout"]))?;
                host.reviews().borrow_mut().verify_uploaded(&value["reviewId"], &got).map_err(|f| CallErr::Thrown(failure(f)))?;
            }
            completed = i + 1;
            host.records_update(&record["id"], &json!({ "completedSteps": completed })).await.map_err(CallErr::Thrown)?;
        }
        host.records_update(&record["id"], &json!({ "status": "created", "eventKind": "sandbox-created" })).await.map_err(CallErr::Thrown)
    };
    match run.await {
        Ok(r) => Ok(r),
        Err(err) => {
            // The command itself wasn't found, so nothing reached a gateway
            // and there's no sandbox to reconcile or delete.
            if err.code() == "ENOENT" && completed == 0 {
                return update(host, &record["id"], json!({ "status": "not-created", "eventKind": "runtime-unavailable", "reason": "XenoNet couldn't find the openshell command, so no sandbox was made. Install OpenShell where XenoNet's service can run it, then check the gateway." })).await;
            }
            let stderr = err.stderr();
            let denied = shell::policy_denied(&stderr);
            // A lost CLI connection can leave a sandbox running. Never retry
            // or delete it implicitly; its unique name lets inspection
            // reconcile it.
            let (kind, reason) = if denied {
                ("execution-policy-denial", "OpenShell reported policy_denied. Inspect its effective policy.")
            } else {
                ("runtime-unavailable", "Creation did not complete locally. Inspect the gateway before retrying; the sandbox may exist.")
            };
            update(host, &record["id"], json!({ "status": "creation-unknown", "eventKind": kind, "reason": reason })).await
        }
    }
}

/// What a command printed, or that it couldn't and why.
fn said_by(r: Result<Value, CallErr>) -> Value {
    match r {
        Ok(out) => out.get("stdout").cloned().unwrap_or(Value::Null),
        Err(e) => {
            let why = e.stderr();
            json!(if why.trim().is_empty() { "Unavailable.".to_string() } else { format!("Unavailable: {}", why.trim()) })
        }
    }
}

/// The gateway's phase for a sandbox, with how its main program exited once
/// it has: a phase alone doesn't say whether a stopped one worked.
fn phase_said(sandbox: &Value) -> String {
    let phase = shell::phase_of(sandbox).map_or_else(|| "unknown".to_string(), |p| display(&p));
    match sandbox.get("exit_code").and_then(Value::as_i64) {
        Some(code) => format!("{phase}, exit code {code}"),
        None => phase,
    }
}

/// inspect(id): the sandbox, its policy and recent logs, read now.
pub async fn inspect(host: &dyn ShellHost, s: &Shared, id: &Value) -> Result<Value, Failure> {
    let value = job(host, id).await?;
    match value.get("status").and_then(Value::as_str) {
        Some("deleted") => return Err(failure(Fail { status: 404, code: "missing".into(), message: "This sandbox was deleted.".into() })),
        Some("not-created") => return Err(failure(Fail { status: 404, code: "missing".into(), message: "No sandbox was made for this job.".into() })),
        _ => {}
    }
    let name = name_of(&display(&value["name"]))?;
    let profile = &value["profile"];
    let got = call(host, s, profile, &shell::get(&name), Value::Null).await.map_err(CallErr::thrown)?;
    let sandbox = xenonet_text::json::parse(&display(&got["stdout"])).map_err(|e| Failure::with(e.message, Map::new()))?;
    // The sandbox itself answered, so one of these refusing (a sandbox with
    // no policy yet, say) is shown in its place.
    let policy = said_by(call(host, s, profile, &shell::policy_full(&name), Value::Null).await);
    let logs = said_by(call(host, s, profile, &shell::logs(&name, "10m"), Value::Null).await);
    // A deletion still pending stays pending: seeing the sandbox doesn't undo the request.
    let status = if value.get("status").and_then(Value::as_str) == Some("deletion-requested") { value["status"].clone() } else { json!("observed") };
    let t = host.now().await;
    update(host, id, json!({ "status": status, "checkedAt": xenonet_text::json::number(t) })).await?;
    let phase = json!(phase_said(&sandbox));
    // Logs are shown on request and never copied to the record store.
    Ok(
        json!({ "id": id, "sandbox": { "name": value["name"], "phase": clean(Some(&phase), 160) }, "policy": clean(Some(&policy), 64000), "logs": clean(Some(&logs), 64000), "audit": "A bounded snapshot of best-effort gateway logs; absence of an event does not establish that an operation was allowed." }),
    )
}

/// review(id): the job's local review, if it has one.
pub async fn review(host: &dyn ShellHost, id: &Value) -> Result<Value, Failure> {
    let value = job(host, id).await?;
    if !truthy(value.get("reviewId")) {
        return Ok(json!({ "available": false, "reason": "This job has no frozen text baseline. It supports inspection and deletion." }));
    }
    let viewed = host.reviews().borrow_mut().view(&value["reviewId"]).map_err(failure);
    match viewed {
        Ok(v) => {
            let mut m = Map::new();
            m.insert("available".into(), json!(true));
            for (k, x) in v.as_object().into_iter().flatten() {
                m.insert(k.clone(), x.clone());
            }
            Ok(Value::Object(m))
        }
        Err(e) if e.code() == Some("missing") => Ok(json!({ "available": false, "reason": "The local review was forgotten or is unavailable." })),
        Err(e) => Err(e),
    }
}

/// retrieve(id): the text the sandbox has now, reviewed against the
/// baseline.
pub async fn retrieve(host: &dyn ShellHost, s: &Shared, id: &Value) -> Result<Value, Failure> {
    let value = job(host, id).await?;
    if !truthy(value.get("reviewId")) || sandbox_gone(&value) {
        return Err(failure(Fail { status: 409, code: "unavailable".into(), message: "This job has no retrievable text baseline.".into() }));
    }
    host.reviews().borrow_mut().view(&value["reviewId"]).map_err(failure)?;
    let collect = s.borrow().collect_text.clone();
    let name = name_of(&display(&value["name"]))?;
    let got = async {
        let out = call(
            host,
            s,
            &value["profile"],
            &shell::exec(&name, Some(30), &["/usr/local/bin/node".to_owned(), "-e".to_owned(), collect.clone()]),
            json!({ "timeout": 45000, "maxBuffer": 8 * 1024 * 1024 }),
        )
        .await?;
        let got = parsed(&display(&out["stdout"]))?;
        let result = reviews::accept(host, &host.reviews(), &value["reviewId"], &got, &host.env()).await.map_err(CallErr::Thrown)?;
        let t = xenonet_text::json::number(host.now().await);
        let complete = truthy(result.get("result").and_then(|r| r.get("complete")));
        host.records_update(id, &json!({ "retrieval": if complete { "retrieved" } else { "incomplete" }, "retrievedAt": t })).await.map_err(CallErr::Thrown)?;
        Ok::<Value, CallErr>(result)
    };
    match got.await {
        Ok(result) => {
            let mut m = Map::new();
            m.insert("available".into(), json!(true));
            for (k, x) in result.as_object().into_iter().flatten() {
                m.insert(k.clone(), x.clone());
            }
            Ok(Value::Object(m))
        }
        Err(err) => {
            let t = host.now().await;
            update(host, id, json!({ "retrieval": "unavailable", "retrievalCheckedAt": xenonet_text::json::number(t) })).await?;
            if ["retrieval-invalid", "review-too-large", "review-capacity"].contains(&err.code().as_str()) {
                return Err(err.thrown());
            }
            Err(failure(Fail {
                status: 502,
                code: "retrieval-unavailable".into(),
                message:
                    "Changes could not be retrieved. The sandbox may be stopped, unavailable, changing, or outside the text limits. An earlier local review, if any, is retained."
                        .into(),
            }))
        }
    }
}

/// The job's review id, or "This job has no local review."
pub async fn review_of(host: &dyn ShellHost, id: &Value) -> Result<Value, Failure> {
    let value = job(host, id).await?;
    if !truthy(value.get("reviewId")) {
        return Err(failure(Fail { status: 400, code: "bad-request".into(), message: "This job has no local review.".into() }));
    }
    Ok(value["reviewId"].clone())
}

pub async fn export_review(host: &dyn ShellHost, id: &Value, revision: &Value) -> Result<Value, Failure> {
    let review = review_of(host, id).await?;
    host.reviews().borrow_mut().export(&review, revision).map_err(failure)
}

pub async fn forget_review(host: &dyn ShellHost, id: &Value) -> Result<Value, Failure> {
    let review = review_of(host, id).await?;
    let result = host.reviews().borrow_mut().forget(&review).map_err(failure)?;
    update(host, id, json!({ "reviewId": null, "retrieval": "forgotten" })).await?;
    Ok(result)
}

/// remove(id): asks for the sandbox's deletion, and records it deleted
/// only once the listing says it's gone.
pub async fn remove(host: &dyn ShellHost, s: &Shared, id: &Value) -> Result<Value, Failure> {
    let value = job(host, id).await?;
    if sandbox_gone(&value) {
        return Ok(value);
    }
    let name = name_of(&display(&value["name"]))?;
    let label = job_label(name.as_str())?;
    let _ = call(host, s, &value["profile"], &shell::delete(&name), json!({ "timeout": 60000 })).await;
    let listed = call(host, s, &value["profile"], &shell::list_labelled(&label), Value::Null).await;
    let gone = listed.ok().and_then(|l| shell::parse_list(&display(&l["stdout"])).ok()).is_some_and(|l| l.confirms_none());
    update(host, id, json!({ "status": if gone { "deleted" } else { "deletion-requested" }, "eventKind": if gone { "sandbox-deleted" } else { "sandbox-deletion-requested" } }))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn why<T: std::fmt::Debug>(r: Result<T, Fail>) -> String {
        r.map_or_else(|f| f.message, |v| format!("taken: {v:?}"))
    }

    #[test]
    fn a_command_is_argv_for_native_or_a_named_wsl_distribution() {
        let args = [json!("sandbox"), json!("create"), json!("--from"), json!("; rm -rf ~")];
        assert_eq!(command(&json!({ "backend": "native" }), &args, "darwin", None).unwrap(), json!({ "file": "openshell", "args": args }));
        assert_eq!(command(&json!({}), &args, "linux", None).unwrap()["file"], json!("openshell"));
        let wsl = command(&json!({ "backend": "wsl", "distro": "Ubuntu-24.04" }), &args, "win32", Some("D:\\Windows")).unwrap();
        assert_eq!(wsl["args"].as_array().unwrap()[..4], [json!("--distribution"), json!("Ubuntu-24.04"), json!("--exec"), json!("openshell")]);
        assert_eq!(wsl["file"], json!(NATIVE.join(&["D:\\Windows", "System32", "wsl.exe"])));
        assert_eq!(wsl["args"][7], json!("; rm -rf ~"), "the input stays one literal argument");
        assert_eq!(why(command(&json!({ "backend": "docker" }), &args, "linux", None)), "Choose native or WSL execution.");
        assert_eq!(why(command(&json!({ "backend": "wsl", "distro": "Ubuntu" }), &args, "linux", None)), "WSL profiles are available on Windows only.");
        for distro in [json!("Ubuntu; calc"), json!("Ubuntu 24.04"), json!("Ub\u{fc}ntu"), json!("a&b")] {
            assert_eq!(
                why(command(&json!({ "backend": "wsl", "distro": distro }), &args, "win32", None)),
                "Not a valid WSL distribution: a plain word of at most 80 characters.",
                "{distro}"
            );
        }
        assert_eq!(why(command(&json!({ "backend": "wsl", "distro": "x".repeat(81) }), &args, "win32", None)), "WSL distribution must be text, at most 80 characters.");
        let f = command(&json!({ "backend": "native" }), &args, "win32", None).unwrap_err();
        assert_eq!((f.status, f.code.as_str()), (409, "unavailable"));
        // What wsl --list prints, in UTF-16 with its NULs, names only.
        assert_eq!(wsl_profiles("U\0b\0u\0n\0t\0u\0\r\n\0docker-desktop\r\nbad name\r\n"), json!([{ "backend": "wsl", "distro": "Ubuntu" }]));
    }

    // Pi 1.11.0, Codex 0.180.0 and Claude Code 2.1.357 each take what
    // follows -- as the task; without it, a task that starts with a dash is
    // an unknown option.
    #[test]
    fn a_task_is_never_read_as_an_option_or_a_file() {
        let of = |agent: &str, task: &str| {
            let headless = xenonet_adapter::apps::app(agent).and_then(|a| a.headless.clone()).expect("runs headless");
            agent_command(agent, &headless, task)
        };
        assert_eq!(of("pi", "- list the files"), ["pi", "--print", "--", "- list the files"]);
        assert_eq!(of("codex", "--help"), ["codex", "exec", "--", "--help"]);
        assert_eq!(of("claude", "fix it"), ["claude", "-p", "--", "fix it"]);
        assert_eq!(of("pi", "@README.md is out of date"), ["pi", "--print", "--", " @README.md is out of date"], "not a file to attach");
    }

    // Every step's arguments, as Adytum's driver writes them, against the
    // options the real openshell lists (integrations/openshell/probe.mjs).
    #[test]
    fn every_step_uses_options_openshell_has() {
        let cli: Value = serde_json::from_str(include_str!("../../../../../integrations/openshell/contract/cli.json")).unwrap();
        let name = shell::SandboxName::new("xeno-1").unwrap();
        let label = job_label("xeno-1").unwrap();
        let argv = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let create = shell::create(&shell::Create {
            name: name.clone(),
            image: shell::ImageRef::new("registry.example/agent:1").unwrap(),
            label: Some(label.clone()),
            provider: Some(shell::ProviderName::new("made-up").unwrap()),
            policy: Some("/policy.yaml".into()),
            command: argv(&["pi", "--print"]),
        });
        let steps = [
            create.unwrap(),
            shell::list(),
            shell::list_labelled(&label),
            shell::get(&name),
            shell::exec(&name, Some(30), &argv(&["node", "--version"])),
            shell::upload(&name, "/from", "/to", true).unwrap(),
            shell::delete(&name),
            shell::policy_full(&name),
            shell::logs(&name, "10m"),
        ];
        let mut used: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for step in &steps {
            let words = if step[0] == "logs" { 1 } else { 2 };
            let command = step[..words].join(" ");
            let has = cli[&command]["options"].as_object().unwrap_or_else(|| panic!("{command} isn't in the contract"));
            for option in step.iter().take_while(|a| *a != "--").filter(|a| a.starts_with('-')) {
                let option = if option == "-o" { "--output" } else { option };
                let written = has.get(option).and_then(Value::as_str).unwrap_or_else(|| panic!("openshell {command} has no {option}"));
                assert!(written.contains(option), "{command}: {written}");
                used.insert(format!("{command} {option}"));
            }
        }
        let listed: usize = cli.as_object().unwrap().values().map(|c| c["options"].as_object().unwrap().len()).sum();
        assert_eq!(used.len(), listed, "the contract holds only what's used: {used:?}");
    }

    #[test]
    fn a_sandboxs_name_and_wait_are_within_the_gateways_limits() {
        let gateway: Value = serde_json::from_str(include_str!("../../../../../integrations/openshell/contract/gateway.json")).unwrap();
        let longest = gateway["longestName"].as_u64().unwrap() as usize;
        assert!(shell::SandboxName::for_create(&"x".repeat(longest)).is_ok() && shell::SandboxName::for_create(&"x".repeat(longest + 1)).is_err());
        assert!(sandbox_name().len() <= longest, "{}", sandbox_name());
        assert!(u64::from(CREATE_MS) > gateway["createSeconds"].as_u64().unwrap() * 1000, "XenoNet outwaits OpenShell");
    }

    // What the real openshell printed of a made-up gateway's sandbox.
    #[test]
    fn reads_what_openshell_prints() {
        let real: Value = serde_json::from_str(include_str!("../../../../../integrations/openshell/contract/sandbox.json")).unwrap();
        let page = |k: &str| shell::parse_list(&real[k].to_string()).unwrap();
        assert!(!page("list").confirms_none() && page("list of none").confirms_none());
        assert_eq!((phase_said(&real["list"]["sandboxes"][0]), phase_said(&real["get"])), ("Ready".to_string(), "Completed, exit code 0".to_string()));
        assert_eq!(phase_said(&json!({})), "unknown");
        // The task went to the gateway as XenoNet writes it.
        assert_eq!(real["created"]["command"], json!(agent_command("pi", &["--print".to_owned()], "- list; the files")));
        assert_eq!(real["created"]["labels"][JOB_LABEL], real["created"]["name"]);
        assert_eq!(real["created"]["waits"], json!(true), "create waits for the sandbox to be ready, --detach or not");
    }

    #[test]
    fn a_policy_or_logs_that_cant_be_read_say_why() {
        assert_eq!(said_by(Ok(json!({ "stdout": "version: 1\n" }))), json!("version: 1\n"));
        let mut fields = Map::new();
        fields.insert("stderr".into(), json!("no active policy configured for sandbox\n"));
        assert_eq!(said_by(Err(CallErr::Thrown(Failure::with("Command failed", fields)))), json!("Unavailable: no active policy configured for sandbox"));
        assert_eq!(said_by(Err(CallErr::Thrown(Failure::msg("Command failed")))), json!("Unavailable."));
    }

    #[test]
    fn a_project_is_a_folder_and_a_policy_a_small_file() {
        let dir = std::env::temp_dir().join(format!("xenonet-openshell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("project")).unwrap();
        let at = |p: &str| json!(dir.join(p).to_string_lossy());
        assert_eq!(source_dir(Some(&at("project"))).unwrap(), files::realpath(&dir.join("project").to_string_lossy()).unwrap());
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        assert_eq!(why(source_dir(Some(&json!(root)))), "Choose a project directory, not a filesystem root.");
        std::fs::write(dir.join("policy.yaml"), "version: 1\n").unwrap();
        assert_eq!(why(source_dir(Some(&at("policy.yaml")))), "Choose a project directory, not a filesystem root.");
        assert!(why(source_dir(Some(&at("missing")))).starts_with("ENOENT"));
        assert_eq!(why(source_dir(Some(&json!("  ")))), "Project folder must be text, at most 1024 characters.");
        assert_eq!(why(source_dir(None)), "Project folder must be text, at most 1024 characters.");
        assert_eq!(policy_file(Some(&json!(""))), Ok(Value::Null));
        assert_eq!(policy_file(Some(&at("policy.yaml"))).unwrap()["hash"], json!(b64::sha256_hex(b"version: 1\n")));
        std::fs::write(dir.join("big.yaml"), vec![b'#'; 256 * 1024 + 1]).unwrap();
        for p in ["big.yaml", "project"] {
            assert_eq!(why(policy_file(Some(&at(p)))), "Not a valid policy file: a regular file of at most 256 KiB.", "{p}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

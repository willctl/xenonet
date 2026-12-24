//! The agent programs on this machine, behind one interface: where each is, whether it is signed
//! in, a clean environment for it, one isolated call (a prompt and a JSON schema in, the answer,
//! its usage and its time out), and what kind of failure it was.
//!
//! A call is paid by the program's own sign-in, and has nothing of the person's setup in it: no
//! settings, hooks, skills, memory or MCP servers but the one the caller gives. No credential file
//! is read here: whether one is there and when it changed is all this looks at, and the program
//! itself says the rest.
//!
//! Everything blocks, on threads of its own where it must: Xenolith's hook and tray link this, and
//! they carry no async runtime. Each program is one module (`claude`, `codex`), and nothing outside
//! it names one.

mod child;
mod claude;
mod codex;
mod failure;
mod find;

pub use failure::{classify, retry_at, Failure, Kind};
pub use find::{find_program, start_with};

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Where one program is on this machine and whose folders it uses.
#[derive(Clone, Debug, Default)]
pub struct Place {
    /// Where the person says the program is. A bare name, or a path that went away (a Node upgrade
    /// moves npm's programs), is looked for.
    pub path: Option<PathBuf>,
    /// The home folder.
    pub home: PathBuf,
    /// The program's own folder (its sign-in, its settings) when it isn't the usual one.
    pub config_dir: Option<PathBuf>,
    /// The person's folder, whose sign-in the one in `config_dir` may use when it has none.
    pub persons_dir: Option<PathBuf>,
    /// The `node` that runs a program written in JavaScript, when the caller knows it.
    pub node: Option<PathBuf>,
    /// Variables to add to this process's own. The ones that change who pays are taken out of both.
    pub env: Vec<(String, String)>,
}

impl Place {
    /// Whether the program would see a variable, before anything is taken out.
    fn has_var(&self, name: &str) -> bool {
        self.env.iter().any(|(k, v)| k == name && !v.is_empty()) || std::env::var_os(name).is_some_and(|v| !v.is_empty())
    }
}

/// The one MCP server a call may give the program, and the tools of it the model may call.
#[derive(Clone, Debug)]
pub struct McpServer {
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub tools: Vec<String>,
}

/// One isolated call.
pub struct Call<'a> {
    pub model: &'a str,
    pub effort: &'a str,
    pub prompt: &'a str,
    pub schema: &'a Value,
    /// Names the schema's file, for a program that reads it from one.
    pub schema_name: &'a str,
    /// A folder for the call's own files; the program runs in an empty `work` inside. Calls at the
    /// same time may share it.
    pub run_dir: &'a Path,
    pub server: Option<&'a McpServer>,
    pub timeout: Duration,
    /// Set from another thread to stop the call.
    pub abort: &'a AtomicBool,
}

impl Call<'_> {
    /// The empty folder the program runs in, made when it isn't there.
    fn work_dir(&self) -> Result<PathBuf, Failure> {
        let dir = self.run_dir.join("work");
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(Kind::Other, e.to_string(), 0))?;
        Ok(dir)
    }
}

/// What a call gave back.
#[derive(Clone, Debug)]
pub struct Answer {
    /// The JSON the schema asked for, as the program returned it.
    pub output: Value,
    /// The token counts, under the program's own names.
    pub usage: Value,
    pub ms: i64,
}

impl Answer {
    /// The output as a type of the caller's.
    pub fn read<T: serde::de::DeserializeOwned>(&self) -> Result<T, Failure> {
        T::deserialize(&self.output).map_err(|e| Failure::new(Kind::BadOutput, format!("the model's answer is not what was asked for: {e}"), self.ms))
    }
}

/// A tool the model called.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    /// The MCP server it is on; None for a tool of the program's own.
    pub server: Option<String>,
    pub tool: String,
    pub arguments: Value,
}

/// A step of a call as it happens, the same whichever program runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    ToolStarted(ToolCall),
    ToolDone {
        call: ToolCall,
        /// MCP content blocks.
        content: Value,
        /// Why the call failed. Some with no words when the program gave none.
        error: Option<String>,
    },
    Said {
        id: String,
        text: String,
    },
    /// Something the program said that has no place above, by its own name for it, so that a new
    /// kind of message shows up instead of going missing.
    Unknown {
        kind: String,
    },
}

/// A model the account may use, as the program lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub slug: String,
    pub alias: Option<String>,
    pub name: String,
    pub description: String,
    pub efforts: Vec<Value>,
    /// Shown in the program's own picker, not only under "more".
    pub listed: bool,
}

/// An agent program. A new one is a module with this in it and a line in `ALL`.
pub trait Program: Sync {
    /// Its id, which is its command's name too.
    fn id(&self) -> &'static str;
    /// Its name, for the person.
    fn name(&self) -> &'static str;
    /// The account its sign-in is for, for the person.
    fn account(&self) -> &'static str;
    /// Whether it runs this model.
    fn runs(&self, model: &str) -> bool;
    /// The files whose change means someone signed in or out. Only their times are for looking at.
    fn credentials(&self, place: &Place) -> Vec<PathBuf>;
    /// Whether it says it is signed in. It may still be refused when it runs.
    fn signed_in(&self, place: &Place, program: &Path) -> bool;
    /// Signs in, on this terminal.
    fn sign_in(&self, place: &Place, program: &Path) -> std::io::Result<ExitStatus>;
    /// Runs a call. `on_event` is told of each step; if it panics, the call goes on.
    fn run(&self, place: &Place, program: &Path, call: &Call<'_>, on_event: &mut dyn FnMut(&Event)) -> Result<Answer, Failure>;

    /// The models the account may use, for a program that can be asked.
    fn models(&self, _place: &Place, _program: &Path) -> Option<Vec<Model>> {
        None
    }
    /// Makes `config_dir` use the sign-in in `persons_dir`, when it has none, or with `replace` also
    /// in place of its own, refused one. Whether that changed anything.
    fn share_sign_in(&self, _place: &Place, _replace: bool) -> bool {
        false
    }
    /// Whether `config_dir` uses the person's sign-in.
    fn shares_sign_in(&self, _place: &Place) -> bool {
        false
    }
    /// The program: where the person says, else on the PATH, else in the usual places.
    fn find(&self, place: &Place) -> Option<PathBuf> {
        let said = place.path.as_ref().filter(|p| p.components().count() > 1 && p.is_file());
        said.cloned().or_else(|| find_program(self.id(), &place.home, std::env::var_os("PATH"), self.own_dirs(&place.home)))
    }
    /// Where its own installer puts it, besides the usual places.
    fn own_dirs(&self, _home: &Path) -> Vec<PathBuf> {
        vec![]
    }
}

/// Every program there is.
pub static ALL: [&dyn Program; 2] = [&claude::Claude, &codex::Codex];

pub fn by_id(id: &str) -> Option<&'static dyn Program> {
    ALL.into_iter().find(|p| p.id() == id)
}

/// The program that runs a model. None: none here does.
pub fn of_model(model: &str) -> Option<&'static dyn Program> {
    ALL.into_iter().find(|p| p.runs(model))
}

/// A model name as the programs take it on their command lines. It may come from a file anyone can
/// write, so only these characters pass.
pub fn valid_model(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c))
}

/// Tells the listener of a step. One that panics must not break the call.
fn tell(on_event: &mut dyn FnMut(&Event), e: &Event) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_event(e)));
}

/// A path as both programs' settings take it on every system.
fn slashes(p: &str) -> String {
    p.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_model_names_its_program() {
        let id = |m: &str| of_model(m).map(Program::id);
        for m in ["claude-sonnet-5-6", "claude-haiku-4-5-20251001", "sonnet", "Opus"] {
            assert_eq!(id(m), Some("claude"), "{m}");
        }
        for m in ["gpt-6.1-sol", "o9", "codex-mini", "a-name-openai-has-yet-to-use"] {
            assert_eq!(id(m), Some("codex"), "{m}");
        }
        for m in ["grok-5", "Grok-code-fast", "gemini-3-pro", "deepseek-v4", "xai.grok-5"] {
            assert_eq!(id(m), None, "{m}");
        }
        assert!(ALL.iter().all(|p| by_id(p.id()).is_some_and(|q| q.name() == p.name())));
    }

    #[test]
    fn an_answer_is_read_as_a_type() {
        let a = Answer { output: json!(["a", "b"]), usage: Value::Null, ms: 7 };
        assert_eq!(a.read::<Vec<String>>().unwrap(), ["a", "b"]);
        let e = a.read::<u32>().unwrap_err();
        assert_eq!((e.kind, e.ms), (Kind::BadOutput, 7));
    }

    #[test]
    fn a_listener_that_panics_does_not_end_the_call() {
        tell(&mut |_| panic!("the listener's own fault"), &Event::Unknown { kind: "x".into() });
    }
}

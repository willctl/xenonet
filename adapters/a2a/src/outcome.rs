//! What an outside agent's task states mean for XenoNet (revision 26),
//! from a2a-lf's stream events:
//!
//! ```text
//!   submitted, working   Working: under way, with what it said of it
//!   (an artifact)        Artifact: the result so far
//!   completed            Done: the result, what its artifacts say with the
//!                        status's words before them when they add any
//!   input-required       AsksAgent: a question for the agent that delegated
//!   auth-required        AsksPerson: a question for the person; XenoNet never
//!                        sends a credential for it
//!   failed, rejected,    Ended, with why
//!   canceled
//! ```
//!
//! A plain Message in answer, with no task, is the result. Every word is
//! `Information`, with the bearer taken out.

use crate::bearer::{self, Bearer};
use ::a2a::{Artifact, Part, PartContent, StreamResponse, TaskState, TaskStatus};
use xenonet_authz::Information;

/// The most of one text XenoNet passes on.
pub const TEXT_MAX: usize = 64 << 10;

/// How a task ended without a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Failed,
    Rejected,
    Canceled,
}

impl Ended {
    pub fn as_str(self) -> &'static str {
        match self {
            Ended::Failed => "failed",
            Ended::Rejected => "rejected",
            Ended::Canceled => "canceled",
        }
    }
}

/// One thing a delegated task did.
#[derive(Debug)]
pub enum Update {
    Working {
        task: String,
        context: String,
        note: Option<Information<String>>,
    },
    /// `text` is every artifact so far, not this event's piece alone.
    Artifact {
        task: String,
        context: String,
        text: Information<String>,
    },
    Done {
        task: Option<String>,
        context: Option<String>,
        text: Information<String>,
    },
    AsksAgent {
        task: String,
        context: String,
        question: Information<String>,
    },
    AsksPerson {
        task: String,
        context: String,
        question: Information<String>,
    },
    Ended {
        task: String,
        context: String,
        how: Ended,
        why: Information<String>,
    },
}

impl Update {
    /// Whether the task is over, or waits on someone: the stream ends there.
    pub fn stops(&self) -> bool {
        !matches!(self, Update::Working { .. } | Update::Artifact { .. })
    }

    /// The task it's about, when it names one.
    pub fn task(&self) -> Option<&str> {
        match self {
            Update::Working { task, .. } | Update::Artifact { task, .. } | Update::AsksAgent { task, .. } | Update::AsksPerson { task, .. } | Update::Ended { task, .. } => {
                Some(task)
            }
            Update::Done { task, .. } => task.as_deref(),
        }
    }

    /// The conversation it's in, when it names one: what the next task
    /// goes on from, however this one stopped.
    pub fn context(&self) -> Option<&str> {
        let context = match self {
            Update::Working { context, .. }
            | Update::Artifact { context, .. }
            | Update::AsksAgent { context, .. }
            | Update::AsksPerson { context, .. }
            | Update::Ended { context, .. } => Some(context.as_str()),
            Update::Done { context, .. } => context.as_deref(),
        };
        context.filter(|c| !c.is_empty())
    }
}

/// A task's artifacts as they came: each one's text by its id, in the
/// order they began.
#[derive(Default)]
pub struct Artifacts(Vec<(String, String)>);

impl Artifacts {
    /// Takes `artifact` in: more of the one with its id when `append` says
    /// so, else that one anew. What comes after `TEXT_MAX` isn't kept,
    /// since `info` would cut it.
    fn take(&mut self, artifact: &Artifact, append: bool) {
        let at = self.0.iter().position(|(id, _)| *id == artifact.artifact_id).unwrap_or_else(|| {
            self.0.push((artifact.artifact_id.clone(), String::new()));
            self.0.len() - 1
        });
        if !append {
            self.0[at].1.clear();
        }
        if self.0[..=at].iter().map(|(_, t)| t.len()).sum::<usize>() <= TEXT_MAX {
            self.0[at].1.push_str(&artifact_text(&artifact.parts));
        }
    }

    /// What they say, a blank line between two.
    fn text(&self) -> String {
        let all: Vec<&str> = self.0.iter().map(|(_, t)| t.as_str()).filter(|t| !t.is_empty()).collect();
        all.join("\n\n")
    }
}

/// `text`, cut to `TEXT_MAX` on a character boundary.
fn cut(text: &str) -> &str {
    if text.len() <= TEXT_MAX {
        return text;
    }
    let mut end = TEXT_MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// What remote words become: Information, without the bearer, cut short
/// (in that order, so the cut never leaves half a bearer).
pub(crate) fn info(bearer: Option<&Bearer>, text: &str) -> Information<String> {
    Information::new(cut(&bearer::redact(bearer, text)).to_string())
}

/// A part's text, or a word for one XenoNet doesn't pass on.
fn part(p: &Part) -> &str {
    match &p.content {
        PartContent::Text(t) => t,
        PartContent::Raw(_) | PartContent::Url(_) => "(a file, which XenoNet doesn't pass on)",
        PartContent::Data(_) => "(structured data, which XenoNet doesn't pass on)",
    }
}

/// A message's parts as text, each on its own line.
pub(crate) fn text_of(parts: &[Part]) -> String {
    let words: Vec<&str> = parts.iter().map(part).collect();
    words.join("\n")
}

/// An artifact's parts as text. Text parts run on: an agent that streams
/// one a few words at a time keeps each piece as a part of it, so its task
/// read again says them that way.
fn artifact_text(parts: &[Part]) -> String {
    let mut out = String::new();
    let mut ran_on = true;
    for p in parts {
        let text = matches!(p.content, PartContent::Text(_));
        let runs_on = text && ran_on;
        if !out.is_empty() && !runs_on {
            out.push('\n');
        }
        out.push_str(part(p));
        ran_on = text;
    }
    out
}

fn said(status: &TaskStatus) -> Option<String> {
    status.message.as_ref().map(|m| text_of(&m.parts)).filter(|t| !t.trim().is_empty())
}

fn by_state(task: String, context: String, status: &TaskStatus, artifacts: &str, bearer: Option<&Bearer>) -> Update {
    let note = said(status);
    let words = |default: &str| info(bearer, note.as_deref().unwrap_or(default));
    match status.state {
        TaskState::Unspecified | TaskState::Submitted | TaskState::Working => Update::Working { task, context, note: note.as_deref().map(|n| info(bearer, n)) },
        TaskState::Completed => {
            // "Done" beside a report is said before it. Words the artifacts
            // say too aren't said twice, since some agents (XenoNet's own
            // server is one) send their reply as both.
            let text = match note.as_deref() {
                Some(n) if artifacts.is_empty() => n.to_string(),
                Some(n) if !artifacts.contains(n.trim()) => format!("{n}\n\n{artifacts}"),
                _ => artifacts.to_string(),
            };
            Update::Done { task: Some(task), context: Some(context), text: info(bearer, &text) }
        }
        TaskState::InputRequired => Update::AsksAgent { task, context, question: words("The agent needs more from you to go on.") },
        TaskState::AuthRequired => {
            Update::AsksPerson { task, context, question: words("The agent asks to be signed in. XenoNet never sends a credential for it: sign in where the agent says.") }
        }
        TaskState::Failed => Update::Ended { task, context, how: Ended::Failed, why: words("The agent's task failed.") },
        TaskState::Rejected => Update::Ended { task, context, how: Ended::Rejected, why: words("The agent turned the task down.") },
        TaskState::Canceled => Update::Ended { task, context, how: Ended::Canceled, why: words("The task was canceled.") },
    }
}

/// One stream event as an update. `artifacts` is what the task's artifacts
/// said so far, and takes in this event's.
pub fn of(event: StreamResponse, artifacts: &mut Artifacts, bearer: Option<&Bearer>) -> Update {
    match event {
        StreamResponse::Task(t) => {
            for a in t.artifacts.iter().flatten() {
                artifacts.take(a, false);
            }
            by_state(t.id, t.context_id, &t.status, &artifacts.text(), bearer)
        }
        StreamResponse::Message(m) => Update::Done { task: m.task_id.clone(), context: m.context_id.clone(), text: info(bearer, &text_of(&m.parts)) },
        StreamResponse::StatusUpdate(e) => by_state(e.task_id, e.context_id, &e.status, &artifacts.text(), bearer),
        StreamResponse::ArtifactUpdate(e) => {
            artifacts.take(&e.artifact, e.append == Some(true));
            Update::Artifact { task: e.task_id, context: e.context_id, text: info(bearer, &artifacts.text()) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::a2a::{Message, Role, TaskStatusUpdateEvent};

    fn status(state: TaskState, text: Option<&str>) -> StreamResponse {
        let message = text.map(|t| Message::new(Role::Agent, vec![Part::text(t)]));
        StreamResponse::StatusUpdate(TaskStatusUpdateEvent {
            task_id: "t1".into(),
            context_id: "c1".into(),
            status: TaskStatus { state, message, timestamp: None },
            metadata: None,
        })
    }

    fn artifact(id: &str, parts: &[&str]) -> Artifact {
        Artifact { artifact_id: id.into(), name: None, description: None, parts: parts.iter().map(|p| Part::text(*p)).collect(), metadata: None, extensions: None }
    }

    fn said(text: &str) -> Artifacts {
        let mut a = Artifacts::default();
        a.take(&artifact("a1", &[text]), false);
        a
    }

    #[test]
    fn states_map() {
        assert!(matches!(of(status(TaskState::Submitted, None), &mut Artifacts::default(), None), Update::Working { .. }));
        assert!(matches!(of(status(TaskState::Working, Some("reading")), &mut Artifacts::default(), None), Update::Working { note: Some(_), .. }));
        let Update::Done { text, .. } = of(status(TaskState::Completed, None), &mut said("the answer"), None) else { panic!() };
        assert_eq!(text.read(), "the answer", "a completed status with no words: the artifacts");
        let Update::AsksAgent { question, .. } = of(status(TaskState::InputRequired, Some("Which branch?")), &mut Artifacts::default(), None) else { panic!() };
        assert_eq!(question.read(), "Which branch?");
        let Update::AsksPerson { question, .. } = of(status(TaskState::AuthRequired, None), &mut Artifacts::default(), None) else { panic!() };
        assert!(question.read().contains("never sends a credential"));
        for (state, how) in [(TaskState::Failed, Ended::Failed), (TaskState::Rejected, Ended::Rejected), (TaskState::Canceled, Ended::Canceled)] {
            let u = of(status(state, None), &mut Artifacts::default(), None);
            assert!(u.stops());
            assert!(matches!(u, Update::Ended { how: h, .. } if h == how));
        }
    }

    #[test]
    fn a_completed_tasks_words_go_before_its_artifacts() {
        let done = |note: &str| {
            let Update::Done { text, context, .. } = of(status(TaskState::Completed, Some(note)), &mut said("The report."), None) else { panic!() };
            assert_eq!(context.as_deref(), Some("c1"));
            text.read().clone()
        };
        assert_eq!(done("Done"), "Done\n\nThe report.");
        assert_eq!(done("The report."), "The report.", "sent as both, said once");
        let Update::Done { text, .. } = of(status(TaskState::Completed, Some("Done")), &mut Artifacts::default(), None) else { panic!() };
        assert_eq!(text.read(), "Done");
    }

    #[test]
    fn artifacts_add_up_by_id() {
        let mut a = said("one");
        a.take(&artifact("a2", &["tw"]), false);
        a.take(&artifact("a1", &[" more"]), true);
        a.take(&artifact("a2", &["two"]), false);
        assert_eq!(a.text(), "one more\n\ntwo", "append adds to its own artifact, else it's the artifact anew");
        a.take(&artifact("a1", &["one", " more"]), false);
        assert_eq!(a.text(), "one more\n\ntwo", "the pieces of a streamed one, read from the task");
        for _ in 0..4 {
            a.take(&artifact("a2", &[&"x".repeat(TEXT_MAX)]), true);
        }
        assert!(a.text().len() <= 2 * TEXT_MAX + 16, "what would be cut isn't kept");
    }

    #[test]
    fn the_bearer_never_comes_back() {
        let b = Bearer::new("sk-secret-0123456789".into()).unwrap();
        let Update::Ended { why, .. } = of(status(TaskState::Failed, Some("bad token sk-secret-0123456789")), &mut Artifacts::default(), Some(&b)) else { panic!() };
        assert_eq!(why.read(), "bad token [token]");
        let long = format!("{}sk-secret-0123456789", "a".repeat(TEXT_MAX - 5));
        assert!(!info(Some(&b), &long).read().contains("sk-"), "nor half of it, at the cut");
    }

    #[test]
    fn only_text_passes() {
        let parts = vec![Part::text("see"), Part::url("https://x/a.pdf"), Part::data(serde_json::json!({ "a": 1 }))];
        assert_eq!(text_of(&parts), "see\n(a file, which XenoNet doesn't pass on)\n(structured data, which XenoNet doesn't pass on)");
        let long = "é".repeat(TEXT_MAX);
        assert!(info(None, &long).read().len() <= TEXT_MAX);
    }
}

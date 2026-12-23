//! What an agent's `session/request_permission` becomes: a XenoNet prompt
//! the host holds until it's answered, and the one option its answer
//! picks.

use crate::schema::{
    ContentBlock, PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest, SelectedPermissionOutcome, SessionId, ToolCallContent,
    ToolCallUpdateFields, ToolKind,
};
use serde_json::{json, Value};
use xenonet_authz::{act_hash, Act, Action, AnswerDecision, AskId, Authority, Authorized, Information, PromptKind};

/// A permission prompt from an agent's session, for the host to hold and
/// ask: the ask's id (XenoNet's, made here, which an Allow must name), the
/// session, the tool call, its kind, and the agent's words for it, which
/// inform and never authorize.
#[derive(Debug)]
pub struct Prompt {
    pub ask: AskId,
    pub session: SessionId,
    pub tool: String,
    /// The kind the agent gives its tool call, as XenoNet sorts prompts.
    /// It's the agent's word, as a hook's tool name is.
    pub kind: PromptKind,
    pub title: Information<String>,
    pub input: Information<Value>,
}

impl Prompt {
    pub(crate) fn of(req: &RequestPermissionRequest) -> Prompt {
        let hex = xenonet_os::random_uuid().replace('-', "");
        let f = &req.tool_call.fields;
        Prompt {
            ask: AskId::new(&format!("ask_{hex}")).expect("ask_ and hex digits are an id"),
            session: req.session_id.clone(),
            tool: req.tool_call.tool_call_id.0.to_string(),
            kind: f.kind.map_or(PromptKind::Tool, prompt_kind),
            title: Information::new(f.title.clone().unwrap_or_default()),
            input: Information::new(input_of(f)),
        }
    }
}

/// What the call would do, as the prompt shows it: its raw input, which ACP
/// leaves optional and some agents don't send (Gemini CLI). Without one, a
/// command is the call's whole title (a prompt's own is cut short) and what
/// the call says beside it, and the files are those its diffs and locations
/// name; so nobody is asked to allow a call they can't read, and what warns
/// of a command that reads the environment sees it.
fn input_of(f: &ToolCallUpdateFields) -> Value {
    if let Some(raw) = f.raw_input.as_ref().filter(|v| !v.is_null()) {
        return raw.clone();
    }
    let title = f.title.clone().unwrap_or_default();
    let mut said = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut names = |path: &std::path::Path| {
        let path = path.to_string_lossy().into_owned();
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    for c in f.content.iter().flatten() {
        match c {
            ToolCallContent::Diff(d) => names(&d.path),
            ToolCallContent::Content(c) => {
                if let ContentBlock::Text(t) = &c.content {
                    said.push(t.text.as_str());
                }
            }
            _ => {}
        }
    }
    for l in f.locations.iter().flatten() {
        names(&l.path);
    }
    let said = said.join("\n");
    if f.kind == Some(ToolKind::Execute) {
        return json!({ "command": format!("{title}\n{said}").trim() });
    }
    let mut input = json!({ "title": title, "said": said });
    // Every file under `path`, which the prompt shows first and the warning
    // about reading the environment looks at. Under a name of its own a list
    // came after `said`, past where a long prompt is cut, with no warning.
    if !paths.is_empty() {
        input["path"] = json!(paths.join(", "));
    }
    input
}

/// An ACP tool call's kind, as XenoNet sorts prompts.
pub fn prompt_kind(kind: ToolKind) -> PromptKind {
    match kind {
        ToolKind::Read | ToolKind::Search => PromptKind::Read,
        ToolKind::Edit | ToolKind::Delete | ToolKind::Move => PromptKind::Edit,
        ToolKind::Execute => PromptKind::Command,
        ToolKind::Fetch => PromptKind::Web,
        _ => PromptKind::Tool,
    }
}

/// The host's answer to a prompt. An Allow carries what
/// `xenonet_authz::decide` allowed, which nothing else makes; a Deny needs
/// nothing, since it only narrows (and no answer by the hold's end is one).
#[derive(Debug)]
pub enum Answer {
    Allow(Box<Authorized>),
    Deny,
}

/// Whether `ok` allows the ask `ask`: an answer that allows, decided for
/// this very ask (its act's hash covers the ask's id and the Allow), on an
/// authority an Allow may rest on: the person's presence, an actor's allow
/// scope, or the person's delegation.
pub fn allows(ok: &Authorized, ask: &AskId) -> bool {
    let act = Act::Answer { ask: ask.clone(), decision: AnswerDecision::Allow };
    ok.action() == Action::Answer
        && *ok.act_hash() == act_hash(ok.resource(), &act)
        && matches!(ok.authority(), Authority::Presence { .. } | Authority::AllowScope { .. } | Authority::StandingGrant)
}

/// The option an answer picks: allow-once for an Allow that `allows` this
/// ask, reject-once for anything else. Never an always option, which the
/// agent would keep: one answer covers one call. When the agent offers no
/// such option, the request is answered as cancelled, which allows
/// nothing.
pub fn choose(options: &[PermissionOption], ask: &AskId, answer: &Answer) -> RequestPermissionOutcome {
    let allowed = matches!(answer, Answer::Allow(ok) if allows(ok, ask));
    pick(options, if allowed { PermissionOptionKind::AllowOnce } else { PermissionOptionKind::RejectOnce })
}

/// The option of this kind: each agent has ids and an order of its own, and
/// one (Grok Build) offers its lasting allow first.
fn pick(options: &[PermissionOption], want: PermissionOptionKind) -> RequestPermissionOutcome {
    options.iter().find(|o| o.kind == want).map_or(RequestPermissionOutcome::Cancelled, |o| RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(o.option_id.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(kinds: &[PermissionOptionKind]) -> Vec<PermissionOption> {
        kinds.iter().enumerate().map(|(i, k)| PermissionOption::new(format!("o{i}"), format!("option {i}"), *k)).collect()
    }

    fn picked(o: &RequestPermissionOutcome) -> Option<String> {
        match o {
            RequestPermissionOutcome::Selected(s) => Some(s.option_id.0.to_string()),
            _ => None,
        }
    }

    #[test]
    fn a_deny_picks_reject_once_and_never_an_always() {
        use PermissionOptionKind::*;
        let ask = AskId::new("ask_1").unwrap();
        let all = options(&[AllowAlways, RejectAlways, AllowOnce, RejectOnce]);
        assert_eq!(picked(&choose(&all, &ask, &Answer::Deny)).as_deref(), Some("o3"));
        // Only the always options: nothing is picked.
        let always = options(&[AllowAlways, RejectAlways]);
        assert_eq!(choose(&always, &ask, &Answer::Deny), RequestPermissionOutcome::Cancelled);
    }

    /// What real agents ask (tests/fixtures/permissions.json), read as this
    /// client reads it: the prompt says what would run, and an answer finds
    /// that agent's own option for this one call.
    #[test]
    fn real_agents_requests_become_prompts_and_answers() {
        let samples: Value = serde_json::from_str(include_str!("../tests/fixtures/permissions.json")).unwrap();
        let picks: Vec<(String, Option<String>, Option<String>)> = samples["asks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                let req: RequestPermissionRequest = serde_json::from_value(a["params"].clone()).unwrap();
                let prompt = Prompt::of(&req);
                assert_eq!(prompt.kind, PromptKind::Command, "{a}");
                assert!(prompt.title.read().contains("rm -rf ./probe-made-up"), "{a}");
                assert!(prompt.input.read()["command"].as_str().is_some_and(|c| c.starts_with("rm -rf ./probe-made-up")), "{a}");
                let of = |k| picked(&pick(&req.options, k));
                (a["agent"].as_str().unwrap().to_string(), of(PermissionOptionKind::AllowOnce), of(PermissionOptionKind::RejectOnce))
            })
            .collect();
        let picks: Vec<(&str, &str, &str)> = picks.iter().map(|(a, y, n)| (a.as_str(), y.as_deref().unwrap_or("none"), n.as_deref().unwrap_or("none"))).collect();
        assert_eq!(
            picks,
            [
                ("claude-agent-acp", "allow-once", "reject"),
                ("copilot --acp", "allow_once", "reject_once"),
                ("gemini --acp", "proceed_once", "cancel"),
                ("grok agent", "allow-once", "reject-once"),
                ("hermes acp", "allow_once", "deny"),
                ("opencode acp", "once", "reject")
            ]
        );
    }

    /// An edit with no raw input still says which file.
    #[test]
    fn a_request_without_its_input_says_what_it_can() {
        let of = |call: Value| {
            let req: RequestPermissionRequest = serde_json::from_value(json!({ "sessionId": "s1", "toolCall": call, "options": [] })).unwrap();
            Prompt::of(&req).input.read().clone()
        };
        let diff = json!({ "toolCallId": "t", "kind": "edit", "title": "Edit notes", "rawInput": null, "content": [{ "type": "diff", "path": "/w/notes.md", "oldText": "a", "newText": "b" }] });
        assert_eq!(of(diff)["path"], "/w/notes.md");
        let two = json!({ "toolCallId": "t", "kind": "edit", "title": "Edit notes", "content": [{ "type": "diff", "path": "/w/a", "newText": "b" }, { "type": "diff", "path": "/w/.env", "newText": "b" }] });
        assert_eq!(of(two)["path"], "/w/a, /w/.env", "both files, not the first alone");
        let beside = json!({ "toolCallId": "t", "kind": "edit", "title": "Edit notes", "content": [{ "type": "diff", "path": "/w/a", "newText": "b" }], "locations": [{ "path": "/w/a" }, { "path": "/w/b" }] });
        assert_eq!(of(beside)["path"], "/w/a, /w/b", "a file only its locations name");
        let read = json!({ "toolCallId": "t", "kind": "read", "title": "Read it", "locations": [{ "path": "/w/.env" }] });
        assert_eq!(of(read)["path"], "/w/.env");
        let other = json!({ "toolCallId": "t", "title": "Ask the server", "content": [{ "type": "content", "content": { "type": "text", "text": "delete the project" } }] });
        assert_eq!(of(other), json!({ "title": "Ask the server", "said": "delete the project" }));
    }

    #[test]
    fn kinds_sort_as_xenonet_sorts_prompts() {
        assert_eq!(prompt_kind(ToolKind::Search), PromptKind::Read);
        assert_eq!(prompt_kind(ToolKind::Move), PromptKind::Edit);
        assert_eq!(prompt_kind(ToolKind::Execute), PromptKind::Command);
        assert_eq!(prompt_kind(ToolKind::Fetch), PromptKind::Web);
        assert_eq!(prompt_kind(ToolKind::Think), PromptKind::Tool);
    }
}

//! getSessionMessages(id): a transcript's messages, as the Agent SDK finds
//! them. A transcript is a tree of entries, each naming the one before it;
//! the messages are the branch that ends at the newest reply or prompt,
//! with what ran beside it (a reply's other parts, its calls' results) and
//! the prompts typed while a turn ran.
//!
//! A row keeps only what finding them reads. A message's own text stays in
//! the file's bytes until it's taken.

use super::{find_file, is_uuid};
use serde_json::{json, Map, Value};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use xenonet_text::text::truthy;

// ---------- a transcript's rows ----------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    User,
    Assistant,
    Progress,
    System,
    Attachment,
}

// A uuid, by the order it's first met in.
type Id = usize;

#[derive(Default)]
struct Names {
    by: HashMap<String, Id>,
}

impl Names {
    fn id(&mut self, name: &str) -> Id {
        if let Some(&id) = self.by.get(name) {
            return id;
        }
        let id = self.by.len();
        self.by.insert(name.to_string(), id);
        id
    }

    // A field that names an entry.
    fn of(&mut self, v: Option<&Value>) -> Option<Id> {
        v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(|s| self.id(s))
    }
}

// What a compaction kept, to chain back on to what it follows.
enum Kept {
    // After `anchor`, these entries in this order; none when it's
    // malformed.
    Messages { anchor: Option<Id>, ids: Option<Vec<Id>> },
    // After `anchor`, the entries from `head` to `tail`.
    Segment { head: Option<Id>, anchor: Option<Id>, tail: Option<Id> },
}

// What a local command left in the transcript, by how its text starts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Caveat,
    Record,
    Output,
}

struct Row {
    kind: Kind,
    uuid: Id,
    parent: Option<Id>,
    /// When it was written; empty when it doesn't say.
    ts: String,
    /// A subagent's, or a teammate's, and whose.
    sidechain: bool,
    team: bool,
    agent: Option<String>,
    meta: bool,
    compact_summary: bool,
    /// The reply it's part of, and the calls it made.
    reply: Option<String>,
    calls: Vec<String>,
    /// Whether the model wrote the reply, and not Claude Code.
    by_model: bool,
    /// Whether it holds a tool's result (one that follows nothing isn't
    /// taken for one), the calls it answers, and the entry that made them
    /// where it says.
    is_result: bool,
    answers: Vec<String>,
    caller: Option<Id>,
    /// Claude Code's own bookkeeping, which can follow a branch already
    /// left.
    bookkeeping: bool,
    fork_briefing: bool,
    wakes: bool,
    /// A compaction that kept nothing of what came before.
    clears: bool,
    kept: Option<Kept>,
    command: Option<Command>,
    interrupted: bool,
    /// An empty reply that only ends a turn.
    quiet: bool,
    /// Whether its origin shows it though it's meta.
    from_elsewhere: bool,
    /// A prompt typed while a turn ran, as it was queued.
    queued: Option<Value>,
    timestamp: Option<Value>,
    line: Range<usize>,
    /// Its message, when that isn't the line's own.
    made: Option<Value>,
}

// What Claude Code writes as a tool's result, or for you, when a turn or a
// call was cut short.
const CUT_SHORT: [&str; 12] = [
    "[Request interrupted by user]",
    "[Request interrupted: the session ended before this agent finished. Nobody asked it to stop.]",
    "[This turn ended before it finished.]",
    "[Agent call interrupted: the process running this conversation stopped before this agent finished, so it returned no result. Nobody asked it to stop.]",
    "[Request interrupted by user for tool use]",
    "[Tool call did not complete: the turn was ended to deliver the message that follows. Nothing refused it; re-run it if still needed.]",
    "[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]",
    "[Tool call result not in this copy: this session was copied from another session before that session recorded this call's result. The call may have finished there, may still be running there, or may never have run. Check whether it took effect before relying on it or running it again.]",
    "The user doesn't want to take this action right now. STOP what you are doing and wait for the user to tell you how to proceed.",
    "Permission for this action was not settled: auto mode flagged it, and a new message ended the turn. The action did not run, and the user did not decline it. In auto mode, a re-run is judged again.",
    "[Tool call skipped: the turn was stopped before this call ran, by the check whose denial is on another call in this batch. Nothing refused this call and it had no effects; re-run it if still needed.]",
    "[Tool call skipped: the turn ended to deliver the message that follows before this call ran. Nothing refused it; re-run it if still needed.]",
];

// Where a message came from, when that's shown though the message is meta.
fn from_elsewhere(origin: Option<&Value>) -> bool {
    origin.and_then(|o| o.get("kind")).and_then(Value::as_str).is_some_and(|k| matches!(k, "channel" | "observer" | "observer-activity" | "slack-ping" | "voice-call" | "peer"))
}

fn block_kind(b: &Value) -> Option<&str> {
    b.get("type").and_then(Value::as_str)
}

fn named(blocks: &[Value], kind: &str, key: &str) -> Vec<String> {
    blocks.iter().filter(|b| block_kind(b) == Some(kind)).filter_map(|b| b.get(key).and_then(Value::as_str).map(str::to_string)).collect()
}

// Something said in a voice call is a system line: the message it stands
// for, or the queued prompt when it was said during a turn.
fn heard(e: Value) -> Value {
    let said = e.get("type").and_then(Value::as_str) == Some("system")
        && e.get("subtype").and_then(Value::as_str) == Some("voice_call_talk")
        && e.get("content").is_some_and(Value::is_string)
        && e.get("origin").and_then(|o| o.get("kind")).and_then(Value::as_str) == Some("voice-call");
    let queued = match e.get("fold") {
        None => None,
        Some(f) => match f.get("command") {
            Some(Value::Object(c)) => Some(c.clone()),
            _ => return e,
        },
    };
    let Value::Object(mut m) = e else { return e };
    if !said {
        return Value::Object(m);
    }
    let content = m.shift_remove("content").unwrap_or_default();
    let content = m.shift_remove("blocks").filter(Value::is_array).unwrap_or(content);
    m.shift_remove("subtype");
    if let Some(mut command) = queued {
        m.shift_remove("isMeta");
        command.insert("type".into(), json!("queued_command"));
        command.insert("prompt".into(), content);
        command.insert("origin".into(), m.shift_remove("origin").unwrap_or_default());
        m.insert("type".into(), json!("attachment"));
        m.insert("attachment".into(), Value::Object(command));
    } else {
        m.insert("type".into(), json!("user"));
        m.insert("message".into(), json!({ "role": "user", "content": content }));
    }
    Value::Object(m)
}

impl Row {
    fn of(names: &mut Names, mut e: Value, line: Range<usize>) -> Option<Row> {
        let kind = match e.get("type").and_then(Value::as_str)? {
            "user" => Kind::User,
            "assistant" => Kind::Assistant,
            "progress" => Kind::Progress,
            "system" => Kind::System,
            "attachment" => Kind::Attachment,
            _ => return None,
        };
        let uuid = names.id(e.get("uuid")?.as_str()?);
        let text = |k: &str| e.get(k).and_then(Value::as_str);
        let on = |k: &str| truthy(e.get(k));
        let parent = names.of(e.get("parentUuid"));
        let content = e.get("message").and_then(|m| m.get("content"));
        let blocks: &[Value] = content.and_then(Value::as_array).map_or(&[], Vec::as_slice);
        let compaction = kind == Kind::System && text("subtype") == Some("compact_boundary");
        let (mut clears, mut kept) = (compaction, None);
        if compaction {
            let of = |k: &str| e.get("compactMetadata").and_then(|m| m.get(k)).filter(|v| v.is_object());
            if let Some(p) = of("preservedMessages") {
                let ids = p.get("uuids").and_then(Value::as_array);
                clears = ids.is_none_or(Vec::is_empty) && of("preservedSegment").is_none();
                let ids = ids.filter(|a| !a.is_empty()).and_then(|a| a.iter().map(|u| u.as_str().map(|u| names.id(u))).collect());
                kept = Some(Kept::Messages { anchor: names.of(p.get("anchorUuid")), ids });
            } else if let Some(s) = of("preservedSegment") {
                clears = false;
                kept = Some(Kept::Segment { head: names.of(s.get("headUuid")), anchor: names.of(s.get("anchorUuid")), tail: names.of(s.get("tailUuid")) });
            }
        }
        // The text a local command's record starts with.
        let last_text = match content {
            Some(Value::String(s)) => Some(s.as_str()),
            _ => blocks.iter().rfind(|b| block_kind(b) == Some("text")).and_then(|b| b.get("text")).and_then(Value::as_str),
        };
        let command = last_text.filter(|_| kind == Kind::User && e.get("promptSource").is_none()).and_then(|t| {
            [
                ("<command-name>", Command::Record),
                ("<local-command-stdout>", Command::Output),
                ("<local-command-stderr>", Command::Output),
                ("<local-command-caveat>", Command::Caveat),
            ]
            .into_iter()
            .find(|(tag, _)| t.starts_with(tag))
            .map(|(_, c)| c)
        });
        let cut_short = |t: Option<&Value>| t.and_then(Value::as_str).is_some_and(|t| CUT_SHORT.iter().any(|c| t.starts_with(c)));
        let interrupted = kind == Kind::User
            && match content {
                s @ Some(Value::String(_)) => cut_short(s),
                Some(Value::Array(b)) => {
                    !b.is_empty()
                        && b.iter().all(|b| match block_kind(b) {
                            Some("text") => cut_short(b.get("text")),
                            Some("tool_result") => b.get("is_error") == Some(&Value::Bool(true)) && cut_short(b.get("content")),
                            _ => false,
                        })
                }
                _ => false,
            };
        let quiet = kind == Kind::Assistant && e.get("closesQuietTurn") == Some(&Value::Bool(true)) && {
            matches!(blocks, [b] if block_kind(b) == Some("text") && matches!(b.get("text").and_then(Value::as_str), Some("" | "No response requested.")))
        };
        let attachment = if kind == Kind::Attachment { e.get("attachment").and_then(block_kind) } else { None };
        let (fork_briefing, is_queued) = (attachment == Some("fork_briefing"), attachment == Some("queued_command"));
        let mut row = Row {
            kind,
            uuid,
            parent,
            ts: text("timestamp").unwrap_or("").to_string(),
            sidechain: on("isSidechain"),
            team: on("teamName"),
            agent: text("agentId").map(str::to_string),
            meta: on("isMeta"),
            compact_summary: on("isCompactSummary"),
            reply: if kind == Kind::Assistant { e.get("message").and_then(|m| m.get("id")).and_then(Value::as_str).map(str::to_string) } else { None },
            calls: if kind == Kind::Assistant { named(blocks, "tool_use", "id") } else { Vec::new() },
            by_model: text("madeBy") == Some("model"),
            is_result: kind == Kind::User && blocks.iter().any(|b| block_kind(b) == Some("tool_result")),
            answers: named(blocks, "tool_result", "tool_use_id"),
            caller: names.of(e.get("sourceToolAssistantUUID")),
            bookkeeping: kind == Kind::Attachment
                || matches!(text("subtype"), Some("turn_duration" | "subagent_file_changes"))
                || (text("rowSource") == Some("harness") && e.get("promptSource").is_none()),
            fork_briefing,
            wakes: e.get("wakeupText").is_some(),
            clears,
            kept,
            command,
            interrupted,
            quiet,
            from_elsewhere: from_elsewhere(e.get("origin")),
            queued: None,
            timestamp: e.get("timestamp").cloned(),
            line,
            made: None,
        };
        if is_queued {
            row.queued = e.get_mut("attachment").map(Value::take);
        }
        Some(row)
    }

    fn is_message(&self) -> bool {
        matches!(self.kind, Kind::User | Kind::Assistant)
    }

    // The conversation's own, not a subagent's or a teammate's.
    fn on_main(&self) -> bool {
        !self.sidechain && !self.team && self.kind != Kind::Progress && !self.fork_briefing
    }
}

// ---------- the branch ----------

/// The rows by their uuids, the last of each, in the order each was first
/// met, with what each now follows: a compaction moves some.
struct Tree<'a> {
    rows: &'a [Row],
    /// Each place's row.
    at: Vec<usize>,
    /// The place of each id; none for one no row has.
    place: Vec<Option<usize>>,
    parent: Vec<Option<Id>>,
    moved: Vec<bool>,
}

impl<'a> Tree<'a> {
    fn new(rows: &'a [Row], ids: usize) -> Tree<'a> {
        let mut at = Vec::new();
        let mut place = vec![None; ids];
        for (i, r) in rows.iter().enumerate() {
            match place[r.uuid] {
                Some(p) => at[p] = i,
                None => {
                    place[r.uuid] = Some(at.len());
                    at.push(i);
                }
            }
        }
        let parent = at.iter().map(|&i| rows[i].parent).collect();
        let moved = vec![false; at.len()];
        let mut t = Tree { rows, at, place, parent, moved };
        t.mend();
        t.relink();
        t
    }

    fn len(&self) -> usize {
        self.at.len()
    }

    fn row(&self, place: usize) -> &'a Row {
        &self.rows[self.at[place]]
    }

    fn up(&self, place: usize) -> Option<usize> {
        self.parent[place].and_then(|p| self.place[p])
    }

    fn follow(&mut self, place: usize, parent: Option<Id>) {
        self.parent[place] = parent;
        self.moved[place] = true;
    }

    // A result written after a compaction, of a call from before it,
    // follows the row above it instead.
    fn mend(&mut self) {
        let mut cleared = "";
        let mut above = None;
        for p in 0..self.len() {
            let r = self.row(p);
            if r.clears {
                cleared = &r.ts;
            } else if above.is_some() && self.parent[p].is_some() && r.caller == self.parent[p] && !r.ts.is_empty() && r.ts.as_str() <= cleared {
                self.follow(p, above);
            }
            above = Some(r.uuid);
        }
    }

    // What compactions kept, chained back on to what it follows.
    fn relink(&mut self) {
        let mut after: HashMap<Id, Vec<usize>> = HashMap::new();
        for p in 0..self.len() {
            if let Some(Kept::Messages { anchor: Some(a), .. } | Kept::Segment { anchor: Some(a), .. }) = self.row(p).kept {
                after.insert(a, Vec::new());
            }
        }
        if after.is_empty() {
            return;
        }
        for (p, parent) in self.parent.iter().enumerate() {
            if let Some(list) = parent.and_then(|a| after.get_mut(&a)) {
                list.push(p);
            }
        }
        let go = |t: &mut Tree<'a>, after: &mut HashMap<Id, Vec<usize>>, p: usize, to: Option<Id>| {
            if let Some(list) = t.parent[p].and_then(|a| after.get_mut(&a)) {
                list.retain(|x| *x != p);
            }
            if let Some(list) = to.and_then(|a| after.get_mut(&a)) {
                list.push(p);
            }
            t.follow(p, to);
        };
        for p in 0..self.len() {
            let (anchor, first, last) = match &self.row(p).kept {
                None => continue,
                Some(Kept::Messages { anchor, ids }) => {
                    let Some(ids) = ids.as_ref().filter(|ids| ids.iter().all(|u| self.place[*u].is_some())) else { continue };
                    let mut to = *anchor;
                    for &u in ids {
                        if let Some(p) = self.place[u] {
                            go(self, &mut after, p, to);
                        }
                        to = Some(u);
                    }
                    (*anchor, ids.first().copied(), to)
                }
                Some(Kept::Segment { head, anchor, tail }) => {
                    if let Some(p) = head.and_then(|h| self.place[h]) {
                        go(self, &mut after, p, *anchor);
                    }
                    (*anchor, *head, *tail)
                }
            };
            for p in anchor.and_then(|a| after.get(&a)).cloned().unwrap_or_default() {
                if Some(self.row(p).uuid) != first {
                    go(self, &mut after, p, last);
                }
            }
        }
    }

    // How late each id's row counts as, for finding the newest branch: its
    // line, or, for a tool's result or a note written after its branch was
    // left, what it follows's.
    fn lateness(&self) -> Vec<i64> {
        let mut late = vec![-1i64; self.place.len()];
        let mut aside = vec![false; self.place.len()];
        let (mut newest, mut reply) = ("", None);
        for (i, r) in self.rows.iter().enumerate() {
            let before = r.parent.and_then(|p| self.place[p]).map_or("", |p| self.row(p).ts.as_str());
            let own = self.place[r.uuid].is_some_and(|p| self.at[p] == i && !self.moved[p]);
            let answers = r.is_result && r.parent.is_some();
            let old = answers && before < newest && own;
            if old || (r.bookkeeping && r.parent.is_some_and(|p| aside[p])) {
                aside[r.uuid] = true;
                late[r.uuid] = r.parent.map_or(-1, |p| late[p]);
                continue;
            }
            late[r.uuid] = i64::try_from(i).unwrap_or(i64::MAX);
            let speaks = match r.kind {
                Kind::Assistant => r.by_model && r.reply != reply,
                Kind::User => !(answers || r.bookkeeping) && (!r.meta || r.wakes),
                _ => false,
            };
            if speaks && !r.sidechain && !r.team && !r.ts.is_empty() && r.ts.as_str() > newest {
                newest = &r.ts;
                reply.clone_from(&r.reply);
            }
        }
        late
    }

    // The nearest message at or above a place; None once it meets one in
    // `seen`, which it adds what it passes to.
    fn message_above(&self, from: usize, seen: &mut HashSet<usize>) -> Option<usize> {
        let mut cur = Some(from);
        while let Some(p) = cur {
            if !seen.insert(p) {
                return None;
            }
            if self.row(p).is_message() {
                return Some(p);
            }
            cur = self.up(p);
        }
        None
    }

    // The message the conversation ends at.
    fn leaf(&self) -> Option<usize> {
        let late = self.lateness();
        let late = |p: usize| late[self.row(p).uuid];
        let ends = |counts: &dyn Fn(&Row) -> bool| {
            let mut followed = vec![false; self.place.len()];
            for p in (0..self.len()).filter(|&p| counts(self.row(p))) {
                if let Some(a) = self.parent[p] {
                    followed[a] = true;
                }
            }
            (0..self.len()).filter(|&p| counts(self.row(p)) && !followed[self.row(p).uuid]).collect::<Vec<_>>()
        };
        let mut leaves = ends(&Row::on_main);
        leaves.sort_by_key(|&p| Reverse(late(p)));
        let mut seen = HashSet::new();
        if let Some(p) = leaves.into_iter().find_map(|p| self.message_above(p, &mut seen)) {
            return Some(p);
        }
        // A transcript with only a subagent's lines, or a teammate's.
        let mut best: Option<((bool, i64), usize)> = None;
        for p in ends(&|_| true).into_iter().filter_map(|p| self.message_above(p, &mut HashSet::new())) {
            let r = self.row(p);
            let rank = (!r.sidechain && !r.team && !r.meta, late(p));
            if best.is_none_or(|(b, _)| rank > b) {
                best = Some((rank, p));
            }
        }
        best.map(|(_, p)| p)
    }

    // The branch, first message first, with what ran beside it.
    fn branch(&self, leaf: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut on = vec![false; self.len()];
        let mut cur = Some(leaf);
        while let Some(p) = cur.filter(|&p| !on[p]) {
            on[p] = true;
            out.push(p);
            cur = self.up(p);
        }
        out.reverse();
        self.beside(out, on)
    }

    // What ran beside the branch: a reply's other parts, and the results of
    // its calls, after the last of its parts there. A reply's id can come
    // again after a compaction, so it's told apart by how many came before.
    // Each is found once, by index, so a long transcript costs no more per
    // line than a short one.
    fn beside(&self, out: Vec<usize>, mut on: Vec<bool>) -> Vec<usize> {
        let mut clears = 0u32;
        let mut since: Vec<u32> = Vec::with_capacity(self.len());
        for p in 0..self.len() {
            clears += u32::from(self.row(p).clears);
            since.push(clears);
        }
        let reply = |p: usize| self.row(p).reply.as_deref().map(|m| (since[p], m));
        // Each reply's parts, who made each call (none when two replies say
        // they did), and the results.
        let mut parts: HashMap<(u32, &str), Vec<usize>> = HashMap::new();
        let mut made: HashMap<(u32, &str), Option<usize>> = HashMap::new();
        let mut results = Vec::new();
        for (p, &after) in since.iter().enumerate() {
            if let Some(m) = reply(p) {
                parts.entry(m).or_default().push(p);
                for call in &self.row(p).calls {
                    let by = made.entry((after, call)).or_insert(Some(p));
                    *by = by.filter(|b| reply(*b) == Some(m)).map(|_| p);
                }
            } else if self.row(p).is_result && self.parent[p].is_some() {
                results.push(p);
            }
        }
        let made_by = |p: usize, call: &str| made.get(&(since[p], call)).copied().flatten();
        let alike = |a: usize, b: usize| {
            let (a, b) = (self.row(a), self.row(b));
            a.sidechain == b.sidechain && a.agent == b.agent
        };
        // The results that go with each row: those that follow it, or
        // answer its calls.
        let mut with: HashMap<Id, Vec<usize>> = HashMap::new();
        for &p in &results {
            let r = self.row(p);
            let mut to: Vec<Id> = self.parent[p].into_iter().collect();
            let caller = r.caller.filter(|c| Some(*c) != self.parent[p]).and_then(|c| self.place[c]);
            for by in caller.into_iter().chain(r.answers.iter().filter_map(|c| made_by(p, c))) {
                let id = self.row(by).uuid;
                if alike(p, by) && !to.contains(&id) {
                    to.push(id);
                }
            }
            for id in to {
                with.entry(id).or_default().push(p);
            }
        }
        let answered: HashSet<&str> = out.iter().flat_map(|&p| self.row(p).answers.iter().map(String::as_str)).collect();
        // The replies on the branch, and where each last is on it.
        let mut replies = Vec::new();
        let mut last_at = HashMap::new();
        for (i, &p) in out.iter().enumerate() {
            if let Some(m) = reply(p) {
                if last_at.insert(m, i).is_none() {
                    replies.push(m);
                }
            }
        }
        let mut after: HashMap<usize, Vec<usize>> = HashMap::new();
        for m in replies {
            let whole = parts.get(&m).map_or(&[][..], Vec::as_slice);
            let ids: HashSet<Id> = whole.iter().map(|&p| self.row(p).uuid).collect();
            let mut missing: Vec<usize> = whole.iter().copied().filter(|&p| !on[p]).collect();
            let (mut direct, mut others, mut met) = (Vec::new(), Vec::new(), HashSet::new());
            for &p in whole.iter().filter_map(|&p| with.get(&self.row(p).uuid)).flatten() {
                if !on[p] && met.insert(p) {
                    if self.parent[p].is_some_and(|a| ids.contains(&a)) {
                        direct.push(p);
                    } else {
                        others.push(p);
                    }
                }
            }
            // A result kept elsewhere is taken only when it answers a call
            // of this reply that nothing here does.
            if !others.is_empty() {
                let mut here: HashSet<&str> = direct.iter().flat_map(|&p| self.row(p).answers.iter().map(String::as_str)).collect();
                others.sort_unstable();
                for p in others {
                    let answers = &self.row(p).answers;
                    let open = |c: &str| !answered.contains(c) && !here.contains(c);
                    if answers.iter().any(|c| open(c) && made_by(p, c).is_some_and(|by| ids.contains(&self.row(by).uuid))) {
                        here.extend(answers.iter().map(String::as_str));
                        direct.push(p);
                    }
                }
            }
            missing.sort_by_key(|&p| self.row(p).ts.as_str());
            direct.sort_by_key(|&p| self.row(p).ts.as_str());
            missing.append(&mut direct);
            for &p in &missing {
                on[p] = true;
            }
            if let (Some(&at), false) = (last_at.get(&m), missing.is_empty()) {
                after.insert(at, missing);
            }
        }
        if after.is_empty() {
            return out;
        }
        let mut full = Vec::with_capacity(self.len());
        for (i, p) in out.into_iter().enumerate() {
            full.push(p);
            full.append(&mut after.remove(&i).unwrap_or_default());
        }
        full
    }

    // The queued prompts that follow the last message, by row: no message
    // names them, so they aren't on the branch.
    fn trailing(&self, leaf: usize, branch: &[usize]) -> Vec<usize> {
        if !self.rows.iter().any(|r| r.queued.is_some()) {
            return Vec::new();
        }
        let mut under: HashMap<Id, Vec<usize>> = HashMap::new();
        for (i, r) in self.rows.iter().enumerate().filter(|(_, r)| !r.is_message()) {
            let now = self.place[r.uuid].and_then(|p| self.parent[p]);
            for p in r.parent.into_iter().chain(now.filter(|n| Some(*n) != r.parent)) {
                under.entry(p).or_default().push(i);
            }
        }
        let mut met = vec![false; self.place.len()];
        for &p in branch {
            met[self.row(p).uuid] = true;
        }
        // What a message left off the branch follows was taken up there.
        let mut taken = vec![false; self.place.len()];
        for r in self.rows.iter().filter(|r| r.is_message() && !r.sidechain && !r.team && !met[r.uuid]) {
            let mut cur = r.parent;
            while let Some(p) = cur.filter(|&p| !met[p] && !taken[p]).and_then(|p| self.place[p]) {
                let r = self.row(p);
                taken[r.uuid] = true;
                cur = r.parent;
            }
        }
        let mut out = Vec::new();
        let first = self.at[leaf];
        let mut next = vec![first];
        while let Some(i) = next.pop() {
            let r = &self.rows[i];
            if i != first {
                if met[r.uuid] {
                    continue;
                }
                met[r.uuid] = true;
                if r.queued.is_some() && !taken[r.uuid] {
                    out.push(i);
                }
            }
            let mut below: Vec<usize> = under.get(&r.uuid).into_iter().flatten().copied().filter(|&i| !met[self.rows[i].uuid]).collect();
            below.sort_by_key(|&i| self.rows[i].ts.as_str());
            next.extend(below.into_iter().rev());
        }
        out
    }
}

// ---------- prompts typed while a turn ran ----------

// How a queued prompt is told apart in the records of its delivery.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Sent {
    Delivery(String),
    Command(String),
}

/// What the transcript says of prompts taken up mid-turn: how many copies
/// of each were delivered, and which entries, for those that say.
#[derive(Default)]
struct Delivered {
    counts: HashMap<Sent, usize>,
    copies: HashMap<String, Value>,
    /// Prompts whose copies differ, which a count can't tell apart.
    mixed: HashSet<String>,
    /// Each delivery's entries, an entry under the first delivery it names.
    deliveries: HashMap<String, Vec<Id>>,
    sent: HashSet<Id>,
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

impl Delivered {
    // A line of the queue's own: a prompt left it for the turn.
    fn note(&mut self, e: &Value) {
        let is = |k: &str, v: &str| e.get(k).and_then(Value::as_str) == Some(v);
        if is("type", "queue-operation") && is("operation", "remove") && is("reason", "absorbed_mid_turn") {
            let sent = field(e, "deliveryId").map(|d| Sent::Delivery(d.into())).or_else(|| e.get("commandUuid").and_then(Value::as_str).map(|c| Sent::Command(c.into())));
            if let Some(sent) = sent {
                *self.counts.entry(sent).or_default() += 1;
            }
        }
    }

    fn copy(&mut self, r: &Row) {
        let Some(q) = &r.queued else { return };
        if let Some(d) = field(q, "delivery_id") {
            if self.sent.insert(r.uuid) {
                self.deliveries.entry(d.into()).or_default().push(r.uuid);
            }
        } else if let Some(c) = field(q, "source_uuid") {
            if self.copies.entry(c.into()).or_insert_with(|| q.clone()) != q {
                self.mixed.insert(c.into());
            }
        }
    }

    /// Which of the rows shown were delivered, where that's known.
    fn of(&self, rows: &[&Row]) -> HashMap<usize, bool> {
        let mut out = HashMap::new();
        if self.counts.is_empty() {
            return out;
        }
        // The last entries of each delivery, as many as were taken up.
        let mut taken: HashSet<Id> = HashSet::new();
        for (d, ids) in &self.deliveries {
            let n = self.counts.get(&Sent::Delivery(d.clone())).copied().unwrap_or(0);
            taken.extend(&ids[ids.len().saturating_sub(n)..]);
        }
        let mut each: HashMap<Sent, Vec<usize>> = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            let Some(q) = &r.queued else { continue };
            let sent = field(q, "delivery_id").map(|d| Sent::Delivery(d.into())).or_else(|| field(q, "source_uuid").map(|c| Sent::Command(c.into())));
            if let Some(sent) = sent {
                each.entry(sent).or_default().push(i);
            }
        }
        for (sent, at) in each {
            let Some(&n) = self.counts.get(&sent) else { continue };
            match &sent {
                Sent::Delivery(_) => out.extend(at.into_iter().map(|i| (i, taken.contains(&rows[i].uuid)))),
                Sent::Command(c) if self.mixed.contains(c) => {}
                Sent::Command(_) => {
                    let from = at.len().saturating_sub(n);
                    out.extend(at.into_iter().enumerate().map(|(k, i)| (i, k >= from)));
                }
            }
        }
        out
    }
}

// Which of the rows a turn took up as it ran: the next thing after them is
// a reply, a tool's result or an interruption, not another prompt.
// `follows` says which have something before them.
fn before_a_reply(rows: &[&Row], follows: &[bool]) -> Vec<bool> {
    let ran = local_commands(rows);
    let mut out = vec![false; rows.len()];
    let mut reply = false;
    for (i, r) in rows.iter().enumerate().rev() {
        out[i] = reply;
        if r.kind == Kind::Assistant || (r.is_result && follows[i]) || r.interrupted {
            reply = true;
        } else if r.kind == Kind::User && !r.meta && !r.compact_summary && !ran.contains(&i) {
            reply = false;
        }
    }
    out
}

// The rows a local command left, after its caveat: what was run, then what
// it printed.
fn local_commands(rows: &[&Row]) -> HashSet<usize> {
    let mut out = HashSet::new();
    for (at, _) in rows.iter().enumerate().filter(|(_, r)| r.meta && r.command == Some(Command::Caveat)) {
        let mut ran = false;
        for (i, r) in rows.iter().enumerate().skip(at + 1) {
            if r.kind == Kind::Assistant {
                break;
            }
            if r.kind != Kind::User || r.meta {
                continue;
            }
            match r.command {
                Some(Command::Record) if !ran => ran = true,
                Some(Command::Output) if ran => {}
                _ => break,
            }
            out.insert(i);
        }
    }
    out
}

// A queued prompt as the message it became: its uuid (none for its row's
// own) and what it said. None when it isn't shown.
fn queued_message(q: &Value) -> Option<(Option<String>, Value)> {
    let prompt = q.get("prompt").filter(|p| p.is_string() || p.is_array())?;
    let origin = q.get("origin").filter(|o| o.get("kind").is_some_and(Value::is_string));
    if truthy(q.get("isMeta")) && !from_elsewhere(origin) {
        return None;
    }
    // One passed on to another session is that one's.
    if q.get("forwardedIntent").and_then(|f| field(f, "lineage")).is_some() {
        return None;
    }
    let plugin = origin.filter(|o| field(o, "kind") == Some("plugin") && o.get("asUser") != Some(&Value::Bool(true)));
    let content = match (prompt, plugin) {
        (Value::String(text), Some(o)) => {
            let plain = |n: &&str| n.len() <= 40 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.@:-".contains(&b));
            let name = field(o, "name").filter(plain).unwrap_or("unnamed");
            json!(format!(
                "The {name} plugin sent a message while you were working:\n{text}\n\nThis is how Claude Code surfaces prompts a plugin submits mid-turn — within the running turn, often alongside the next tool result. Address the message above as you continue this turn."
            ))
        }
        _ => prompt.clone(),
    };
    Some((field(q, "source_uuid").map(str::to_string), json!({ "role": "user", "content": content })))
}

// ---------- getSessionMessages ----------

/// A session's messages, first one first, each one's message left in its
/// line in the transcript until it's taken: a long session's messages, all
/// held at once, would take several times their size in the file.
pub struct Messages {
    data: Vec<u8>,
    list: Vec<Message>,
}

struct Message {
    kind: Kind,
    uuid: String,
    timestamp: Option<Value>,
    body: Body,
}

enum Body {
    Line(Range<usize>),
    /// Made here, from a queued prompt or a voice call.
    Whole(Value),
}

impl Messages {
    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The messages from `start` to `end`, whole, as `slice` takes them: a
    /// range past the end is cut to it.
    pub fn page(&self, start: usize, end: usize) -> Vec<Value> {
        let end = end.min(self.list.len());
        self.list[start.min(end)..end]
            .iter()
            .map(|m| {
                let mut out = Map::new();
                out.insert("type".into(), json!(if m.kind == Kind::Assistant { "assistant" } else { "user" }));
                out.insert("uuid".into(), json!(m.uuid));
                let message = match &m.body {
                    Body::Whole(v) => Some(v.clone()),
                    Body::Line(line) => parse_line(&self.data[line.clone()]).and_then(|mut e| e.get_mut("message").map(Value::take)),
                };
                if let Some(message) = message {
                    out.insert("message".into(), message);
                }
                if let Some(t) = &m.timestamp {
                    out.insert("timestamp".into(), t.clone());
                }
                Value::Object(out)
            })
            .collect()
    }

    pub fn all(&self) -> Vec<Value> {
        self.page(0, self.len())
    }
}

/// getSessionMessages(id): a session's messages, first one first, as the
/// SDK gives them, of each what XenoNet shows: its type, uuid, message and
/// time. None for an id that isn't one or a session not found.
pub fn session_messages(projects_dir: &str, id: &str) -> Vec<Value> {
    messages(projects_dir, id).all()
}

/// The same, each message read whole only when it's taken.
pub fn messages(projects_dir: &str, id: &str) -> Messages {
    let data = if is_uuid(id) { find_file(projects_dir, id).and_then(|f| std::fs::read(f).ok()) } else { None };
    let data = data.unwrap_or_default();
    let list = shown(&data);
    Messages { data, list }
}

// A line's entry, if it's JSON.
fn parse_line(l: &[u8]) -> Option<Value> {
    let start = l.iter().position(|b| *b > 0x20)?;
    xenonet_text::json::parse(&String::from_utf8_lossy(&l[start..])).ok()
}

fn shown(data: &[u8]) -> Vec<Message> {
    let mut names = Names::default();
    let mut rows: Vec<Row> = Vec::new();
    let mut delivered = Delivered::default();
    let mut at = 0;
    for l in data.split(|b| *b == b'\n') {
        let line = at..at + l.len();
        at = line.end + 1;
        let Some(e) = parse_line(l) else { continue };
        delivered.note(&e);
        let spoken = e.get("subtype").and_then(Value::as_str) == Some("voice_call_talk");
        let e = if spoken { heard(e) } else { e };
        let made = if spoken { e.get("message").cloned() } else { None };
        if let Some(mut row) = Row::of(&mut names, e, line) {
            row.made = made;
            delivered.copy(&row);
            rows.push(row);
        }
    }
    let tree = Tree::new(&rows, names.by.len());
    let Some(leaf) = tree.leaf() else { return Vec::new() };
    let branch = tree.branch(leaf);
    let trailing = tree.trailing(leaf, &branch);
    let list: Vec<&Row> = branch.iter().map(|&p| tree.row(p)).chain(trailing.iter().map(|&i| &rows[i])).collect();
    let follows: Vec<bool> = branch.iter().map(|&p| tree.parent[p].is_some()).chain(trailing.iter().map(|_| true)).collect();
    let mut uuids = vec![""; names.by.len()];
    for (name, &id) in &names.by {
        uuids[id] = name;
    }
    let mut used: HashSet<String> = list.iter().map(|r| uuids[r.uuid].to_string()).collect();
    let (known, reply) = (delivered.of(&list), before_a_reply(&list, &follows));
    let mut out = Vec::new();
    for (i, r) in list.iter().enumerate() {
        let ours = !r.sidechain && !r.team;
        let own = uuids[r.uuid];
        let message = |kind, uuid: String, body| Message { kind, uuid, timestamp: r.timestamp.clone(), body };
        if let Some(q) = &r.queued {
            // Shown once a turn took it up, and where it did.
            if !known.get(&i).copied().unwrap_or(reply[i] || i >= branch.len()) {
                continue;
            }
            let Some((uuid, body)) = queued_message(q) else { continue };
            let uuid = uuid.unwrap_or_else(|| own.to_string());
            // A prompt's copies share its uuid: the first has it, shown or not.
            if (uuid == own || used.insert(uuid.clone())) && ours {
                out.push(message(Kind::User, uuid, Body::Whole(body)));
            }
        } else if ours && r.is_message() && !r.quiet && (!r.meta || r.from_elsewhere) {
            out.push(message(r.kind, own.to_string(), r.made.clone().map_or_else(|| Body::Line(r.line.clone()), Body::Whole)));
        }
    }
    out
}

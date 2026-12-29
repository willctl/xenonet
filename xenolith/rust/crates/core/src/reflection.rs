//! A bounded view of existing activity. No transcript, second content store,
//! agent-authored prompts or extra model calls. Only an owner can select a rule.
use crate::{
    paths::AppPaths,
    reqlog,
    text::{now_ms, parse_ms},
    wiki,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Mutex,
};

const RULES: [(&str, &str, &str, &str); 3] = [
    (
        "repeat",
        "Repeated notes",
        "notes marked duplicate",
        "Before adding a fact, check the supplied pages for the same fact in different words. Keep only the new information. Preserve changes of mind and new evidence.",
    ),
    (
        "rework",
        "Reversed changes",
        "changes rejected, undone or reverted",
        "Make the smallest supported edit. Preserve unrelated details and cite the specific note behind each change. When the evidence conflicts, keep the disagreement explicit.",
    ),
    (
        "miss",
        "Unsuccessful searches",
        "searches with no matches",
        "When writing a supported fact, include the names and short forms the notes actually use in its title, summary or tags. Never invent aliases.",
    ),
];
fn file(paths: &AppPaths) -> std::path::PathBuf {
    paths.state_dir.join("curator-guidance.json")
}
fn selected(paths: &AppPaths) -> Value {
    fs::read(file(paths)).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))
}
pub fn choose(paths: &AppPaths, id: &str, enable: bool, readers: &[String]) -> std::io::Result<()> {
    static WRITE: Mutex<()> = Mutex::new(());
    if !RULES.iter().any(|r| r.0 == id) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let _guard = WRITE.lock().unwrap();
    let mut choices = selected(paths);
    if choices[id].is_i64() == enable {
        return Ok(());
    }
    choices[id] = if enable { json!(now_ms()) } else { Value::Null };
    wiki::write_private(&file(paths), &choices.to_string(), readers)
}
pub fn guidance(paths: &AppPaths) -> String {
    let choices = selected(paths);
    let mut text = String::new();
    for (id, _, _, rule) in RULES {
        if choices[id].is_i64() {
            text.push_str(rule);
            text.push('\n');
        }
    }
    text
}
#[derive(Default)]
struct Summary {
    sessions: Vec<Value>,
    active: HashMap<(String, String), usize>,
    worker_calls: usize,
    trees: HashMap<String, Value>,
    seen: std::collections::HashSet<String>,
    measures: BTreeMap<&'static str, Vec<(i64, u64, u64)>>,
}
fn field<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or_default()
}
impl Summary {
    fn add(&mut self, row: Value, since: i64) {
        let Some(t) = parse_ms(field(&row, "t")).filter(|t| *t >= since) else { return };
        match field(&row, "kind") {
            "curator" if row["event"] == "batch" && row["result"] == "ok" && row["duplicates"].is_u64() => {
                let total = row["notes"].as_array().map_or(0, Vec::len) as u64;
                self.measures.entry("repeat").or_default().push((t, row["duplicates"].as_u64().unwrap_or(0).min(total), total));
            }
            "review" => {
                let reversed = matches!(field(&row, "action"), "reject" | "undo" | "revert" | "refile");
                self.measures.entry("rework").or_default().push((t, u64::from(reversed), 1));
            }
            "tool" if row["result"] == "ok" && row["ask"].is_null() && row["app"] != "hook" => {
                let tree = field(&row, "tree");
                if !tree.is_empty() {
                    let entry = self.trees.entry(tree.into()).or_insert_with(|| json!({"client":row["client"],"workers":0,"parent":0,"setup":0,"ms":0,"chars":0,"repeats":0,"lookups":0}));
                    entry["last"] = row["t"].clone();
                    let lookup = field(&row, "lookup");
                    let repeated = !lookup.is_empty() && !self.seen.insert(lookup.to_owned());
                    for (key, value) in [
                        ("workers", u64::from(row["worker"] == true)),
                        ("parent", u64::from(row["worker"] != true)),
                        ("setup", row["setupMs"].as_u64().unwrap_or(0)),
                        ("ms", row["ms"].as_u64().unwrap_or(0)),
                        ("chars", row["chars"].as_u64().unwrap_or(0)),
                        ("repeats", u64::from(repeated)),
                        ("lookups", u64::from(!lookup.is_empty())),
                    ] {
                        entry[key] = json!(entry[key].as_u64().unwrap_or_default().saturating_add(value));
                    }
                }
                if row["worker"] == true {
                    self.worker_calls += 1;
                    return;
                }
                let tool = field(&row, "tool");
                if tool == "context_search" && row["hits"].is_number() {
                    self.measures.entry("miss").or_default().push((t, u64::from(row["hits"] == 0), 1));
                }
                let id = field(&row, "session");
                if id.is_empty() {
                    return;
                }
                let key = (id.to_owned(), field(&row, "space").to_owned());
                if tool == "context_start" || !self.active.contains_key(&key) {
                    self.active.insert(key.clone(), self.sessions.len());
                    let app = if field(&row, "app").is_empty() { field(&row, "client") } else { field(&row, "app") };
                    self.sessions
                        .push(json!({"app":reqlog::clip_str(app,48),"space":key.1,"start":row["t"],"topic":reqlog::clip_str(field(&row["args"],"topic"),130),"reads":0,"writes":0,"saved":[]}));
                }
                let session = &mut self.sessions[self.active[&key]];
                session["last"] = row["t"].clone();
                if matches!(tool, "context_read" | "context_search") {
                    session["reads"] = json!(session["reads"].as_u64().unwrap_or(0) + 1)
                }
                if matches!(tool, "context_log" | "context_upsert_page") && row["duplicate"] != true {
                    session["writes"] = json!(session["writes"].as_u64().unwrap_or(0) + 1);
                    let title = reqlog::clip_str(field(&row["args"], "title"), 120);
                    if let Some(titles) = session["saved"].as_array_mut()
                        && !title.is_empty()
                        && titles.len() < 8
                        && !titles.contains(&json!(title))
                    {
                        titles.push(json!(title))
                    }
                }
            }
            _ => {}
        }
    }
    fn report(mut self, choices: Value) -> Value {
        let mut rules = vec![];
        for (id, title, unit, text) in RULES {
            let since = choices[id].as_i64();
            let mut counts = [[0_u64; 2]; 2];
            for &(at, hits, total) in self.measures.get(id).into_iter().flatten() {
                let pair = &mut counts[usize::from(since.is_some_and(|start| at >= start))];
                pair[0] += hits;
                pair[1] += total;
            }
            rules.push(json!({"id":id,"title":title,"unit":unit,"text":text,"enabled":since.is_some(),"before":counts[0],"after":counts[1],"suggested":since.is_none() && counts[0][0]>=2}));
        }
        self.sessions.sort_by_key(|s| std::cmp::Reverse(parse_ms(field(s, "last"))));
        self.sessions.truncate(60);
        let mut trees = self.trees.into_values().collect::<Vec<_>>();
        trees.sort_by_key(|s| std::cmp::Reverse(parse_ms(field(s, "last"))));
        trees.truncate(60);
        json!({"trees":trees,"rules":rules,"sessions":self.sessions,"workerCalls":self.worker_calls})
    }
}
// Read the newest four MiB across rotated files, ignoring partial records.
pub fn report(paths: &AppPaths) -> Value {
    let mut summary = Summary::default();
    let mut files = fs::read_dir(&paths.log_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let key = reqlog::parse_name(e.file_name().to_str()?)?;
            e.file_type().ok()?.is_file().then(|| (key, e.path()))
        })
        .collect::<Vec<_>>();
    files.sort_unstable();
    let mut chunks = vec![];
    let mut budget = 4 * 1024 * 1024;
    for (_, path) in files.into_iter().rev().take(32) {
        if budget == 0 {
            break;
        }
        if let Some(bytes) = tail(&path, budget) {
            budget -= bytes.len() as u64;
            chunks.push(bytes);
        }
    }
    let since = now_ms() - 14 * 86400000;
    for bytes in chunks.iter().rev() {
        for line in bytes.split(|&b| b == b'\n') {
            if let Ok(row) = serde_json::from_slice(line) {
                summary.add(row, since)
            }
        }
    }
    summary.report(selected(paths))
}
fn tail(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut f = fs::File::open(path).ok()?;
    let offset = f.metadata().ok()?.len().saturating_sub(limit);
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![];
    f.take(limit).read_to_end(&mut buf).ok()?;
    if offset > 0 {
        let end = buf.iter().position(|&x| x == b'\n').unwrap_or(buf.len());
        buf[..end].fill(b' ');
    }
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_connections_and_keeps_bodies_out_of_review() {
        let mut report = Summary::default();
        let t = "2026-08-02T09:00:00Z";
        for (name, space) in [("context_start", "a"), ("context_search", "a"), ("context_log", "a"), ("context_read", "b"), ("context_start", "a")] {
            report.add(
                json!({"kind":"tool","result":"ok","session":"internal","app":"test","tool":name,"t":t,"space":space,"hits":0,"args":{"title":"Reading list","body":"PRIVATE","query":"PRIVATE"}}),
                0,
            )
        }
        let value = report.report(json!({}));
        assert_eq!(value["sessions"].as_array().unwrap().len(), 3);
        assert!(!value.to_string().contains("PRIVATE"));
        assert!(!value.to_string().contains("internal"));
        assert_eq!(value["sessions"][0]["saved"][0], "Reading list");
    }
    #[test]
    fn measurements_separate_the_period_after_a_change() {
        let mut report = Summary::default();
        for (day, n) in [("01", 2), ("03", 0)] {
            report.add(json!({"kind":"curator","event":"batch","result":"ok","t":format!("2026-08-{day}T09:00:00Z"),"duplicates":n,"notes":["a","b","c"]}), 0)
        }
        let v = report.report(json!({"repeat":parse_ms("2026-08-02T09:00:00Z")}));
        assert_eq!(v["rules"][0]["before"], json!([2, 3]));
        assert_eq!(v["rules"][0]["after"], json!([0, 3]));
    }
}

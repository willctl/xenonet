//! What a start says to the one that asked for it (the engine's starts,
//! and the made-up network a development XenoNet shows): the words of an
//! answer, and the Allow card's warning about the run's environment.

use serde_json::Value;

/// What the requester is told of an answer: started, refused or ended, on
/// `host` ("this machine" for this one). `a` is the receipt's body. An end
/// says what the session did (`outcome`: finished, reported, asked,
/// denied, failed or silent) and quotes its last words (`last`), never
/// only that a process exited.
pub fn answer_words(state: &str, host: &str, a: &Value) -> String {
    let session = a.get("session").and_then(Value::as_str);
    let reason = a.get("reason").and_then(Value::as_str).unwrap_or("");
    let on = if host == "this machine" { String::new() } else { format!(" on {host}") };
    match state {
        "started" => {
            let folder = a.get("folder").and_then(Value::as_str).map(|f| format!(", in {f}")).unwrap_or_default();
            // A sandboxed run says so, and what it may reach.
            let sandbox = a.get("sandbox").and_then(|s| s.get("words")).and_then(Value::as_str).map(|w| format!(" {w}")).unwrap_or_default();
            // A run in a cell is one turn: nothing is said to it afterwards.
            if a.get("cell").and_then(Value::as_bool) == Some(true) {
                return format!("[XenoNet] Started the cell run {}{on}{folder}.{sandbox} It takes no messages: ask again for another turn.", session.unwrap_or("of a session"));
            }
            match session {
                Some(s) => format!("[XenoNet] Started {s}{on}{folder}.{sandbox} Message it as you would any session."),
                None => format!("[XenoNet] Started a session{on}{folder}.{sandbox}"),
            }
        }
        "ended" => {
            let who = format!("{}{on}", session.unwrap_or("The session"));
            let minutes = a.get("minutes").and_then(Value::as_f64).unwrap_or(0.0);
            let after = format!(" after {minutes} min");
            let last = a.get("last").and_then(Value::as_str).unwrap_or("").trim();
            let quote = if last.is_empty() { String::new() } else { format!("\nIts last words: «{last}»") };
            let tools = a.get("denied").and_then(Value::as_array).map(|d| d.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")).unwrap_or_default();
            let because = if reason.is_empty() { String::new() } else { format!(": {reason}") };
            let exit = a.get("exit").and_then(Value::as_f64).map_or_else(|| "stopped".to_string(), |e| format!("exit {e}"));
            if a.get("cell").and_then(Value::as_bool) == Some(true) {
                return format!("[XenoNet] {}", cell_end(&who, &after, a, &quote, &tools, &because));
            }
            let head = match a.get("outcome").and_then(Value::as_str) {
                Some("asked") => format!("{who} stopped to ask something, and has done nothing more{after}. Answer it by messaging it: it takes up from there.{quote}"),
                Some("denied") => format!("{who} stopped{after} for want of permission to use {tools}, which it was denied.{quote}"),
                Some("failed") => format!("{who} failed{after} ({exit}){because}.{quote}"),
                Some("reported") => format!("{who} finished{after} and reported back itself.{quote}"),
                Some("finished") => format!("{who} finished{after}, but sent no report of its own.{quote}"),
                Some("silent") => format!("{who} ended{after} without a word: it sent no report and left no last message ({exit}){because}."),
                _ => format!("{who} ended{after} ({exit}){because}. That machine's XenoNet is older and can't say whether it finished or stopped to ask something, so don't take it for done: update XenoNet there (xenonet update tools, then xenonet update service)."),
            };
            format!("[XenoNet] {head}")
        }
        _ => format!("[XenoNet] No session was started{on}: {reason}."),
    }
}

/// The end of a run in a cell: what it did, and the files it added,
/// changed and removed, which are kept for the person to look at and not
/// applied.
fn cell_end(who: &str, after: &str, a: &Value, quote: &str, tools: &str, because: &str) -> String {
    let files = |k: &str| -> Vec<String> {
        a.get("changes")
            .and_then(|c| c.get(k))
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(Value::as_str).map(|f| f.chars().filter(|c| !c.is_control()).take(120).collect()).collect())
            .unwrap_or_default()
    };
    let (added, changed, removed) = (files("added"), files("changed"), files("removed"));
    let list = |label: &str, v: &[String]| if v.is_empty() { String::new() } else { format!(" {label} {}.", v.iter().take(12).cloned().collect::<Vec<_>>().join(", ")) };
    let found = format!("{}{}{}", list("Added", &added), list("Changed", &changed), list("Removed", &removed));
    let kept = if added.is_empty() && changed.is_empty() && removed.is_empty() {
        " It changed no file.".to_string()
    } else {
        format!("{found} Nothing is applied: the result is kept for you to look at.")
    };
    match a.get("outcome").and_then(Value::as_str) {
        Some("asked") => format!("{who} stopped to ask something{after}, and a cell run takes no answer: ask again with it.{kept}{quote}"),
        Some("denied") => format!("{who} stopped{after} for want of permission to use {tools}, which it was denied.{kept}{quote}"),
        Some("failed") => format!("{who} failed{after}{because}.{kept}{quote}"),
        Some("silent") => format!("{who} ended{after} without a word{because}.{kept}{quote}"),
        _ => format!("{who} finished{after} in its cell.{kept}{quote}"),
    }
}

/// What the Allow card says of a call that may read the run's environment:
/// Claude Code passes its own environment to its tools, so a token given
/// to XenoNet's runs (`xenonet runs sign-in`) is readable there.
pub const ENV_WARNING: &str =
    "This may read the run's environment, which holds the Claude Code sign-in token you gave XenoNet's runs, if you gave one. Deny it unless the session may see that token.";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_cell_run_says_it_takes_no_message_and_lists_what_it_changed_without_applying_it() {
        let started = answer_words("started", "this machine", &json!({ "session": "cell_a1", "folder": "~/atlas", "cell": true, "sandbox": { "words": "It runs in a cell." } }));
        assert!(started.contains("cell run cell_a1") && started.contains("takes no messages") && !started.contains("Message it as you would"), "{started}");
        let ended = answer_words(
            "ended",
            "this machine",
            &json!({ "session": "cell_a1", "minutes": 3, "cell": true, "outcome": "finished", "last": "Done.", "changes": { "added": ["notes.md"], "changed": ["a\u{1b}[31m.rs"], "removed": [] } }),
        );
        assert!(
            ended.contains("finished after 3 min in its cell") && ended.contains("Added notes.md.") && ended.contains("Nothing is applied") && ended.contains("«Done.»"),
            "{ended}"
        );
        assert!(!ended.contains('\u{1b}'), "a file name from a cell is shown with no escape in it: {ended:?}");
        let none = answer_words(
            "ended",
            "this machine",
            &json!({ "session": "cell_a1", "minutes": 1, "cell": true, "outcome": "finished", "changes": { "added": [], "changed": [], "removed": [] } }),
        );
        assert!(none.contains("It changed no file."), "{none}");
    }
}

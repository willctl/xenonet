//! xenonet cells: the cell every Claude Code run in a cell begins from
//! (docs/design/confinement.md, "A run in a cell"). `prepare` makes it, in
//! this process (it takes minutes, which isn't a request's), behind your
//! wall, which the local service tells you: and it's yours, since that
//! answer is refused from under an agent. It signs in to nothing.
//!
//! `runs`, `diff`, `apply` and `discard` are what a run brought back: the
//! service reads the run's record and does the work, and refuses all four
//! from under an agent. What the cell made (names, text) is shown escaped,
//! never raw.

use crate::args::Flags;
use crate::js::{on, t};
use crate::out::{c, json, print, write, Done, Fail};
use crate::reach::need;
use serde_json::{json, Value};
use xenonet_service::cells::unsafe_char;

pub const HELP: &str = include_str!("help/cells.txt");

fn wall(flags: &Flags) -> Result<Value, Fail> {
    need(flags)?.request("GET", "/api/cells", None, &[]).map_err(|r| Fail::new(r.message, 1))
}

fn show(v: &Value) {
    if !on(v, "supported") {
        print("Cells aren't available here: Adytum makes them with Lima, which runs on macOS and Linux.");
    } else if let Some(p) = v.get("prepared").filter(|p| !p.is_null()) {
        print(format!("{} The cell {} is prepared behind your wall, with {}.", c::green("✓"), t(p, "cell"), t(p, "version")));
        for line in check_lines(&v["check"]) {
            print(line);
        }
    } else {
        print("No cell is prepared behind your wall yet. xenonet cells prepare makes one.");
    }
}

/// What is known of the cell's wall, as the lines the status and the check
/// print: what stands first, then every point that isn't held.
fn check_lines(check: &Value) -> Vec<String> {
    let again = "xenonet cells check tries it";
    let points = check["points"].as_array().cloned().unwrap_or_default();
    let of = |verdict: &str| points.iter().filter(|p| p["verdict"] == verdict).map(|p| t(p, "said")).collect::<Vec<_>>();
    let changed: Vec<&str> = check["changed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut out = vec![match t(check, "standing").as_str() {
        "held" => format!("{} Its wall was checked, and held at all {} points.", c::green("✓"), points.len()),
        "open" => format!("{} Its wall was checked and found open, so no run it is about begins from it. Prepare it again, then check it.", c::red("✗")),
        "stale" => format!("{} Its wall was checked before a change of {}, which says nothing of it now: {again} again.", c::red("!"), changed.join(", ")),
        "partial" => format!("{} Its wall was checked, but not at every point, which is not a pass.", c::red("!")),
        "unreadable" => format!("{} The record of its wall's check can't be read, so nothing begins from it: {again} again.", c::red("✗")),
        _ => format!("{} Its wall hasn't been checked since it was prepared: {again}.", c::red("!")),
    }];
    out.extend(of("open").into_iter().map(|said| format!("  {} {said}", c::red("✗"))));
    out.extend(of("unknown").into_iter().map(|said| format!("  {} {said}", c::red("!"))));
    out
}

fn check(flags: &Flags) -> Done {
    // Asked of the service first, which refuses it from under an agent.
    let v = wall(flags)?;
    if v.get("prepared").is_none_or(Value::is_null) {
        return Err(Fail::new("no cell is prepared behind your wall, so there is nothing to check: xenonet cells prepare makes one", 1));
    }
    if !flags.on("json") {
        print("Checking the cell's wall: two clones of it, one for each app, are made, tried from the inside and removed. This takes a few minutes, and signs in to nothing.");
    }
    let made = xenonet_service::cells::check_for(&t(&v, "wall")).map_err(|why| Fail::new(why, 1))?;
    let standing = if made.failed() {
        "open"
    } else if made.passed() {
        "held"
    } else {
        "partial"
    };
    if flags.on("json") {
        json(&json!({ "wall": t(&v, "wall"), "standing": standing, "check": made }));
    } else {
        for p in made.points.iter().filter(|p| p.verdict == xenonet_service::cells::check::Verdict::Held) {
            print(format!("  {} {}", c::green("✓"), p.said));
        }
        for line in check_lines(&json!({ "standing": standing, "points": made.points })) {
            print(line);
        }
    }
    // Only a check that tried everything and found it held is a success.
    Ok(i32::from(!made.passed()))
}

/// Text the cell made, as lines that can't act on this terminal: control
/// characters and invisible formatting ones (an escape sequence, a bidi
/// override) are shown as `\x1b` or `\u{202e}`, never sent as they are.
pub(crate) fn plain(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            c if (c as u32) < 0x80 && c.is_control() => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if unsafe_char(c) => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// A diff's text with the spaces at the end of each line written `\x20`, so trailing whitespace
/// shows on a terminal as the change it is. The first character of a line is the diff's own
/// marker (or a context line's space) and stays. The service writes a backslash of the file
/// doubled, so a file's own `\x20` arrives as `\\x20` and never reads as one of these.
fn mark_trailing(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let mut chars = line.chars();
            let first = chars.next().map_or(String::new(), String::from);
            let rest = chars.as_str();
            let body = rest.trim_end_matches(' ');
            format!("{first}{body}{}", "\\x20".repeat(rest.len() - body.len()))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The fewest characters of an id that name a run when it isn't typed whole.
const MIN_TYPED: usize = 6;

/// The run `typed` names among `ids`: an id typed whole, or at least six
/// characters (not counting `cell_`) from its start (with or without `cell_`) or its end, which
/// must name exactly one. Fewer would match nearly any run.
fn pick(ids: &[String], typed: &str) -> Result<String, String> {
    if ids.iter().any(|i| i == typed) {
        return Ok(typed.to_owned());
    }
    // `cell_` is on every id, so it names nothing: only what follows it counts.
    if typed.strip_prefix("cell_").unwrap_or(typed).chars().count() < MIN_TYPED {
        return Err(format!("{} is too short to name a run: type at least {MIN_TYPED} characters of its id. xenonet cells runs lists them.", plain(typed)));
    }
    let near: Vec<&String> = ids.iter().filter(|i| i.ends_with(typed) || i.starts_with(typed) || i.strip_prefix("cell_").is_some_and(|rest| rest.starts_with(typed))).collect();
    match near.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("no run is called {}. xenonet cells runs lists them.", plain(typed))),
        _ => Err(format!("{} names more than one run: use more of its id. xenonet cells runs lists them.", plain(typed))),
    }
}

/// The run's id from what the person typed (see [`pick`]).
fn resolve(flags: &Flags, typed: Option<&String>) -> Result<String, Fail> {
    let Some(typed) = typed else { return Err(Fail::new("which run? xenonet cells runs lists them.", 2)) };
    let listed = need(flags)?.request("GET", "/api/cells/runs", None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    let ids: Vec<String> = listed["runs"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_str().map(str::to_owned)).collect();
    pick(&ids, typed).map_err(|why| Fail::new(why, 1))
}

fn runs_list(flags: &Flags) -> Done {
    let v = need(flags)?.request("GET", "/api/cells/runs", None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() {
        print("No run in a cell is kept. A start with confine cell makes one.");
        return Ok(0);
    }
    for r in &runs {
        let n = |k: &str| r["changes"][k].as_array().map_or(0, Vec::len);
        let state = match t(r, "state").as_str() {
            "finished" => c::green("finished"),
            "failed" => c::red("failed"),
            other => other.to_owned(),
        };
        let changes = if r["changes"].is_null() { String::new() } else { format!(" {} added, {} changed, {} removed", n("added"), n("changed"), n("removed")) };
        let applied = if r["applied"].is_null() { "" } else { " (applied)" };
        print(format!("{}  {state}{applied}{changes}", plain(&t(r, "id"))));
        print(format!("    {}", plain(&crate::out::clip(&t(r, "prompt").replace('\n', " "), 100))));
        crate::commands::runs::print_signs(r);
    }
    Ok(0)
}

fn diff(flags: &Flags, args: &[String]) -> Done {
    let id = resolve(flags, args.get(1))?;
    let v = need(flags)?.request("GET", &format!("/api/cells/runs/{id}/diff"), None, &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(0);
    }
    let files = v["files"].as_array().cloned().unwrap_or_default();
    if files.is_empty() {
        print("The run changed nothing.");
        return Ok(0);
    }
    for f in &files {
        let note = if on(f, "hidden") { " (its change isn't shown here: --with-hidden is needed to apply it)" } else { "" };
        print(c::bold(format!("{} {}{note}", t(f, "kind"), plain(&t(f, "path")))));
        let text = mark_trailing(&plain(&t(f, "text")));
        write(&format!("{}{}", text, if text.ends_with('\n') { "" } else { "\n" }));
    }
    let more = v["more"].as_u64().unwrap_or(0);
    if more > 0 {
        print(format!(
            "{more} more files are not listed here. A run that changed more than {} files is not applied: copy what you want from the result folder.",
            xenonet_service::cells::FILES_MAX
        ));
    }
    // An apply writes exactly the listing printed above, which this digest names.
    let digest = t(&v, "digest");
    if more == 0 && digest.len() >= MIN_SEEN {
        print(c::dim(format!("To write exactly this into your folder: xenonet cells apply {id} --seen {}", &digest[..SHOWN_DIGEST.min(digest.len())])));
    }
    print(c::dim(format!("The result is in {}.", plain(&t(&v, "result")))));
    Ok(0)
}

/// The fewest hex characters of a diff's digest an apply takes, and how many the diff prints (the service takes 16 or more).
const MIN_SEEN: usize = 16;
const SHOWN_DIGEST: usize = 32;

/// The digest `--seen` gives: an apply is bound to a diff the person looked at.
fn seen_flag(flags: &Flags, id: &str) -> Result<String, Fail> {
    match flags.str("seen") {
        Some(d) if d.len() >= MIN_SEEN && d.chars().all(|c| c.is_ascii_hexdigit()) => Ok(d.to_owned()),
        Some(_) => Err(Fail::new(format!("--seen is the digest xenonet cells diff {id} prints, at least {MIN_SEEN} hex characters"), 2)),
        None => {
            Err(Fail::new(format!("an apply writes only what you looked at: run xenonet cells diff {id} first, then xenonet cells apply {id} --seen <the digest it prints>"), 2))
        }
    }
}

/// The names of the files `diff` marks hidden, from the diff `seen` names: refused when this
/// diff, taken now, isn't that one.
fn bound_hidden(diff: &Value, seen: &str) -> Result<Vec<String>, String> {
    if seen.len() < MIN_SEEN || !t(diff, "digest").to_ascii_lowercase().starts_with(&seen.to_ascii_lowercase()) {
        return Err("the change isn't the one you looked at: look at the diff again".into());
    }
    Ok(diff["files"].as_array().into_iter().flatten().filter(|f| on(f, "hidden")).map(|f| t(f, "path")).collect())
}

/// What an apply asks of the service. `--with-hidden` names the files the diff marks hidden,
/// from the diff `--seen` names, taken again now (`diff`): the service writes them only if they
/// are exactly the ones it finds hidden.
fn apply_body(flags: &Flags, seen: &str, diff: impl FnOnce() -> Result<Value, Fail>) -> Result<Value, Fail> {
    let with_hidden = if flags.on("withHidden") { json!(bound_hidden(&diff()?, seen).map_err(|why| Fail::new(why, 1))?) } else { json!(false) };
    Ok(json!({ "leaveHeldOut": flags.on("leaveHeldOut"), "withHidden": with_hidden, "seen": seen }))
}

fn apply(flags: &Flags, args: &[String]) -> Done {
    let id = resolve(flags, args.get(1))?;
    let seen = seen_flag(flags, &id)?;
    let body = apply_body(flags, &seen, || need(flags)?.request("GET", &format!("/api/cells/runs/{id}/diff"), None, &[]).map_err(|r| Fail::new(r.message, 1)))?;
    if !flags.on("json") {
        for n in body["withHidden"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            print(format!("{} its change isn't shown, and it is written because you asked: {}", c::red("!"), plain(n)));
        }
    }
    let v = need(flags)?.request("POST", &format!("/api/cells/runs/{id}/apply"), Some(&body), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if flags.on("json") {
        json(&v);
        return Ok(i32::from(!on(&v, "done")));
    }
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    for p in list("wrote") {
        print(format!("{} wrote {}", c::green("✓"), plain(p.as_str().unwrap_or(""))));
    }
    for p in list("removed") {
        print(format!("{} removed {}", c::green("✓"), plain(p.as_str().unwrap_or(""))));
    }
    let refused = list("refused");
    for r in &refused {
        print(format!("{} refused {}: {}", c::red("✗"), plain(&t(r, "path")), plain(&t(r, "why"))));
    }
    let held = refused.iter().any(|r| on(r, "held"));
    let result = plain(&t(&v, "result"));
    let partial = list("partial");
    if !partial.is_empty() {
        print(format!("{} The apply failed, and these could not be put back, so they are changed in your folder:", c::red("✗")));
        for p in &partial {
            print(format!("  {}", plain(p.as_str().unwrap_or(""))));
        }
        print("The original of each is kept beside it under the name given. The run's record says the same.");
        return Ok(1);
    }
    let hidden = list("hidden");
    if !hidden.is_empty() {
        print("Nothing was written to your folder. These were text files, and what they are now can't be shown in a diff (binary, or too large):");
        for p in &hidden {
            print(format!("{} {}", c::red("✗"), plain(p.as_str().unwrap_or(""))));
        }
        print(format!("Look at them in {result}. With --with-hidden (and --seen) they are written too."));
        return Ok(1);
    }
    if on(&v, "done") {
        let leftover = list("leftover");
        if !leftover.is_empty() {
            print(format!("{} Applied, but these backups of replaced files could not be removed; they are safe to delete:", c::red("!")));
            for p in &leftover {
                print(format!("  {}", plain(p.as_str().unwrap_or(""))));
            }
        }
        if refused.iter().any(|r| !on(r, "held")) {
            print("Applied, but not everything: see what was refused above.");
        } else if held {
            print(format!("Applied the rest. What was left out is still in {result}: copy it by hand if you want it."));
        }
        Ok(0)
    } else {
        print("Nothing was written to your folder.");
        if held {
            print(format!("The config files stay in {result} for you to copy by hand; with --leave-held-out the rest is applied and they are left there."));
        }
        Ok(1)
    }
}

fn discard(flags: &Flags, args: &[String]) -> Done {
    let id = resolve(flags, args.get(1))?;
    need(flags)?.request("POST", &format!("/api/cells/runs/{id}/discard"), Some(&json!({})), &[]).map_err(|r| Fail::new(r.message, 1))?;
    if !flags.on("json") {
        print(format!("{} discarded {id}: its record and result are gone.", c::green("✓")));
    } else {
        json(&json!({ "ok": true, "id": id }));
    }
    Ok(0)
}

pub fn run(args: &[String], flags: &Flags) -> Done {
    match args.first().map_or("status", String::as_str) {
        "runs" => runs_list(flags),
        "diff" => diff(flags, args),
        "apply" => apply(flags, args),
        "discard" => discard(flags, args),
        "check" => check(flags),
        "status" => {
            let v = wall(flags)?;
            if flags.on("json") {
                json(&v);
            } else {
                show(&v);
            }
            Ok(0)
        }
        "prepare" => {
            // Asked of the service first, which refuses it from under an agent.
            let v = wall(flags)?;
            if !on(&v, "supported") {
                return Err(Fail::new("cells aren't available here: Adytum makes them with Lima, which runs on macOS and Linux", 1));
            }
            if !flags.on("json") {
                print("Preparing the cell behind your wall: a new VM, its packages, and Claude Code. This takes a few minutes, and signs in to nothing.");
            }
            let made = xenonet_service::cells::prepare_for(&t(&v, "wall")).map_err(|why| Fail::new(why, 1))?;
            let v = serde_json::json!({ "wall": t(&v, "wall"), "supported": true, "prepared": made, "check": { "standing": "none" } });
            if flags.on("json") {
                json(&v);
            } else {
                show(&v);
            }
            Ok(0)
        }
        sub => Err(Fail::new(format!("no such: xenonet cells {sub}. xenonet cells --help says more."), 2)),
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_body, bound_hidden, check_lines, mark_trailing, pick, plain, seen_flag};
    use crate::args::parse;
    use serde_json::json;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn only_a_check_that_held_everywhere_reads_as_one_and_every_other_point_is_named() {
        let points = json!([
            { "id": "kernel", "verdict": "held", "said": "the cell runs a kernel of its own" },
            { "id": "metadata", "verdict": "open", "said": "a cloud metadata address answers in the cell" },
            { "id": "claude.network", "app": "claude", "verdict": "unknown", "said": "not checked: no network" },
        ]);
        let said = |check: serde_json::Value| check_lines(&check).join("\n");
        let open = said(json!({ "standing": "open", "points": points }));
        assert!(
            open.contains("found open") && open.contains("metadata address answers") && open.contains("not checked: no network") && !open.contains("kernel of its own"),
            "{open}"
        );
        assert!(said(json!({ "standing": "stale", "points": [], "changed": ["Lima", "Codex"] })).contains("before a change of Lima, Codex"));
        assert!(said(json!({ "standing": "partial", "points": points })).contains("not a pass"));
        assert!(said(json!({ "standing": "held", "points": [points[0]] })).contains("held at all 1 points"));
        // None, and an older service that says nothing of it.
        for none in [json!({ "standing": "none" }), json!(null)] {
            assert!(said(none).contains("hasn't been checked"));
        }
    }

    #[test]
    fn an_apply_without_the_digest_of_a_diff_is_refused_in_words_that_say_to_look_first() {
        let argv = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let id = "cell_0190d3e0-0000-7000-8000-00000000f001";
        let none = parse(&argv(&["cells", "apply", id]));
        let why = seen_flag(&none.flags, id).expect_err("no digest").message;
        assert!(why.contains(&format!("xenonet cells diff {id}")) && why.contains("--seen"), "{why}");
        // `--seen <digest>` takes the word after it, and `--seen=<digest>` is the same.
        let spaced = parse(&argv(&["cells", "apply", id, "--seen", DIGEST, "--with-hidden"]));
        assert_eq!((seen_flag(&spaced.flags, id).ok().as_deref(), spaced.rest.len()), (Some(DIGEST), 3));
        assert_eq!(seen_flag(&parse(&argv(&["cells", "apply", id, &format!("--seen={DIGEST}")])).flags, id).ok().as_deref(), Some(DIGEST));
        // Under 16 characters is not a digest.
        assert!(seen_flag(&parse(&argv(&["cells", "apply", id, "--seen", "0123"])).flags, id).is_err());
    }

    #[test]
    fn with_hidden_takes_its_names_from_the_diff_the_digest_names() {
        let diff = json!({ "digest": DIGEST, "files": [
            { "path": "a.txt", "hidden": false },
            { "path": "b.bin", "hidden": true },
            { "path": "c.rs", "hidden": true },
        ] });
        assert_eq!(bound_hidden(&diff, &DIGEST[..16]).expect("the same diff"), ["b.bin", "c.rs"]);
        assert_eq!(bound_hidden(&diff, DIGEST).expect("whole"), ["b.bin", "c.rs"]);
        let why = bound_hidden(&diff, "ffffffffffffffff").expect_err("another diff");
        assert!(why.contains("isn't the one you looked at") && why.contains("look at the diff again"), "{why}");
    }

    #[test]
    fn an_apply_asks_for_what_its_flags_say() {
        let flags = |more: &[&str]| parse(&["cells", "apply", "x"].iter().chain(more).map(ToString::to_string).collect::<Vec<_>>()).flags;
        let diff = || Ok(json!({ "digest": DIGEST, "files": [{ "path": "a.txt", "hidden": false }, { "path": "b.bin", "hidden": true }] }));
        let body = |more: &[&str]| apply_body(&flags(more), DIGEST, diff).map_err(|f| f.message).expect("a body");
        assert_eq!(body(&["--with-hidden", "--leave-held-out"]), json!({ "leaveHeldOut": true, "withHidden": ["b.bin"], "seen": DIGEST }));
        assert_eq!(body(&[]), json!({ "leaveHeldOut": false, "withHidden": false, "seen": DIGEST }));
        // A diff that is no longer the one looked at writes nothing.
        assert!(apply_body(&flags(&["--with-hidden"]), "ffffffffffffffff", diff).is_err());
    }

    fn ids() -> Vec<String> {
        ["cell_0190d3e0-0000-7000-8000-00000000f001", "cell_0190d3e0-0000-7000-8000-00000000f002", "cell_0190aaaa-0000-7000-8000-00000000f003"].map(str::to_owned).to_vec()
    }

    #[test]
    fn a_run_needs_six_characters_of_its_id_unless_typed_whole() {
        let ids = ids();
        for short in ["", "1", "c", "cell_", "f001", "0190", "f003", "cell_0190", "cell_0190a", "cell_f001"] {
            let why = pick(&ids, short).expect_err(&format!("{short:?} names nothing"));
            assert!(why.contains("too short"), "{short:?}: {why}");
        }
        assert_eq!(pick(&ids, &ids[0]).as_deref(), Ok(ids[0].as_str()), "the whole id");
        assert_eq!(pick(&ids, "0190aa").as_deref(), Ok(ids[2].as_str()), "the start after cell_");
        assert_eq!(pick(&ids, "cell_0190aa").as_deref(), Ok(ids[2].as_str()), "the start with cell_");
        assert_eq!(pick(&ids, "0000f003").as_deref(), Ok(ids[2].as_str()), "the end");
        assert!(pick(&ids, "0190d3").expect_err("two runs").contains("more than one"));
        assert!(pick(&ids, "ffffff").expect_err("none").contains("no run"));
    }

    #[test]
    fn the_terminal_shows_an_invisible_character_as_an_escape_and_leaves_a_rendered_line_alone() {
        // A line with a Hangul filler that makes a second name draws as the escape, not as nothing.
        assert_eq!(plain("const { timeout,\u{3164} } = req.query;"), "const { timeout,\\u{3164} } = req.query;");
        for c in ['\u{a0}', '\u{2800}', '\u{fe0f}', '\u{e0041}', '\u{3000}', '\u{34f}'] {
            assert!(!plain(&format!("a{c}b")).contains(c), "{c:?}");
        }
        // The service already rendered its text one-to-one (a backslash is `\\`): it is not changed again.
        let rendered = "+\"\\xff\" and \\\\xff and \\r and \\u{202e}\n";
        assert_eq!(plain(rendered), rendered);
    }

    #[test]
    fn the_diff_prints_32_hex_of_its_digest_and_the_service_still_takes_16() {
        assert_eq!(super::SHOWN_DIGEST, 32);
        assert_eq!(super::MIN_SEEN, 16);
        let argv = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();
        let id = "cell_0190d3e0-0000-7000-8000-00000000f001";
        let short = parse(&argv(&["cells", "apply", id, "--seen", &DIGEST[..16]]));
        assert_eq!(seen_flag(&short.flags, id).ok().as_deref(), Some(&DIGEST[..16]));
    }

    #[test]
    fn trailing_spaces_of_a_diff_line_are_written_as_x20_and_the_rest_is_left_alone() {
        let diff = "@@ -1 +1 @@ \n+a  \n+b\n \n   \n+c \t\n-  \n+d e\n+";
        let shown = mark_trailing(diff);
        assert_eq!(shown, "@@ -1 +1 @@\\x20\n+a\\x20\\x20\n+b\n \n \\x20\\x20\n+c \t\n-\\x20\\x20\n+d e\n+");
        // `\x20` is not an escape the service writes for a character of the file: a backslash it
        // writes doubled, so a file's own `\x20` arrives as `\\x20` and the two stay apart.
        let own = "+\\\\x20";
        assert_eq!(mark_trailing(own), own);
        // Undone, it is the text it came from.
        assert_eq!(shown.replace("\\x20", " "), diff);
    }
}

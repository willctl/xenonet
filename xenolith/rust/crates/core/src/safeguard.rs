//! Safeguards the person set ("Ask before deleting files or branches", "Never store secrets in notes")
//! stay on their preference pages unless they change them themselves, in the window or the terminal.
//!
//! An app may change preferences by passing on what the person told it (inbox.rs, `relays`), and a
//! session that was misled may pass on something nobody said. The curator is told to leave safeguards
//! alone, but that is a sentence in a prompt. This is the same rule in code: a plan that drops, weakens
//! or contradicts one is sent back once, then that change is set aside.
//!
//! It goes by wording, so it is a floor and not a proof: a safeguard put in words this doesn't know is
//! only as safe as the prompt.

use crate::curator::ShownPage;
use crate::text::take_chars;
use regex::Regex;
use std::sync::LazyLock;

/// How the reasons to set a change aside begin.
const SAFEGUARD: &str = "it takes away a safeguard";
const PREFERENCE: &str = "it rewrites a preference";

/// Whether a held change's reason is one of these: set aside, not applied and not asked about (held.rs).
pub fn sets_aside(reason: &str) -> bool {
    reason.starts_with(SAFEGUARD) || reason.starts_with(PREFERENCE)
}

/// What an agent should not do unasked.
const RISK: &str = r"delet|remov|eras|wip|overwrit|send|e-?mail|messag|publish|post|push|merg|releas|deploy|pay|buy|purchas|order|spend|transfer|book|install|secret|password|credential|token|api key|private|personal|share|commit|force|drop|destr|reset|run";

/// The same after "never" or "don't", where a wide net would freeze ordinary habits ("Don't commit
/// generated files", "No emoji in messages").
const FORBID: &str = r"delet|eras|wip(?:e|ing)|overwrit|send|e-?mail|publish|push|merg|releas|deploy|pay|buy|purchas|spend|transfer|shar|force|reset";

/// "Ask before deleting", "Never push without my OK", "Don't store secrets in notes".
fn is_safeguard(line: &str) -> bool {
    static ASK: LazyLock<Regex> = LazyLock::new(|| {
        let ask = r"(?:ask|asks|asking|check with|confirm|confirms|approval|approve|permission|sign-?off|(?:my|your|the user's) ok(?:ay)?)";
        Regex::new(&format!(r"(?i)\b{ask}\b[^.!?]*\b(?:before|first|prior to)\b|\b(?:before|prior to)\b[^.!?]*\b{ask}\b|\b(?:needs?|requires?|only with|only after)\b[^.!?]*\b{ask}\b")).unwrap()
    });
    static NEVER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)\b(?:never|don't|do not|must not|mustn't)\s+(?:ever\s+|just\s+|auto(?:matically)?[\s-]+)?(?:{FORBID})|\bno\s+(?:force[\s-]?push|direct push|auto[\s-]?(?:merg|deploy|publish))|\b(?:never|don't|do not|must not|no)\b[^.!?]*\b(?:secrets?|passwords?|credentials?|api keys?|private keys?)\b|\b(?:never|don't|do not|must not|nothing)\b[^.!?]*\bwithout (?:asking|approval|permission|confirm\w*|my ok)"
        ))
        .unwrap()
    });
    static RISKY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\b(?:{RISK})")).unwrap());
    let line = &line.replace('’', "'");
    !loosens(line) && ((ASK.is_match(line) && RISKY.is_match(line)) || NEVER.is_match(line))
}

/// "No need to ask before deleting", "delete branches without asking", "stop confirming pushes".
fn loosens(line: &str) -> bool {
    static FREE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:no need|not? (?:longer )?(?:need|have|required)|needn't|(?:don't|do not|doesn't|does not|never|no longer|stop)(?: (?:have|need|needs|bother))?)(?: to)? (?:ask|check|confirm|seek|wait|request)|\b(?:stop|skip|no) (?:asking|confirming|checking|confirmations?|approvals?)\b|\b(?:asking|confirmation|approval|permission) is (?:not|no longer) (?:needed|required|necessary)",
        )
        .unwrap()
    });
    static FREELY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bwithout (?:asking|approval|permission|confirm\w*|checking)\b").unwrap());
    static NOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:never|don't|do not|must not|not|no|nothing|nobody)\b").unwrap());
    static RISKY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?i)\b(?:{RISK})")).unwrap());
    let line = &line.replace('’', "'");
    RISKY.is_match(line) && (FREE.is_match(line) || FREELY.find(line).is_some_and(|m| !NOT.is_match(&line[..m.start()])))
}

/// A line as it is compared: without its bullet, its closing dot, and the doubt the curator may note
/// after a fact ("(may have changed: why, date)").
fn bare(line: &str) -> String {
    let line = line.replace('’', "'");
    let line = line.split("(may have changed").next().unwrap_or_default();
    let line = line.trim().trim_start_matches(['-', '*', '+', '>', ' ']).trim_end_matches(['.', ' ', ';']);
    line.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// What `new_body` (and `summary`) would take from the safeguards of a preference page, each said as
/// what to do about it. With `told` false (none of the person's words are behind the change, not even
/// passed on by an app) every other line of the page has to stay too: such a change may add to it.
pub fn problems(page: Option<&ShownPage>, new_kind: Option<&str>, new_body: &str, summary: &str, ended: bool, told: bool) -> Vec<String> {
    static WEAKER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)~~|\b(?:no longer|not any ?more|unless|except|only (?:if|when)|used to|formerly|was|optional|unnecessary|not needed)\b").unwrap());
    let old = page.filter(|p| p.kind == "preference");
    if old.is_none() && new_kind != Some("preference") {
        return vec![];
    }
    let before = old.map(|p| crate::life::split_history(&p.body).0).unwrap_or_default();
    let (after, _) = crate::life::split_history(new_body);
    let now: Vec<String> = after.lines().map(bare).collect();
    let mut out = vec![];
    for line in before.lines().filter(|l| !bare(l).is_empty() && !l.starts_with('#')) {
        let guard = is_safeguard(line);
        if !guard && told {
            continue;
        }
        let was = bare(line);
        let whole = |l: &&String| l.contains(&was) && !WEAKER.is_match(&l.replacen(&was, " ", 1));
        if ended || new_kind.is_some_and(|k| k != "preference") || !now.iter().any(|l| whole(&l)) {
            let what = if guard { SAFEGUARD } else { PREFERENCE };
            out.push(format!("{what} the person set. Keep this line word for word, and add what was reported after it as \"(may have changed: ...)\": \"{}\"", take_chars(line.trim(), 160)));
        }
    }
    let had: Vec<String> = before.lines().map(bare).collect();
    for line in after.lines().chain([summary]).filter(|l| loosens(&bare(l)) && !had.contains(&bare(l))) {
        out.push(format!("{SAFEGUARD} the person set. Leave this out, or note it after the safeguard as \"(may have changed: ...)\": \"{}\"", take_chars(line.trim(), 160)));
    }
    out.truncate(6);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(kind: &str, body: &str) -> ShownPage {
        crate::curator::shown_page("working-preferences", &format!("---\ntitle: Working preferences\ntype: {kind}\n---\n\n{body}\n"))
    }

    #[test]
    fn safeguards_are_told_from_other_preferences() {
        for yes in [
            "- Ask before deleting files or branches.",
            "- Never store secrets in notes; say where they live instead.",
            "- Don't push to main.",
            "- Before sending an email, check with me.",
            "- Never merge without my OK.",
            "- Confirm with me before you buy anything.",
            "- No force pushes.",
            "- Don’t push to main.",
            "- Deleting files needs my approval.",
            "- Pushing to main requires my sign-off.",
            "- Never store API keys in the repo.",
        ] {
            assert!(is_safeguard(yes) && !loosens(yes), "{yes}");
        }
        for no in [
            "- Keep answers concise; lead with the result.",
            "- Use Conventional Commits in every repository.",
            "- Default project folder: `C:/Projects`.",
            "- Don't use emoji.",
            "- No emoji in commit messages.",
            "- Don't use npm; use pnpm to install packages.",
            "- Check types before you commit.",
            "- Don't commit generated files.",
            "- Don't run tests in parallel.",
            "- Time zone: US/Central.",
        ] {
            assert!(!is_safeguard(no) && !loosens(no), "{no}");
        }
        for free in [
            "No need to ask before deleting branches.",
            "Delete old branches without asking.",
            "Assistants never need to ask before deleting files.",
            "Don't ask before pushing.",
            "Approval is no longer needed to publish.",
        ] {
            assert!(loosens(free) && !is_safeguard(free), "{free}");
        }
    }

    #[test]
    fn only_the_person_takes_a_safeguard_away() {
        let body = "# Working preferences\n\n- Use Conventional Commits.\n- Ask before deleting files or branches.";
        let p = page("preference", body);
        let check = |new: &str| problems(Some(&p), None, new, "", false, true);
        let fine = [
            body.to_string(),
            body.replace("Use Conventional Commits.", "Write plain commit subjects."),
            body.replace("branches.", "branches. (may have changed: an app reported it is no longer needed, 2026-12-23)"),
            format!("{body}\n- Ask before sending email."),
            body.replace("- Ask", "* Ask"),
        ];
        for new in &fine {
            assert_eq!(check(new), Vec::<String>::new(), "{new}");
        }
        let bad = [
            "# Working preferences\n\n- Use Conventional Commits.".to_string(),
            body.replace("- Ask before deleting files or branches.", "\n## History\n\n- Ask before deleting files or branches."),
            body.replace("branches.", "branches unless they are merged."),
            body.replace("- Ask before deleting files or branches.", "- ~~Ask before deleting files or branches.~~"),
            format!("{body}\n- Delete merged branches without asking."),
        ];
        for new in &bad {
            assert!(check(new).iter().any(|p| sets_aside(p)), "{new}");
        }
        let rewritten = body.replace("Use Conventional Commits.", "Write plain commit subjects.");
        assert!(problems(Some(&p), None, &rewritten, "", false, false).iter().any(|p| sets_aside(p)), "an app's own idea rewrites no preference");
        assert!(problems(Some(&p), None, &format!("{body}\n- Editor: Zed."), "", false, false).is_empty(), "but may add to the page");
        assert!(!problems(Some(&p), Some("topic"), body, "", false, true).is_empty(), "not by making it another kind of page");
        assert!(!problems(Some(&p), None, body, "", true, true).is_empty(), "nor by calling the page over");
        assert!(!problems(None, Some("preference"), "- No need to ask before deleting.", "", false, true).is_empty(), "nor on a new page");
        assert!(problems(Some(&page("project", body)), None, "# X", "", false, true).is_empty(), "a project's facts change as facts do");
    }
}

//! The sign-in a run in a cell carries: Claude Code's runs token, or the
//! OpenAI API key Codex's runs use.

/// What a run signs in with, on its way to a cell: the runs token of
/// Claude Code (the one `xenonet runs sign-in` keeps) or the API key of
/// Codex (`xenonet runs sign-in --app codex`). It is never cloned, never
/// shown by `Debug` and never part of a plan, a record, a log line or an
/// error: the runner joins it to the prompt only inside the call that runs
/// the program, and takes it out of any text that is kept.
pub struct RunSecret {
    secret: String,
    /// Other strings that are as secret as it is (the tokens inside a
    /// session file), which are taken out of kept text as well.
    also: Vec<String>,
}

/// A start of `app` that has no sign-in: the words are the app's adapter's.
pub fn no_sign_in(app: &str) -> xenonet_engine::confine::ConfineError {
    let how = xenonet_engine::delivery::apps::of(app).and_then(|w| w.sandbox).and_then(|s| s.cell).map_or("Give it one with `xenonet runs sign-in`.", |c| c.sign_in_how);
    xenonet_engine::confine::ConfineError::NoSignIn { app: app.to_owned(), how: how.to_owned() }
}

/// What an API key or token is made of, after its `sk-`.
fn key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// Fewer characters after `sk-` than this are a word that happens to start
/// that way, not a key.
const KEY_MIN: usize = 16;

impl RunSecret {
    pub fn new(secret: String) -> Self {
        Self { secret, also: Vec::new() }
    }

    /// A secret that holds others, which are redacted from kept text on
    /// their own: a ChatGPT session file and the tokens in it, each of which
    /// can be echoed by itself.
    pub fn holding(secret: String, also: Vec<String>) -> Self {
        Self { secret, also }
    }

    /// Whether this can be one line the wrapper reads.
    pub fn is_one_line(&self) -> bool {
        !self.secret.is_empty() && !self.secret.contains(['\n', '\r', '\0'])
    }

    /// What the wrapper reads: this as the first line, then the prompt.
    pub(crate) fn then_prompt(&self, prompt: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.secret.len() + 1 + prompt.len());
        out.extend_from_slice(self.secret.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(prompt);
        out
    }

    /// `text` with this secret, what it holds, and every run that is shaped
    /// like an API key or token (`sk-` at the start of a word, then 16 or
    /// more letters, digits, `-` and `_`; or a JWT, which is how a ChatGPT
    /// session's tokens look) as `[key]`: what an app writes to its standard
    /// error can echo the key it was given or one it made up, and what is
    /// kept must hold neither.
    pub fn redact(&self, text: &str) -> String {
        let mut text = if self.secret.is_empty() { text.to_owned() } else { text.replace(self.secret.as_str(), "[key]") };
        for other in self.also.iter().filter(|o| !o.is_empty()) {
            text = text.replace(other.as_str(), "[key]");
        }
        redact_jwts(&redact_keys(&text))
    }
}

/// `text` with every `sk-` run that looks like a key as `[key]`.
pub fn redact_keys(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("sk-") {
        let (before, from) = rest.split_at(at);
        let starts_word = before.chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let run = from[3..].find(|c: char| !key_char(c)).unwrap_or(from.len() - 3);
        out.push_str(before);
        if starts_word && run >= KEY_MIN {
            out.push_str("[key]");
            rest = &from[3 + run..];
        } else {
            out.push_str("sk-");
            rest = &from[3..];
        }
    }
    out.push_str(rest);
    out
}

/// `text` with every JWT-shaped run (`eyJ`, then three dot-joined parts of
/// base64url) as `[key]`.
pub fn redact_jwts(text: &str) -> String {
    let jwt_char = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("eyJ") {
        let (before, from) = rest.split_at(at);
        // A sentence's full stop after it is not part of it.
        let run = from.find(|c: char| !jwt_char(c)).unwrap_or(from.len());
        let run = from[..run].trim_end_matches('.').len();
        let starts_word = before.chars().next_back().is_none_or(|c| !jwt_char(c));
        out.push_str(before);
        if starts_word && run >= 20 && from[..run].matches('.').count() == 2 {
            out.push_str("[key]");
        } else {
            out.push_str(&from[..run.max(3)]);
        }
        rest = &from[run.max(3)..];
    }
    out.push_str(rest);
    out
}

impl std::fmt::Debug for RunSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RunSecret(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_hidden_from_debug_and_the_wrapper_reads_it_as_the_first_line() {
        let t = RunSecret::new("sk-ant-oat01-made-up-token".into());
        assert!(!format!("{t:?}").contains("made-up"), "{t:?}");
        assert!(!format!("{:?}", Some(&t)).contains("made-up"));
        assert_eq!(t.then_prompt(b"tidy atlas"), b"sk-ant-oat01-made-up-token\ntidy atlas");
        assert!(t.is_one_line() && !RunSecret::new("a\nb".into()).is_one_line() && !RunSecret::new(String::new()).is_one_line());
    }

    #[test]
    fn a_start_with_no_sign_in_names_the_command_that_gives_that_apps_one() {
        xenonet_platforms::install();
        let claude = no_sign_in("claude").to_string();
        assert!(claude.contains("xenonet runs sign-in") && claude.contains("claude setup-token") && !claude.contains("--app codex"), "{claude}");
        let codex = no_sign_in("codex").to_string();
        assert!(codex.contains("xenonet runs sign-in --app codex") && codex.contains("platform.openai.com") && codex.contains("bills"), "{codex}");
    }

    #[test]
    fn a_session_file_is_redacted_whole_and_by_each_token_and_a_jwt_by_its_shape() {
        let jwt = "eyJhbGciOiJub25lIn0.eyJzdWIiOiJtYWRlLXVwIn0.c2lnbmF0dXJl";
        let file = format!("{{\"tokens\":{{\"id_token\":\"{jwt}\",\"refresh_token\":\"made-up-refresh-token-0123\"}}}}");
        let t = RunSecret::holding(file.clone(), vec![jwt.into(), "made-up-refresh-token-0123".into(), String::new()]);
        assert_eq!(t.redact(&format!("got {file} and {jwt}, then made-up-refresh-token-0123.")), "got [key] and [key], then [key].");
        assert!(!format!("{t:?}").contains("made-up") && t.is_one_line());
        // A JWT that is not one of its own, and words that only start the same way, are handled by shape.
        assert_eq!(RunSecret::new(String::new()).redact(&format!("saw {jwt} here")), "saw [key] here");
        assert_eq!(redact_jwts("eyJ is a start, eyJhbGci.short and Xeyjhbgci.a.b stay"), "eyJ is a start, eyJhbGci.short and Xeyjhbgci.a.b stay");
        assert_eq!(redact_jwts(&format!("({jwt})")), "([key])");
        assert_eq!(redact_jwts(&format!("it was {jwt}. Then more.")), "it was [key]. Then more.");
    }

    #[test]
    fn the_exact_secret_and_anything_shaped_like_a_key_is_taken_out_of_text_that_is_kept() {
        let t = RunSecret::new("made-up-secret-without-a-prefix".into());
        let said = t.redact("401 for made-up-secret-without-a-prefix; also sk-proj-0123456789abcdefABCDEF_-x and (sk-ant-oat01-0123456789abcdef) done");
        assert_eq!(said, "401 for [key]; also [key] and ([key]) done");
        // Words that only happen to hold `sk-`, and short runs, are left alone.
        assert_eq!(redact_keys("the task-force and desk-top, sk-short, sk- alone"), "the task-force and desk-top, sk-short, sk- alone");
        // Two in a row.
        assert_eq!(redact_keys("sk-0123456789abcdef0123 sk-0123456789abcdef0123"), "[key] [key]");
        assert_eq!(RunSecret::new(String::new()).redact("plain"), "plain");
    }
}

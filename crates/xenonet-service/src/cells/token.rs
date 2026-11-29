//! The token a run in a cell signs in with.

/// XenoNet's runs token (the one `xenonet runs sign-in` keeps), on its way
/// to a cell. It is never cloned, never shown by `Debug` and never part of a
/// plan, a record, a log line or an error: the runner joins it to the prompt
/// only inside the call that runs the program.
#[derive(Debug)]
pub struct RunsToken(String);

impl RunsToken {
    pub fn new(token: String) -> Self {
        Self(token)
    }

    /// What the wrapper reads: this token as the first line, then the prompt.
    pub(crate) fn then_prompt(&self, _prompt: &[u8]) -> Vec<u8> {
        todo!("the token's line, then the prompt")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_hidden_from_debug_and_the_wrapper_reads_it_as_the_first_line() {
        let t = RunsToken::new("sk-ant-made-up-token".into());
        assert!(!format!("{t:?}").contains("made-up"), "{t:?}");
        assert!(!format!("{:?}", Some(&t)).contains("made-up"));
        assert_eq!(t.then_prompt(b"tidy atlas"), b"sk-ant-made-up-token\ntidy atlas");
    }
}

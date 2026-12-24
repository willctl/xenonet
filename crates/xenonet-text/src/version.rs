//! A program's version, as one type for the whole workspace: found in what
//! the program prints, read, and compared the way semver orders versions.

use crate::text::trim;
use std::cmp::Ordering;
use std::fmt;

/// A version: major, minor, patch and prerelease, with the text it was read
/// from. Two are equal when neither comes before the other, whatever their
/// text (`v2.1` and `2.1.0`; what follows a `+` is a build, and never
/// counts).
#[derive(Clone, Debug)]
pub struct Version {
    text: String,
    numbers: [u64; 3],
    pre: Option<String>,
}

impl Version {
    pub fn new(major: u64, minor: u64, patch: u64, pre: Option<&str>) -> Version {
        let text = format!("{major}.{minor}.{patch}{}", pre.map_or(String::new(), |p| format!("-{p}")));
        Version { text, numbers: [major, minor, patch], pre: pre.map(str::to_string) }
    }

    /// Text that is a version and nothing else: `2.1.288`, `v2.1`,
    /// `0.155.0-alpha.9.2`, `1.0.0+build`. A missing part is 0.
    pub fn parse(text: &str) -> Option<Version> {
        let whole = trim(text);
        let s = whole.strip_prefix('v').unwrap_or(whole);
        let (main, build) = s.split_once('+').map_or((s, None), |(m, b)| (m, Some(b)));
        let (nums, pre) = main.split_once('-').map_or((main, None), |(n, p)| (n, Some(p)));
        if !build.is_none_or(identifiers) || !pre.is_none_or(identifiers) {
            return None;
        }
        let mut numbers = [0; 3];
        for (i, part) in nums.split('.').enumerate() {
            if !digits(part) {
                return None;
            }
            *numbers.get_mut(i)? = part.parse().unwrap_or(u64::MAX);
        }
        Some(Version { text: whole.to_string(), numbers, pre: pre.map(str::to_string) })
    }

    /// The first `x.y.z` in what a program says of itself, with its
    /// prerelease or build: `2.1.340 (Claude Code)`, `codex-cli
    /// 0.150.0-alpha.1`, `GitHub Copilot CLI 1.0.129.`.
    pub fn find(text: &str) -> Option<Version> {
        let b = text.as_bytes();
        let run = |from: usize, ok: &dyn Fn(u8) -> bool| from + b[from..].iter().take_while(|c| ok(**c)).count();
        let digit = |c: u8| c.is_ascii_digit();
        let mut at = 0;
        while at < b.len() {
            if !digit(b[at]) {
                at += 1;
                continue;
            }
            let first = run(at, &digit);
            let end = (0..2).try_fold(first, |end, _| {
                let next = (b.get(end) == Some(&b'.')).then(|| run(end + 1, &digit))?;
                (next > end + 1).then_some(next)
            });
            let Some(end) = end else {
                at = first;
                continue;
            };
            let tail = if matches!(b.get(end), Some(b'-' | b'+')) { run(end + 1, &|c| c.is_ascii_alphanumeric() || b".+-".contains(&c)) } else { end };
            // A sentence's full stop, or a dash before what isn't a tag.
            let with_tail = text[at..tail].trim_end_matches(['.', '-', '+']);
            return Version::parse(with_tail).or_else(|| Version::parse(&text[at..end]));
        }
        None
    }

    /// The version as it was written, without what was around it.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Major, minor and patch.
    pub fn numbers(&self) -> [u64; 3] {
        self.numbers
    }

    /// The prerelease, without its dash (`alpha.9.2`).
    pub fn pre(&self) -> Option<&str> {
        self.pre.as_deref()
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Version) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Version {}
impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Version) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Version {
    fn cmp(&self, other: &Version) -> Ordering {
        self.numbers.cmp(&other.numbers).then_with(|| compare_pre(self.pre(), other.pre()))
    }
}

fn digits(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())
}

fn identifiers(t: &str) -> bool {
    !t.is_empty() && t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
}

/// A prerelease comes before its release; two compare part by part, numbers
/// as numbers and before words, and the shorter first.
fn compare_pre(a: Option<&str>, b: Option<&str>) -> Ordering {
    let (a, b) = match (a, b) {
        (None, None) => return Ordering::Equal,
        (None, _) => return Ordering::Greater,
        (_, None) => return Ordering::Less,
        (Some(a), Some(b)) => (a, b),
    };
    let (mut x, mut y) = (a.split('.'), b.split('.'));
    loop {
        let (p, q) = match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) => (p, q),
        };
        let c = match (digits(p), digits(q)) {
            (true, true) => p.parse().unwrap_or(u64::MAX).cmp(&q.parse().unwrap_or(u64::MAX)),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            // As a dictionary orders them: case last.
            _ => p.to_lowercase().cmp(&q.to_lowercase()).then_with(|| q.cmp(p)),
        };
        if c != Ordering::Equal {
            return c;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_found_in_what_programs_print() {
        for (said, want) in [
            ("2.1.340 (Claude Code)\n", "2.1.340"),
            ("codex-cli 0.150.0-alpha.1\n", "0.150.0-alpha.1"),
            ("grok 1.0.77 (50ca579fa996) [stable]", "1.0.77"),
            ("GitHub Copilot CLI 1.0.129.\nRun 'copilot update'", "1.0.129"),
            ("Hermes Agent v0.19.0 (2026.12.1)", "0.19.0"),
            ("ngrok version 3.30.0-", "3.30.0"),
            ("10.20.30+build.5", "10.20.30+build.5"),
            ("node 24, then 1.2 and 127.0.0.1", "127.0.0"),
            // A tag that isn't semver's stays off, and the numbers count.
            ("0.22.0rc1", "0.22.0"),
        ] {
            assert_eq!(Version::find(said).as_ref().map(Version::as_str), Some(want), "{said}");
        }
        for none in ["", "not a version", "2.1", "1..2.3", "v2"] {
            assert!(Version::find(none).is_none(), "{none}");
        }
    }

    #[test]
    fn versions_read_whole_and_order_as_semver_does() {
        let v = |t: &str| Version::parse(t).unwrap_or_else(|| panic!("{t} is a version"));
        for bad in ["", "v", "1.2.3.4", "1.x", "1.2.3-", "1.2.3+", "2.1.0 (Claude Code)", "-1.0.0"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
        let ordered = ["0.9.0", "0.155.0-1", "0.155.0-alpha", "0.155.0-alpha.9", "0.155.0-alpha.10", "0.155.0-beta", "0.155.0", "1.0.0", "2.1.9", "2.1.10"];
        for pair in ordered.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} is before {}", pair[0], pair[1]);
        }
        assert_eq!(v("v2.1"), v("2.1.0+anything"));
        assert_eq!((v("v2.1").to_string().as_str(), v("2.1.3-rc.1").numbers(), v("2.1.3-rc.1").pre()), ("v2.1", [2, 1, 3], Some("rc.1")));
        assert_eq!(Version::new(1, 2, 3, Some("rc.1")), v("1.2.3-rc.1"));
    }
}

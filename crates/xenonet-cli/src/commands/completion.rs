//! xenonet completion <zsh|bash> (cli/commands/completion.js): tab
//! completion for the xenonet command, from its command table.

use super::takes::takes;
use super::theme::BUILT_IN;
use super::COMMANDS;
use crate::args::Flags;
use crate::out::{print, Done, Fail};

pub const HELP: &str = include_str!("help/completion.txt");

const FLAGS: [&str; 7] = ["--json", "--dev", "--demo", "--port", "--no-color", "--help", "--version"];

// What comes after each command that takes something of its own: its words,
// then its flags. The apps connect and hook take are the registry's, and
// the themes theme's.
fn args() -> Vec<(&'static str, String)> {
    let apps: Vec<&str> = xenonet_adapter::apps::with("connect").map(|a| a.id.as_str()).collect();
    COMMANDS
        .iter()
        .filter(|c| c.name != "components")
        .filter_map(|c| {
            let own = takes(c.name);
            let mut offered: Vec<String> = match c.name {
                "connect" | "disconnect" | "hook" => apps.iter().map(ToString::to_string).collect(),
                "theme" => BUILT_IN.iter().chain(&["copy"]).map(ToString::to_string).collect(),
                _ => own.words.iter().map(ToString::to_string).collect(),
            };
            offered.extend(own.flags.iter().map(|f| format!("--{f}")));
            (!offered.is_empty()).then(|| (c.name, offered.join(" ")))
        })
        .collect()
}

pub fn run(words: &[String], _flags: &Flags) -> Done {
    let shown: Vec<_> = COMMANDS.iter().filter(|c| !c.hidden).collect();
    match words.first().map(String::as_str) {
        Some("zsh") => {
            let list: Vec<String> = shown.iter().map(|c| format!("    '{}:{}'", c.name, c.about().replace('\'', "'\\''"))).collect();
            let cases: Vec<String> = args().iter().map(|(k, v)| format!("      {k}) compadd -- {v} || _files ;;")).collect();
            print(format!(
                "#compdef xenonet
_xenonet() {{
  local -a commands
  commands=(
{}
  )
  if (( CURRENT == 2 )); then
    _describe 'command' commands
    compadd -- {}
  else
    case $words[2] in
{}
      *) _files ;;
    esac
  fi
}}
compdef _xenonet xenonet",
                list.join("\n"),
                FLAGS.join(" "),
                cases.join("\n")
            ));
            Ok(0)
        }
        Some("bash") => {
            let cases: Vec<String> = args().iter().map(|(k, v)| format!("    {k}) COMPREPLY=($(compgen -W \"{v}\" -- \"$cur\")) ;;")).collect();
            let names: Vec<&str> = shown.iter().map(|c| c.name).collect();
            print(format!(
                "_xenonet() {{
  local cur=\"${{COMP_WORDS[COMP_CWORD]}}\"
  if [ \"$COMP_CWORD\" -eq 1 ]; then
    COMPREPLY=($(compgen -W \"{} {}\" -- \"$cur\"))
    return
  fi
  case \"${{COMP_WORDS[1]}}\" in
{}
    *) COMPREPLY=($(compgen -f -- \"$cur\")) ;;
  esac
}}
complete -o default -F _xenonet xenonet",
                names.join(" "),
                FLAGS.join(" "),
                cases.join("\n")
            ));
            Ok(0)
        }
        _ => Err(Fail::new("say which shell: xenonet completion zsh, or xenonet completion bash", 2)),
    }
}

#[cfg(test)]
mod tests {
    use super::args;

    #[test]
    fn it_offers_what_a_command_takes_now() {
        let args = args();
        let of = |name: &str| args.iter().find(|(n, _)| *n == name).map(|(_, v)| v.split(' ').collect::<Vec<_>>()).unwrap_or_default();
        let net = of("net");
        assert!(["invite", "share", "relay", "mailbox", "--network"].iter().all(|w| net.contains(w)), "{net:?}");
        assert!(!net.contains(&"gateway") && !net.contains(&"add-machine"), "{net:?}");
        assert!(of("actor").contains(&"listen") && of("actor").contains(&"wake"));
        assert!(of("service").contains(&"start") && of("doctor").contains(&"--only"));
        assert!(of("connect").contains(&"claude") && of("theme").contains(&"copy"));
    }
}

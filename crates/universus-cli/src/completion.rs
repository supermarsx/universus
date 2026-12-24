//! Completion for four shells, made from the table of commands.

use crate::failure::{usage, Result};
use crate::words::{all, Flag, EVERYWHERE};

pub const SHELLS: &[&str] = &["bash", "zsh", "fish", "powershell"];

/// What can follow each beginning: "" -> init, staff, ...; "staff" -> first, ...;
/// "staff first" -> its options.
fn followers() -> Vec<(String, Vec<&'static str>)> {
    let mut found: Vec<(String, Vec<&'static str>)> = vec![(String::new(), Vec::new())];
    let mut add = |before: &str, next: &'static str| {
        let at = match found.iter().position(|(name, _)| name == before) {
            Some(at) => at,
            None => {
                found.push((before.to_string(), Vec::new()));
                found.len() - 1
            }
        };
        if !found[at].1.contains(&next) {
            found[at].1.push(next);
        }
    };
    for word in all() {
        match word.name.split_once(' ') {
            Some((group, name)) => {
                add("", group);
                add(group, name);
            }
            None => add("", word.name),
        }
        if word.passes_on {
            continue;
        }
        if word.name == "completion" {
            for shell in SHELLS {
                add(word.name, shell);
            }
        }
        for Flag { name, .. } in word.flags.iter().chain(EVERYWHERE) {
            add(word.name, name);
        }
    }
    found
}

pub fn script(shell: &str) -> Result<String> {
    let followers = followers();
    Ok(match shell {
        "bash" => {
            let cases: String = followers
                .iter()
                .map(|(before, next)| format!("    \"{before}\") next=\"{}\" ;;\n", next.join(" ")))
                .collect();
            format!(
                "# In ~/.bashrc: source <(universus completion bash)
_universus() {{
  local word=${{COMP_WORDS[COMP_CWORD]}} before= next= i
  for ((i = 1; i < COMP_CWORD && i < 3; i++)); do
    [[ ${{COMP_WORDS[i]}} == -* ]] || before=\"${{before:+$before }}${{COMP_WORDS[i]}}\"
  done
  while :; do
    case \"$before\" in
{cases}    esac
    [[ -z $next && $before == *' '* ]] || break
    before=${{before% *}}
  done
  mapfile -t COMPREPLY < <(compgen -W \"$next\" -- \"$word\")
  [[ ${{#COMPREPLY[@]}} -gt 0 ]] || mapfile -t COMPREPLY < <(compgen -f -- \"$word\")
}}
complete -F _universus universus ./universus
"
            )
        }
        "zsh" => {
            let cases: String = followers
                .iter()
                .map(|(before, next)| format!("    \"{before}\") next=({}) ;;\n", next.join(" ")))
                .collect();
            format!(
                "#compdef universus
# In ~/.zshrc, after compinit: source <(universus completion zsh)
_universus() {{
  local before= i
  local -a next
  for ((i = 2; i < CURRENT && i < 4; i++)); do
    [[ ${{words[i]}} == -* ]] || before=\"${{before:+$before }}${{words[i]}}\"
  done
  while true; do
    case \"$before\" in
{cases}    esac
    [[ ${{#next}} -eq 0 && $before == *' '* ]] || break
    before=${{before% *}}
  done
  compadd -a next || _files
}}
compdef _universus universus ./universus
"
            )
        }
        "fish" => {
            let mut out = String::from(
                "# universus completion fish > ~/.config/fish/completions/universus.fish\n\
                 function __universus_before\n\
                 \x20 set -l words (commandline -opc)[2..]\n\
                 \x20 set -l plain (string match -v -- '-*' $words)[1..2]\n\
                 \x20 test \"$argv\" = \"$plain\"; or test \"$argv\" = \"$plain[1]\" -a (count (string split ' ' -- $argv)) = 1\n\
                 end\n",
            );
            for (before, next) in &followers {
                for name in next {
                    let what = match name.strip_prefix("--") {
                        Some(long) => format!("-l {long}"),
                        None => format!("-f -a {name}"),
                    };
                    let when = if before.is_empty() {
                        "__fish_use_subcommand".to_string()
                    } else {
                        format!("__universus_before {before}")
                    };
                    out.push_str(&format!("complete -c universus -n '{when}' {what}\n"));
                }
            }
            out
        }
        "powershell" => {
            let cases: String = followers
                .iter()
                .map(|(before, next)| {
                    let next: Vec<_> = next.iter().map(|name| format!("'{name}'")).collect();
                    format!("    '{before}' = @({})\n", next.join(", "))
                })
                .collect();
            format!(
                "# In $PROFILE: universus completion powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -Native -CommandName universus, universus.ps1, universus.exe -ScriptBlock {{
  param($word, $tree, $cursor)
  $next = @{{
{cases}  }}
  $plain = @($tree.CommandElements | Select-Object -Skip 1 | ForEach-Object {{ \"$_\" }} | Where-Object {{ $_ -notlike '-*' }})
  if ($word -and $plain.Count -gt 0 -and $plain[-1] -eq $word) {{ $plain = @($plain | Select-Object -SkipLast 1) }}
  $before = ($plain | Select-Object -First 2) -join ' '
  if (-not $next.ContainsKey($before)) {{ $before = \"$($plain | Select-Object -First 1)\" }}
  $next[$before] | Where-Object {{ $_ -like \"$word*\" }} | ForEach-Object {{ [System.Management.Automation.CompletionResult]::new($_) }}
}}
"
            )
        }
        other => {
            return Err(usage(format!("no completion for {other}"))
                .next(format!("One of: {}", SHELLS.join(", "))))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shell_knows_every_command_and_option() {
        for shell in SHELLS {
            let script = script(shell).unwrap();
            for word in all() {
                for part in word.name.split(' ') {
                    assert!(script.contains(part), "{shell}: {}", word.name);
                }
                for flag in word.flags {
                    let name = flag.name.trim_start_matches('-');
                    assert!(
                        script.contains(name),
                        "{shell}: {} {}",
                        word.name,
                        flag.name
                    );
                }
            }
        }
        assert!(script("tcsh").is_err());
    }
}

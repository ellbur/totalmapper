
// vim: shiftwidth=2

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use clap::{Command, ValueEnum};
use clap::builder::{PossibleValue, PossibleValuesParser};
use clap_complete::Shell;
use crate::default_fancy_layouts::DEFAULT_LAYOUTS;

// The installed files are small stubs that ask totalmapper for the real
// script, so they do not go out of date when totalmapper is upgraded. The
// .deb package installs the same files.
const BASH_STUB: &str = include_str!("../completions/totalmapper.bash");
const ZSH_STUB: &str = include_str!("../completions/_totalmapper");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionShell {
  Bash,
  Zsh
}

impl ValueEnum for CompletionShell {
  fn value_variants<'a>() -> &'a [Self] {
    &[CompletionShell::Bash, CompletionShell::Zsh]
  }

  fn to_possible_value(&self) -> Option<PossibleValue> {
    Some(PossibleValue::new(match self {
      CompletionShell::Bash => "bash",
      CompletionShell::Zsh => "zsh"
    }))
  }
}

pub fn print_completions(app: Command, shell: CompletionShell) {
  let generator = match shell {
    CompletionShell::Bash => Shell::Bash,
    CompletionShell::Zsh => Shell::Zsh
  };
  clap_complete::generate(generator, &mut with_layout_names(app), "totalmapper", &mut std::io::stdout());
}

// Lets the completion scripts offer the names of the builtin layouts. This is
// not part of the normal command line definition because there it would replace
// our own error message for unknown layouts.
fn with_layout_names(app: Command) -> Command {
  let mut names: Vec<&'static str> = DEFAULT_LAYOUTS.keys().map(|name| name.as_str()).collect();
  names.sort();

  app.mut_subcommands(|subcommand| {
    subcommand.mut_args(|arg| {
      if arg.get_id() == "default_layout" || arg.get_id() == "NAME" {
        arg.value_parser(PossibleValuesParser::new(names.clone()))
      } else {
        arg
      }
    })
  })
}

pub fn install_completions(shell: Option<CompletionShell>) -> Result<(), String> {
  let shells = match shell {
    Some(shell) => vec![shell],
    None => {
      let found: Vec<CompletionShell> = [(CompletionShell::Bash, "bash"), (CompletionShell::Zsh, "zsh")]
        .iter()
        .filter(|(_, program)| is_on_path(program))
        .map(|(shell, _)| *shell)
        .collect();
      if found.is_empty() {
        return Err("Error: found neither bash nor zsh. To install anyway, name the shell, e.g. `totalmapper install-completions bash`.".to_string());
      }
      found
    }
  };

  let is_root = unsafe { libc::geteuid() } == 0;

  for shell in shells {
    let path = completion_path(shell, is_root, |name| std::env::var_os(name))?;
    write_stub(shell, &path)?;
    println!("Installed {}", path.display());
    print_setup_hint(shell, is_root, &path);
  }

  if !is_on_path("totalmapper") {
    println!("\nWARNING: totalmapper is not in your PATH. Completion will not work until it is.");
  }

  Ok(())
}

fn completion_path<F: Fn(&str) -> Option<OsString>>(shell: CompletionShell, is_root: bool, env: F) -> Result<PathBuf, String> {
  let env_dir = |name: &str| env(name).map(PathBuf::from).filter(|dir| dir.is_absolute());

  let data_dir = || {
    if is_root {
      Ok(PathBuf::from("/usr/local/share"))
    } else {
      env_dir("XDG_DATA_HOME")
        .or_else(|| env_dir("HOME").map(|home| home.join(".local/share")))
        .ok_or_else(|| "Error: could not find your home directory: HOME is not set.".to_string())
    }
  };

  match shell {
    CompletionShell::Bash => {
      let dir = match env_dir("BASH_COMPLETION_USER_DIR") {
        Some(dir) if !is_root => dir,
        _ => data_dir()?.join("bash-completion")
      };
      Ok(dir.join("completions/totalmapper"))
    },
    CompletionShell::Zsh => Ok(data_dir()?.join("zsh/site-functions/_totalmapper"))
  }
}

fn write_stub(shell: CompletionShell, path: &Path) -> Result<(), String> {
  let stub = match shell {
    CompletionShell::Bash => BASH_STUB,
    CompletionShell::Zsh => ZSH_STUB
  };
  let dir = path.parent().unwrap();
  std::fs::create_dir_all(dir)
    .map_err(|e| format!("Error creating {}: {}", dir.display(), e))?;
  std::fs::write(path, stub)
    .map_err(|e| format!("Error writing {}: {}", path.display(), e))
}

fn print_setup_hint(shell: CompletionShell, is_root: bool, path: &Path) {
  match shell {
    CompletionShell::Bash => {
      println!("  Bash loads this file through the bash-completion package. If you don't have that package, add this line to ~/.bashrc instead:");
      println!("    eval \"$(totalmapper print-completions bash)\"");
    },
    CompletionShell::Zsh => {
      if is_root {
        println!("  Zsh loads this file if completion is turned on. If it isn't, add this line to ~/.zshrc:");
      } else {
        println!("  To let Zsh find this file, add these lines to ~/.zshrc, before any existing call to compinit:");
        println!("    fpath=('{}' $fpath)", path.parent().unwrap().display());
      }
      println!("    autoload -Uz compinit && compinit");
    }
  }
  println!("  Then open a new shell.");
}

fn is_on_path(program: &str) -> bool {
  match std::env::var_os("PATH") {
    None => false,
    Some(path) => std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn path(shell: CompletionShell, is_root: bool, vars: &[(&str, &str)]) -> Result<String, String> {
    completion_path(shell, is_root, |name| {
      vars.iter().find(|(k, _)| *k == name).map(|(_, v)| OsString::from(v))
    }).map(|p| p.display().to_string())
  }

  #[test]
  fn test_user_paths() {
    let home = ("HOME", "/home/a");
    assert_eq!(path(CompletionShell::Bash, false, &[home]).unwrap(), "/home/a/.local/share/bash-completion/completions/totalmapper");
    assert_eq!(path(CompletionShell::Zsh, false, &[home]).unwrap(), "/home/a/.local/share/zsh/site-functions/_totalmapper");
    assert_eq!(path(CompletionShell::Bash, false, &[home, ("XDG_DATA_HOME", "/data")]).unwrap(), "/data/bash-completion/completions/totalmapper");
    assert_eq!(path(CompletionShell::Bash, false, &[home, ("BASH_COMPLETION_USER_DIR", "/bc")]).unwrap(), "/bc/completions/totalmapper");
    assert!(path(CompletionShell::Zsh, false, &[]).is_err());
  }

  #[test]
  fn test_root_paths_ignore_user_settings() {
    let vars = [("HOME", "/home/a"), ("XDG_DATA_HOME", "/data"), ("BASH_COMPLETION_USER_DIR", "/bc")];
    assert_eq!(path(CompletionShell::Bash, true, &vars).unwrap(), "/usr/local/share/bash-completion/completions/totalmapper");
    assert_eq!(path(CompletionShell::Zsh, true, &vars).unwrap(), "/usr/local/share/zsh/site-functions/_totalmapper");
  }
}

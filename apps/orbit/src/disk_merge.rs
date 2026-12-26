//! Junta o texto que a pessoa está editando com o que um agente, o Git ou outro editor gravou
//! no mesmo arquivo. Usa o `git merge-file`, que não precisa de repositório.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use uuid::Uuid;

/// Pasta temporária apagada no fim, com o texto do arquivo dentro.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `mine` e `theirs` saíram de `base`. `Ok(None)` quando as duas mudaram as mesmas linhas.
pub fn merge(base: &str, mine: &str, theirs: &str) -> Result<Option<String>, String> {
    let dir = std::env::temp_dir().join(format!("orbit-merge-{}", Uuid::new_v4()));
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(|err| err.to_string())?;
    let dir = Scratch(dir);
    // A quebra no fim deixa a última linha igual às outras; sai de novo no resultado.
    for (name, text) in [("mine", mine), ("base", base), ("theirs", theirs)] {
        std::fs::write(dir.0.join(name), format!("{text}\n")).map_err(|err| err.to_string())?;
    }
    let mut cmd = Command::new("git");
    cmd.args(["merge-file", "-p", "mine", "base", "theirs"])
        .current_dir(&dir.0)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|err| err.to_string())?;
    match out.status.code() {
        Some(0) => {
            let text = String::from_utf8(out.stdout).map_err(|err| err.to_string())?;
            Ok(Some(text.strip_suffix('\n').unwrap_or(&text).to_string()))
        }
        // O número de trechos em conflito, até 127; acima disso é erro do git.
        Some(1..=127) => Ok(None),
        code => Err(format!("git merge-file: {code:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_in_different_places_are_joined() {
        let base = "um\ndois\ntrês\nquatro\ncinco";
        let mine = "UM\ndois\ntrês\nquatro\ncinco";
        let theirs = "um\ndois\ntrês\nquatro\ncinco\nseis";
        assert_eq!(
            merge(base, mine, theirs).unwrap().as_deref(),
            Some("UM\ndois\ntrês\nquatro\ncinco\nseis")
        );
        assert_eq!(merge("", "", "novo").unwrap().as_deref(), Some("novo"));
    }

    #[test]
    fn the_same_line_changed_twice_is_not_joined() {
        assert_eq!(merge("a\nb\nc", "a\nX\nc", "a\nY\nc").unwrap(), None);
    }
}

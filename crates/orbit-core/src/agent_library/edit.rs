//! Criar e apagar itens. Editar é com o editor do Orbit, que grava o texto como está.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::{Item, Kind, Layout, Place};
use crate::i18n::{tr, trf};
use crate::text_fold::fold_char;
use crate::AgentKind;

const MAX_NAME: usize = 64;

/// O nome como os agentes aceitam: minúsculas, números e hífens. "Revisar PR" vira `revisar-pr`.
/// `None` quando não sobra nada, ou quando o nome é reservado.
pub fn clean_name(raw: &str) -> Option<String> {
    let mut name = String::new();
    for c in raw.chars().map(fold_char) {
        if c.is_ascii_alphanumeric() {
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        if name.len() == MAX_NAME {
            break;
        }
    }
    let name = name.trim_end_matches('-');
    // `synced` e `anthropic-skills` são do Claude Code; os outros, do Windows.
    let device = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    let reserved = matches!(
        name,
        "" | "synced" | "anthropic-skills" | "con" | "prn" | "aux" | "nul"
    ) || device("com")
        || device("lpt");
    (!reserved).then(|| name.to_string())
}

/// O arquivo que [`create`] cria.
pub fn target(place: &Place, name: &str) -> PathBuf {
    match place.layout {
        Layout::Single => place.path.clone(),
        Layout::SkillFolders => place.path.join(name).join("SKILL.md"),
        Layout::Files { toml: true, .. } => place.path.join(format!("{name}.toml")),
        Layout::Files { toml: false, .. } | Layout::FilesOrFolders => {
            place.path.join(format!("{name}.md"))
        }
    }
}

/// Cria o item, sem nunca escrever por cima de outro, e devolve o arquivo para abrir.
pub fn create(place: &Place, name: &str, description: &str) -> Result<PathBuf, String> {
    let file = target(place, name);
    let fail = |err: std::io::Error| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            tr("Já existe um item com este nome aqui.").to_string()
        } else {
            trf(
                "Não foi possível criar {path}: {err}",
                &[("path", &file.display()), ("err", &err)],
            )
        }
    };
    let parent = file.parent().unwrap_or(&place.path);
    if place.layout == Layout::SkillFolders {
        std::fs::create_dir_all(&place.path).map_err(fail)?;
        // Uma pasta que já existe pode ter arquivos de alguém, mesmo sem um SKILL.md.
        std::fs::create_dir(parent).map_err(fail)?;
    } else {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .map_err(fail)?;
    out.write_all(content(place, name, description).as_bytes())
        .map_err(fail)?;
    Ok(file)
}

fn content(place: &Place, name: &str, description: &str) -> String {
    let description = description.trim();
    let body = match place.kind {
        Kind::Skill => tr("Escreva aqui o passo a passo que o agente deve seguir."),
        Kind::Agent => tr("Escreva aqui o papel deste agente e como ele deve trabalhar."),
        Kind::Command => tr("Escreva aqui o pedido que este comando manda ao agente."),
        _ => tr("Escreva aqui o que o agente precisa saber."),
    };
    if let Layout::Files { toml: true, .. } = place.layout {
        let codex = place.agents.contains(&AgentKind::Codex);
        let text = |value: &str| toml::Value::from(value).to_string();
        let mut out = String::new();
        if codex {
            out.push_str(&format!("name = {}\n", text(name)));
        }
        out.push_str(&format!("description = {}\n", text(description)));
        let key = if codex {
            "developer_instructions"
        } else {
            "prompt"
        };
        out.push_str(&format!("{key} = \"\"\"\n{body}\n\"\"\"\n"));
        return out;
    }
    if place.kind == Kind::Instructions {
        return format!("{body}\n");
    }
    // Um texto JSON também é um texto YAML entre aspas: dois-pontos, aspas e # não quebram nada.
    let quoted = serde_json::Value::from(description).to_string();
    let mut out = "---\n".to_string();
    if place.kind != Kind::Command {
        out.push_str(&format!("name: {name}\n"));
    }
    out.push_str(&format!("description: {quoted}\n---\n\n{body}\n"));
    out
}

/// Apaga o item. `trash` move um caminho para a lixeira do sistema. De um atalho sai só o
/// atalho: o que ele aponta pode ser de outro projeto.
pub fn remove(item: &Item, trash: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let Some(root) = &item.root else {
        return Err(tr("Este item mora dentro de um arquivo de configuração.").to_string());
    };
    let meta = root
        .symlink_metadata()
        .map_err(|_| tr("Este item já não está mais no disco.").to_string())?;
    if !meta.file_type().is_symlink() {
        return trash(root);
    }
    // No Windows, o atalho para uma pasta sai com `remove_dir`, que não entra nela.
    let removed = std::fs::remove_file(root);
    #[cfg(windows)]
    let removed = removed.or_else(|_| std::fs::remove_dir(root));
    removed.map_err(|err| {
        trf(
            "Não foi possível apagar {path}: {err}",
            &[("path", &root.display()), ("err", &err)],
        )
    })
}

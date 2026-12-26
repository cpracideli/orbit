use super::*;
use std::cell::RefCell;
use std::fs;

struct Lab {
    base: PathBuf,
    homes: Homes,
    project: PathBuf,
    unsaved: Vec<PathBuf>,
    trashed: RefCell<Vec<PathBuf>>,
}

impl Lab {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!("orbit-rlib-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(base.join("casa/loja/.git")).unwrap();
        let base = dunce::canonicalize(base).unwrap();
        Self {
            homes: Homes::under(&base.join("casa")),
            project: base.join("casa/loja"),
            base,
            unsaved: Vec::new(),
            trashed: RefCell::default(),
        }
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.base.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn ask(&self, message: RemoteMessage) -> Vec<RemoteMessage> {
        let trash = |path: &Path| {
            self.trashed.borrow_mut().push(path.to_path_buf());
            if path.is_dir() {
                fs::remove_dir_all(path).map_err(|e| e.to_string())
            } else {
                fs::remove_file(path).map_err(|e| e.to_string())
            }
        };
        answer(
            message,
            &Access {
                cwd: &self.project,
                homes: &self.homes,
                unsaved: &self.unsaved,
                trash: &trash,
            },
        )
    }

    fn list(&self) -> (Vec<RemoteLibraryItem>, Vec<RemoteLibraryPlace>) {
        let mut replies = self.ask(RemoteMessage::ListLibrary {
            workspace_id: "w".into(),
        });
        let Some(RemoteMessage::Library { items, places, .. }) = replies.pop() else {
            panic!("expected Library");
        };
        (items, places)
    }

    fn item(&self, name: &str) -> RemoteLibraryItem {
        let (items, _) = self.list();
        let found = items.iter().find(|item| item.name == name).cloned();
        found.unwrap_or_else(|| panic!("no {name} in {items:?}"))
    }

    fn place(&self, kind: &str, scope: &str, agent: &str) -> String {
        let (_, places) = self.list();
        let found = places.iter().find(|p| {
            p.kind == kind && p.scope == scope && !p.single && p.agents.iter().any(|a| a == agent)
        });
        found.unwrap().id.clone()
    }

    fn read(&self, id: &str, file: Option<&str>) -> Result<(String, String), String> {
        let replies = self.ask(RemoteMessage::ReadLibraryItem {
            workspace_id: "w".into(),
            id: id.into(),
            file: file.map(Into::into),
        });
        match &replies[0] {
            RemoteMessage::LibraryText {
                content, revision, ..
            } => Ok((content.clone(), revision.clone())),
            other => Err(error(other)),
        }
    }

    fn save(&self, id: &str, file: Option<&str>, text: &str, revision: &str) -> String {
        let replies = self.ask(RemoteMessage::SaveLibraryItem {
            workspace_id: "w".into(),
            id: id.into(),
            file: file.map(Into::into),
            content: text.into(),
            revision: revision.into(),
        });
        assert!(matches!(
            replies.last(),
            Some(RemoteMessage::Library { .. })
        ));
        error(&replies[0])
    }

    fn create(&self, place: &str, name: &str, description: &str) -> (Option<String>, String) {
        let replies = self.ask(RemoteMessage::CreateLibraryItem {
            workspace_id: "w".into(),
            place: place.into(),
            name: name.into(),
            description: description.into(),
        });
        let RemoteMessage::LibraryDone { id, .. } = &replies[0] else {
            panic!("expected LibraryDone");
        };
        (id.clone(), error(&replies[0]))
    }

    fn delete(&self, id: &str) -> String {
        let replies = self.ask(RemoteMessage::DeleteLibraryItem {
            workspace_id: "w".into(),
            id: id.into(),
        });
        error(&replies[0])
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn error(message: &RemoteMessage) -> String {
    match message {
        RemoteMessage::LibraryDone { error, .. } => error.clone().unwrap_or_default(),
        other => panic!("expected LibraryDone, got {other:?}"),
    }
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: Faz algo\n---\ncorpo\n")
}

#[test]
fn a_phone_sees_both_levels_and_never_a_secret() {
    let lab = Lab::new("lista");
    lab.write("casa/loja/.claude/skills/deploy/SKILL.md", &skill("deploy"));
    lab.write("casa/loja/.claude/skills/deploy/scripts/a.py", "print(1)\n");
    lab.write("casa/.claude/agents/revisor.md", &skill("revisor"));
    lab.write(
        "casa/loja/.mcp.json",
        r#"{"mcpServers":{"banco":{"command":"npx","args":["--token","SEGREDO"],"env":{"SENHA":"SEGREDO"}}}}"#,
    );
    let deploy = lab.item("deploy");
    assert_eq!(
        (deploy.kind.as_str(), deploy.scope.as_str()),
        ("skill", "project")
    );
    assert_eq!(deploy.path, ".claude/skills/deploy");
    assert_eq!(deploy.files, ["scripts/a.py"]);
    assert!(deploy.opens && deploy.deletes && !deploy.outside);
    assert_eq!(lab.item("revisor").path, "~/.claude/agents/revisor.md");
    let (items, places) = lab.list();
    let server = items.iter().find(|item| item.kind == "mcp").unwrap();
    assert!(!server.opens && !server.deletes);
    assert_eq!(
        lab.read(&server.id, None),
        Err(errors::GONE.into()),
        "settings files can't be read from a phone"
    );
    assert_eq!(lab.delete(&server.id), errors::GONE);
    let sent = serde_json::to_string(&(items, places)).unwrap();
    assert!(!sent.contains("SEGREDO"), "{sent}");
    assert!(
        !sent.contains(&lab.base.display().to_string()),
        "no whole path of the computer: {sent}"
    );
}

#[test]
fn what_a_phone_creates_opens_and_never_replaces() {
    let lab = Lab::new("criar");
    let place = lab.place("skill", "user", "claude");
    assert_eq!(lab.create(&place, "Revisar PR", "").1, errors::DESCRIPTION);
    assert_eq!(lab.create(&place, "../../x", "").1, errors::DESCRIPTION);
    assert_eq!(lab.create(&place, "con", "x").1, errors::NAME);
    assert_eq!(lab.create("outro", "a", "x").1, errors::GONE);
    let (id, failed) = lab.create(&place, "Revisar PR", "Lê o \"diff\"");
    assert_eq!(failed, "");
    let file = lab.base.join("casa/.claude/skills/revisar-pr/SKILL.md");
    assert!(file.is_file());
    let (text, _) = lab.read(&id.unwrap(), None).unwrap();
    assert!(text.starts_with("---\nname: revisar-pr\n"), "{text}");
    let before = fs::read_to_string(&file).unwrap();
    assert_eq!(lab.create(&place, "revisar pr", "outra").1, errors::EXISTS);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    // Uma pasta com arquivos de alguém, sem SKILL.md.
    lab.write("casa/.claude/skills/minha/nota.txt", "x");
    assert_eq!(lab.create(&place, "minha", "x").1, errors::EXISTS);
    // O nome vira só letras, números e hífens: não há como subir de pasta.
    let (id, _) = lab.create(&place, "../../fora", "x");
    assert!(id.is_some());
    assert!(lab.base.join("casa/.claude/skills/fora/SKILL.md").is_file());
}

#[test]
fn a_file_with_a_fixed_name_is_offered_once() {
    let lab = Lab::new("fixo");
    let single = |lab: &Lab| {
        let (_, places) = lab.list();
        let found = places.iter().find(|p| p.single && p.path == "CLAUDE.md");
        found.map(|p| p.id.clone())
    };
    let place = single(&lab).unwrap();
    let (id, failed) = lab.create(&place, "", "");
    assert_eq!((id.is_some(), failed.as_str()), (true, ""));
    assert!(lab.project.join("CLAUDE.md").is_file());
    assert_eq!(single(&lab), None);
    assert_eq!(lab.create(&place, "", "").1, errors::EXISTS);
}

#[test]
fn saving_keeps_the_file_as_it_is_around_the_change() {
    let lab = Lab::new("salvar");
    let raw = "\u{feff}---\r\nname: t\r\ndescription: x\r\nnovo: {a: 1}\r\n---\r\num\r\ndois\n";
    let file = lab.write("casa/.claude/skills/t/SKILL.md", raw);
    let id = lab.item("t").id;
    let (text, revision) = lab.read(&id, None).unwrap();
    assert!(!text.contains('\r') && text.starts_with("---\n"));
    assert_eq!(lab.save(&id, None, &text, "velha"), "", "nothing to write");
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    let edited = text.replace("um\n", "um\nmeio\n");
    assert_eq!(lab.save(&id, None, &edited, &revision), "");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace("um\r\n", "um\r\nmeio\r\n")
    );
    // O mesmo pedido de novo, depois de uma queda, não é um erro.
    assert_eq!(lab.save(&id, None, &edited, &revision), "");
}

#[test]
fn a_file_that_changed_after_it_was_read_is_not_replaced() {
    let lab = Lab::new("mudou");
    let file = lab.write("casa/loja/.claude/skills/a/SKILL.md", &skill("a"));
    let id = lab.item("a").id;
    let (text, revision) = lab.read(&id, None).unwrap();
    fs::write(&file, text.replace("corpo", "de um agente")).unwrap();
    let mine = text.replace("corpo", "meu");
    assert_eq!(lab.save(&id, None, &mine, &revision), errors::CHANGED);
    assert_eq!(lab.save(&id, None, &mine, ""), errors::SIZE);
    assert!(fs::read_to_string(&file).unwrap().contains("de um agente"));
}

#[test]
fn a_file_open_with_unsaved_changes_is_left_alone() {
    let mut lab = Lab::new("aberto");
    let file = lab.write("casa/loja/.claude/skills/a/SKILL.md", &skill("a"));
    let id = lab.item("a").id;
    let (text, revision) = lab.read(&id, None).unwrap();
    lab.unsaved.push(file);
    assert_eq!(lab.save(&id, None, "outro\n", &revision), errors::UNSAVED);
    assert_eq!(lab.delete(&id), errors::UNSAVED);
    assert_eq!(lab.read(&id, None).unwrap().0, text);
}

#[test]
fn deleting_goes_to_the_trash_and_only_once() {
    let lab = Lab::new("apagar");
    let file = lab.write("casa/loja/.claude/skills/a/SKILL.md", &skill("a"));
    let id = lab.item("a").id;
    assert_eq!(lab.delete("0000"), errors::GONE);
    assert_eq!(lab.delete(&id), "");
    assert_eq!(*lab.trashed.borrow(), [file.parent().unwrap()]);
    assert_eq!(lab.delete(&id), errors::GONE);
    assert_eq!(lab.trashed.borrow().len(), 1);
}

#[test]
fn only_text_that_survives_the_round_trip_is_edited() {
    let lab = Lab::new("texto");
    lab.write("casa/loja/.claude/skills/a/SKILL.md", &skill("a"));
    lab.write("casa/loja/.claude/skills/a/mac.txt", "um\rdois");
    lab.write(
        "casa/loja/.claude/skills/a/grande.txt",
        &"x".repeat(200_000),
    );
    fs::write(
        lab.project.join(".claude/skills/a/foto.png"),
        [0x89, 0x50, 0, 0xff],
    )
    .unwrap();
    let id = lab.item("a").id;
    let binary = Err(errors::BINARY.to_string());
    assert_eq!(lab.read(&id, Some("foto.png")), binary);
    assert_eq!(lab.read(&id, Some("mac.txt")), binary);
    let (text, revision) = lab.read(&id, Some("grande.txt")).unwrap();
    assert!(text.len() < 200_000 && revision.is_empty());
    let size = lab.save(&id, Some("grande.txt"), &text, &revision);
    assert_eq!(size, errors::SIZE);
    for file in ["../a/SKILL.md", "/etc/passwd", "nada.txt", ""] {
        assert_eq!(lab.read(&id, Some(file)), Err(errors::GONE.into()));
    }
}

#[test]
fn a_long_list_still_fits_a_message() {
    let lab = Lab::new("longa");
    let long = "palavra ".repeat(60);
    for n in 0..600 {
        let text = format!("---\nname: s{n}\ndescription: {long}\n---\n");
        lab.write(&format!("casa/.claude/agents/s{n}.md"), &text);
    }
    let mut replies = lab.ask(RemoteMessage::ListLibrary {
        workspace_id: "w".into(),
    });
    let reply = crate::remote::fit_remote_message(replies.pop().unwrap());
    let RemoteMessage::Library {
        items, truncated, ..
    } = reply
    else {
        panic!("too large");
    };
    assert!(truncated && items.len() > 100);
}

#[test]
fn line_ends_follow_the_lines_around() {
    assert_eq!(keep_line_ends("a\r\nb\r\n", "a\nx\nb\n"), "a\r\nx\r\nb\r\n");
    assert_eq!(
        keep_line_ends("a\r\nb\nc\n", "a\nb\nc\nd\n"),
        "a\r\nb\nc\nd\n"
    );
    assert_eq!(keep_line_ends("a\r\nb", "a\nb\n"), "a\r\nb\n");
    assert_eq!(keep_line_ends("", "a\nb"), "a\nb");
    assert_eq!(keep_line_ends("a\r\na\r\n", "a\n"), "a\r\n");
    assert_eq!(keep_line_ends("a\n", ""), "");
}

#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn nothing_outside_the_project_is_read_or_changed_through_a_link() {
        let lab = Lab::new("fora");
        let secret = lab.write("casa/.ssh/chave", "SEGREDO\n");
        let far = lab.write(
            "longe/SKILL.md",
            &skill("SEGREDO").replace("Faz algo", "SEGREDO"),
        );
        fs::create_dir_all(lab.project.join(".claude/skills")).unwrap();
        symlink(&secret, lab.project.join("CLAUDE.md")).unwrap();
        symlink(lab.base.join("longe"), lab.project.join(".claude/skills/x")).unwrap();
        symlink(lab.base.join("longe"), lab.project.join(".agents")).unwrap();
        let (items, _) = lab.list();
        let sent = serde_json::to_string(&items).unwrap();
        assert!(!sent.contains("SEGREDO"), "{sent}");
        for name in ["CLAUDE.md", "x"] {
            let item = lab.item(name);
            assert!(item.outside && !item.opens && item.deletes, "{item:?}");
            assert_eq!(lab.read(&item.id, None), Err(errors::OUTSIDE.into()));
            assert_eq!(lab.save(&item.id, None, "x", "y"), errors::OUTSIDE);
        }
        // A pasta inteira é um atalho para fora: nada novo entra nela.
        let place = lab.place("skill", "project", "codex");
        assert_eq!(lab.create(&place, "nova", "x").1, errors::OUTSIDE);
        assert!(!lab.base.join("longe/skills").exists());
        // De um atalho sai só o atalho.
        assert_eq!(lab.delete(&lab.item("x").id), "");
        assert!(far.is_file() && lab.trashed.borrow().is_empty());
    }

    #[test]
    fn an_item_that_turned_into_a_link_is_not_the_one_confirmed() {
        let lab = Lab::new("trocado");
        let file = lab.write("casa/loja/.claude/agents/a.md", &skill("a"));
        let id = lab.item("a").id;
        fs::rename(&file, lab.project.join("b.md")).unwrap();
        symlink(lab.project.join("b.md"), &file).unwrap();
        assert_eq!(lab.delete(&id), errors::GONE);
        assert!(file.symlink_metadata().is_ok());
    }

    #[test]
    fn saving_through_a_link_keeps_the_link_and_the_permissions() {
        let lab = Lab::new("modo");
        let real = lab.write("casa/guardadas/s/SKILL.md", &skill("s"));
        let script = lab.write("casa/guardadas/s/roda.sh", "echo 1\n");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o750)).unwrap();
        fs::create_dir_all(lab.homes.claude.join("skills")).unwrap();
        let link = lab.homes.claude.join("skills/s");
        symlink(real.parent().unwrap(), &link).unwrap();
        let id = lab.item("s").id;
        let (_, revision) = lab.read(&id, Some("roda.sh")).unwrap();
        assert_eq!(lab.save(&id, Some("roda.sh"), "echo 2\n", &revision), "");
        assert_eq!(fs::read_to_string(&script).unwrap(), "echo 2\n");
        let mode = script.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750);
        assert!(link.symlink_metadata().unwrap().is_symlink());
        fs::set_permissions(&script, fs::Permissions::from_mode(0o440)).unwrap();
        let (_, revision) = lab.read(&id, Some("roda.sh")).unwrap();
        let refused = lab.save(&id, Some("roda.sh"), "echo 3\n", &revision);
        assert_eq!(refused, errors::DISK);
    }
}

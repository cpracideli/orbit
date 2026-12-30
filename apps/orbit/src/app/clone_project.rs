//! The "Clone repository" dialog ([`crate::clone_panel`]) tied to the projects of Orbit.

use crate::clone_panel::{self, Msg, Outcome};

use super::*;

impl OrbitApp {
    pub(super) fn open_clone_panel(&mut self) -> Task<Message> {
        if self.palette.is_open() {
            self.palette.close();
        }
        self.new_workspace_form_open = false;
        let projects = self
            .workspaces
            .iter()
            .map(|w| (w.id, w.name.clone(), w.cwd.clone()))
            .collect();
        let org = self
            .active_workspace()
            .map(|ws| self.effective_azure(ws).org)
            .unwrap_or_default();
        let parent = self.projects_folder();
        let task = self.clone_panel.open(&parent, &org, projects);
        self.sync_terminal_focus();
        task.map(Message::Clone)
    }

    /// Where the project on screen lives, so a new one lands beside it. The home folder itself is
    /// a place for projects, never one of them.
    fn projects_folder(&self) -> PathBuf {
        let home = expand_tilde_path("~");
        match self.active_workspace().map(|w| w.cwd.as_path()) {
            Some(cwd) if cwd != home => match cwd.parent() {
                Some(parent) if parent.parent().is_some() => parent.to_path_buf(),
                _ => home,
            },
            _ => home,
        }
    }

    pub(super) fn handle_clone(&mut self, msg: Msg) -> Task<Message> {
        let (outcome, task) = self.clone_panel.update(msg);
        let task = task.map(Message::Clone);
        let next = match outcome {
            Outcome::None => return task,
            Outcome::Closed => {
                self.sync_terminal_focus();
                return task;
            }
            Outcome::Browse(from) => {
                // The folder typed may not exist yet: start from the nearest one that does.
                let from = from.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf);
                Task::perform(pick_folder(tr("Onde clonar?"), from), |path| {
                    Message::Clone(Msg::Browsed(path))
                })
            }
            Outcome::Open(id) => self.update(Message::SelectWorkspace(id)),
            Outcome::Add {
                name,
                path,
                in_front,
            } => self.add_cloned_project(name, path, in_front),
            Outcome::Notice(notice) => {
                self.block_notice = Some(notice);
                Task::none()
            }
        };
        self.sync_terminal_focus();
        Task::batch([task, next])
    }

    /// Adds the folder as a project and opens it. When the person went on with something else, it
    /// only goes to the list.
    fn add_cloned_project(&mut self, name: String, path: PathBuf, in_front: bool) -> Task<Message> {
        let real = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let folder = real(&path);
        if let Some(id) = self
            .workspaces
            .iter()
            .find(|w| real(&w.cwd) == folder)
            .map(|w| w.id)
        {
            return self.update(Message::SelectWorkspace(id));
        }
        let shown = self.active_workspace;
        self.add_workspace_with(name.clone(), path);
        let on_screen = if in_front {
            self.block_notice = Some(trf(
                "{name} foi clonado e já está no Orbit.",
                &[("name", &name)],
            ));
            self.active_workspace
        } else {
            self.block_notice = Some(trf(
                "{name} foi clonado e está na lista de projetos.",
                &[("name", &name)],
            ));
            shown
        };
        self.update(Message::SelectWorkspace(on_screen))
    }

    pub(super) fn view_clone_dialog<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let card = self
            .clone_panel
            .view(self.active_tokens, self.command_room())
            .map(Message::Clone);
        self.modal(
            base,
            mouse_area(card).on_press(Message::Clone(Msg::Noop)),
            Message::Clone(Msg::Leave),
            self.command_top(),
        )
    }

    /// The clone that goes on with the dialog closed, at the foot of the project list. A click
    /// brings the dialog back.
    pub(super) fn view_clone_row(&self) -> Option<Element<'_, Message>> {
        let tokens = self.active_tokens;
        let (name, percent) = self.clone_panel.running()?;
        let line = row![
            icons::icon(Icon::GitBranch, 14.0, tokens.accent),
            ui_text(trf("Clonando {name}", &[("name", &name)]), tokens)
                .size(theme::type_scale::BODY)
                .color(tokens.text_secondary)
                .wrapping(Wrapping::None)
                .width(Length::Fill),
            ui_text(format!("{percent}%"), tokens)
                .size(theme::type_scale::LABEL)
                .color(tokens.text_muted),
        ]
        .spacing(theme::space::SM)
        .align_y(Alignment::Center);
        Some(ui::list_row(line, false, Some(Message::OpenClone), tokens))
    }

    /// The other way to have a project, below the form that adds a folder.
    pub(super) fn clone_link(&self) -> Element<'_, Message> {
        let tokens = self.active_tokens;
        button(
            row![
                icons::icon(Icon::GitBranch, 13.0, tokens.text_secondary),
                ui_text(tr("Clonar do Git ou Azure DevOps"), tokens)
                    .size(theme::type_scale::LABEL)
                    .wrapping(Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 8])
        .style(theme::secondary_button)
        .on_press(Message::OpenClone)
        .into()
    }
}

/// Keys of the step that picks the repository, where `Tab` changes the account.
pub(super) fn listen_repo_step(
    event: Event,
    status: event::Status,
    window: window::Id,
) -> Option<Message> {
    if let Some(msg) = window_event_message(&event, window) {
        return Some(msg);
    }
    if crate::keyboard_focus::focus_move_for_event(&event, status).is_some() {
        return Some(Message::Clone(Msg::NextProvider));
    }
    clone_panel::key_msg(&event, status).map(Message::Clone)
}

/// Keys of the other steps, where `Tab` goes through the fields.
pub(super) fn listen_place_step(
    event: Event,
    status: event::Status,
    window: window::Id,
) -> Option<Message> {
    if let Some(msg) = window_event_message(&event, window) {
        return Some(msg);
    }
    if let Some(direction) = crate::keyboard_focus::focus_move_for_event(&event, status) {
        return Some(Message::FocusMove(direction));
    }
    clone_panel::key_msg(&event, status).map(Message::Clone)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The app with one project more, and a folder that was just cloned. The folder comes last,
    /// because dropping the app still writes its state there.
    fn fixture() -> (OrbitApp, PathBuf, TempDir) {
        let dir =
            TempDir(std::env::temp_dir().join(format!("orbit-clone-{}", uuid::Uuid::new_v4())));
        let (mut app, _startup) = OrbitApp::with_storage(OrbitStorage::new(dir.0.join("config")));
        for name in ["projetos/api", "projetos/loja"] {
            std::fs::create_dir_all(dir.0.join(name)).unwrap();
        }
        let api = Workspace::new("api", dir.0.join("projetos/api"));
        app.active_workspace = api.id;
        app.workspaces.push(api);
        let cloned = dir.0.join("projetos/loja");
        (app, cloned, dir)
    }

    #[test]
    fn a_new_clone_goes_beside_the_project_on_screen() {
        let (mut app, _, dir) = fixture();
        assert_eq!(app.projects_folder(), dir.0.join("projetos"));
        let _ = app.update(Message::OpenClone);
        assert!(app.clone_panel.is_open());
        app.workspaces.last_mut().unwrap().cwd = expand_tilde_path("~");
        assert_eq!(app.projects_folder(), expand_tilde_path("~"));
    }

    #[test]
    fn the_cloned_folder_becomes_the_project_on_screen() {
        let (mut app, cloned, _dir) = fixture();
        let before = app.workspaces.len();
        let _ = app.add_cloned_project("loja".into(), cloned.clone(), true);
        assert_eq!(app.workspaces.len(), before + 1);
        let on_screen = app.active_workspace().unwrap();
        assert_eq!((on_screen.name.as_str(), &on_screen.cwd), ("loja", &cloned));
        assert_eq!(on_screen.sessions.len(), 1);
        // A second time it is the same project.
        let _ = app.add_cloned_project("loja".into(), cloned, true);
        assert_eq!(app.workspaces.len(), before + 1);
    }

    #[test]
    fn a_clone_in_the_background_does_not_take_the_screen() {
        let (mut app, cloned, _dir) = fixture();
        let shown = app.active_workspace;
        let _ = app.add_cloned_project("loja".into(), cloned, false);
        assert_eq!(app.active_workspace, shown);
        assert!(app.workspaces.iter().any(|w| w.name == "loja"));
        assert!(app.block_notice.is_some());
    }
}

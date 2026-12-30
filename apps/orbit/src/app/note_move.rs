//! Notes and folders moved by dragging them in the list of the vault.

use orbit_core::project_config::{self, ProjectEdit};
use orbit_core::vault_move::{LinksFixed, VaultMove};
use orbit_core::{VaultApproval, VaultIndex, VaultLink, VaultName};

use super::note_stage::Msg;
use super::*;
use crate::git_panel::run_blocking;
use crate::tree_drag::{self, Outcome};

pub(super) const TREE_ID: &str = "orbit-notes-tree";

/// What the background did after a move.
#[derive(Debug, Clone)]
pub struct Finished {
    /// Start of the notice, already on screen.
    notice: String,
    number: u64,
    index: VaultIndex,
    changed: usize,
    failed: usize,
    projects: Vec<Repointed>,
}

/// Links that changed in the `.orbit/project.toml` of a project.
#[derive(Debug, Clone)]
struct Repointed {
    id: WorkspaceId,
    root: PathBuf,
    links: Vec<(VaultLink, VaultLink)>,
}

/// The row of the tree, for what drags it.
pub(super) fn place(row: &orbit_core::VaultTreeRow, vaults: &[PathBuf]) -> tree_drag::Row {
    tree_drag::Row {
        path: row.path.clone(),
        name: if row.title.is_empty() {
            row.name.clone()
        } else {
            row.title.clone()
        },
        vault: vaults.get(row.vault_index).cloned().unwrap_or_default(),
        depth: row.depth,
        kind: match row.kind {
            VaultTreeKind::VaultRoot => tree_drag::Kind::Vault,
            VaultTreeKind::Folder => tree_drag::Kind::Folder {
                open: row.is_expanded,
            },
            VaultTreeKind::Note => tree_drag::Kind::Note,
        },
    }
}

/// Write in the project file where the linked items are now. Only the links that changed.
fn repoint(id: WorkspaceId, folder: &Path, change: &VaultMove) -> Option<Repointed> {
    let file = project_config::load(folder);
    if !file.exists || !file.accepts_edits() {
        return None;
    }
    let mut links = Vec::new();
    for from in &file.config.vault_links {
        let Some(to) = from.after_move(change) else {
            continue;
        };
        let edit = ProjectEdit::RepointVaultLink {
            from: from.clone(),
            to: to.clone(),
        };
        if project_config::edit(&file.root, &edit).is_ok() {
            links.push((from.clone(), to));
        }
    }
    (!links.is_empty()).then_some(Repointed {
        id,
        root: file.root,
        links,
    })
}

impl OrbitApp {
    pub(super) fn handle_note_tree(&mut self, outcome: Outcome) -> Task<Message> {
        match outcome {
            Outcome::Drop { item, folder } => self.move_note_item(&item, &folder),
            Outcome::Open(folder) => {
                self.notes.toggle_folder(folder);
                Task::none()
            }
            Outcome::ScrollBy(y) => scrollable::scroll_by(
                scrollable::Id::new(TREE_ID),
                scrollable::AbsoluteOffset { x: 0.0, y },
            ),
        }
    }

    fn move_note_item(&mut self, item: &Path, folder: &Path) -> Task<Message> {
        let (change, fixer) = match self.notes.move_item(item, folder) {
            Ok(Some(moved)) => moved,
            Ok(None) => return Task::none(),
            Err(err) => {
                self.block_notice = Some(err);
                return Task::none();
            }
        };
        // Whatever knows the item by its path goes along.
        self.follow_renamed_files(&change.source(), &change.target());
        self.explorer.refresh();
        let template = self.config.notes_template.as_deref();
        if let Some(moved) = template.and_then(|path| change.moved_path(path)) {
            self.config.notes_template = Some(moved);
            self.persist_config();
        }
        let projects = self.repoint_local_links(&change);
        self.persist_state();

        let name = |path: &Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let notice = trf(
            "{name} agora está em {folder}",
            &[
                ("name", &name(item).trim_end_matches(".md")),
                ("folder", &name(folder)),
            ],
        );
        // Over the window: a line in the list would push the rows from under the pointer.
        self.block_notice = Some(notice.clone());

        let (working, end) = std::sync::mpsc::channel::<()>();
        let number = self.notes.start_fixing_links(end);
        let open = self.notes.active_note_path().map(Path::to_path_buf);
        let vaults = self.config.vaults.clone();
        Task::perform(
            run_blocking(move || {
                let LinksFixed { changed, failed } = fixer.apply(open.as_deref());
                let projects = projects
                    .into_iter()
                    .filter_map(|(id, folder)| repoint(id, &folder, &change))
                    .collect();
                // Closing the app waits up to here.
                drop(working);
                Box::new(Finished {
                    notice,
                    number,
                    index: VaultIndex::scan(&vaults),
                    changed: changed.len(),
                    failed: failed.len(),
                    projects,
                })
            }),
            |finished| Message::Note(Msg::Moved(finished)),
        )
    }

    /// Links of the projects kept on this computer. Returns the projects whose file may have
    /// links to this vault too.
    fn repoint_local_links(&mut self, change: &VaultMove) -> Vec<(WorkspaceId, PathBuf)> {
        let Some(name) = VaultName::of(&change.vault) else {
            return Vec::new();
        };
        let same_name = self
            .config
            .vaults
            .iter()
            .filter(|vault| VaultName::of(vault).as_ref() == Some(&name))
            .count();
        let mut projects = Vec::new();
        for ws in &mut self.workspaces {
            // Two vaults with one name: the links are of the one chosen for this project.
            let chosen = ws.vault_choices.get(name.as_str());
            let is_this = match chosen {
                Some(chosen) => orbit_core::vault_paths_equal(
                    &dunce::canonicalize(chosen).unwrap_or_else(|_| chosen.clone()),
                    &change.vault,
                ),
                None => same_name == 1,
            };
            if !is_this {
                continue;
            }
            for link in &mut ws.local_vault_links {
                if let Some(moved) = link.after_move(change) {
                    *link = moved;
                }
            }
            projects.push((ws.id, ws.cwd.clone()));
        }
        projects
    }

    pub(super) fn finish_note_move(&mut self, finished: Option<Box<Finished>>) {
        let Some(finished) = finished else {
            // The background work did not even start.
            self.notes.rescan(&self.config.vaults);
            self.notes.finish_scan(0, None);
            self.block_notice = Some(tr("Os links entre as notas não foram ajustados").to_string());
            return;
        };
        let Finished {
            mut notice,
            number,
            index,
            changed,
            failed,
            projects,
        } = *finished;
        self.notes.finish_scan(number, Some(index));
        for project in &projects {
            // Approved before the move, approved after it: it is the same item.
            if let Some(ws) = self.workspaces.iter_mut().find(|ws| ws.id == project.id) {
                for approval in &mut ws.approved_vault_links {
                    let moved = project.links.iter().find(|(from, _)| {
                        *approval == VaultApproval::new(&project.root, from.clone())
                    });
                    if let Some((_, to)) = moved {
                        *approval = VaultApproval::new(&project.root, to.clone());
                    }
                }
            }
            if self.project_files.contains_key(&project.id) {
                self.queue_workspace_links_load(project.id);
            }
        }
        self.refresh_vault_state();
        self.persist_state();
        self.vault_jobs.forget_contexts();
        self.queue_vault_context(self.active_workspace);

        if changed > 0 {
            notice.push_str(&trf(
                "; links ajustados em {count} nota(s)",
                &[("count", &changed)],
            ));
        }
        if !projects.is_empty() {
            notice.push_str(&trf(
                "; vínculo ajustado no .orbit/project.toml de {count} projeto(s)",
                &[("count", &projects.len())],
            ));
        }
        if failed > 0 {
            notice.push_str(&trf(
                "; {count} nota(s) não puderam ser alteradas",
                &[("count", &failed)],
            ));
        }
        self.block_notice = Some(notice);
    }
}

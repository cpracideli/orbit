//! Ações rápidas que enviam contexto estruturado (diagnósticos LSP, diffs do Git ou um arquivo)
//! diretamente para o agente aberto no projeto — ou abrem um novo agente na pasta do projeto.

use orbit_core::lsp::LspSeverity;

use crate::diagnostics::ProblemItem;

use super::send_comments::{repo_root_of, same_dir};
use super::submit::PromptSource;
use super::*;

const MAX_LSP_ITEMS: usize = 60;
const MAX_GIT_FILES: usize = 50;

/// Remove escapes ANSI e caracteres de controle (exceto `\n` e `\t`) antes de colar no PTY.
pub(crate) fn sanitize_prompt_text(raw: &str) -> String {
    crate::agent_voice::strip_ansi_sequences(raw)
        .chars()
        .filter(|&ch| ch != '\r' && (ch == '\n' || ch == '\t' || !ch.is_control()))
        .collect()
}

fn sanitize_single_line(raw: &str) -> String {
    sanitize_prompt_text(raw)
        .replace(['\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Caminho apresentado ao agente: relativo à pasta do agente quando coincidir, ou absoluto caso contrário.
fn display_path_for_agent(
    rel_path: &str,
    repo_root: Option<&Path>,
    agent_dir: Option<&Path>,
) -> String {
    let clean = sanitize_single_line(&rel_path.replace('\\', "/"));
    let Some(root) = repo_root else {
        return clean;
    };
    if agent_dir.is_some_and(|dir| same_dir(dir, root)) {
        return clean;
    }
    let abs = root.join(&clean);
    if let Some(dir) = agent_dir {
        if let Ok(rel) = abs.strip_prefix(dir) {
            return sanitize_single_line(&rel.to_string_lossy().replace('\\', "/"));
        }
    }
    sanitize_single_line(&abs.to_string_lossy().replace('\\', "/"))
}

/// Monta o pedido para o agente corrigir os diagnósticos LSP do arquivo atual.
pub(crate) fn build_lsp_fix_prompt(
    rel_path: &str,
    items: &[ProblemItem],
    repo_root: Option<&Path>,
    agent_dir: Option<&Path>,
) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let path = display_path_for_agent(rel_path, repo_root, agent_dir);
    let mut lines = Vec::new();
    lines.push(trf(
        "Corrija os diagnósticos de LSP em `{path}` preservando o comportamento esperado e valide com os checks/testes do projeto:",
        &[("path", &path)],
    ));
    lines.push(String::new());
    for (idx, item) in items.iter().take(MAX_LSP_ITEMS).enumerate() {
        let sev = match item.severity {
            LspSeverity::Error => tr("Erro"),
            LspSeverity::Warning => tr("Aviso"),
            LspSeverity::Information => tr("Informação"),
            LspSeverity::Hint => tr("Dica"),
        };
        let msg = sanitize_single_line(&item.message);
        lines.push(format!(
            "{}. {}:{} [{}] {}",
            idx + 1,
            item.line + 1,
            item.col + 1,
            sev,
            msg
        ));
    }
    if items.len() > MAX_LSP_ITEMS {
        let omitted = items.len() - MAX_LSP_ITEMS;
        lines.push(trf(
            "... e mais {n} diagnósticos no mesmo arquivo.",
            &[("n", &omitted)],
        ));
    }
    Some(sanitize_prompt_text(&lines.join("\n")))
}

/// Monta o pedido de revisão de código para as mudanças do escopo Git atual.
pub(crate) fn build_git_review_prompt(
    scope_label: &str,
    files: &[String],
    repo_root: &Path,
    agent_dir: Option<&Path>,
) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let scope = sanitize_single_line(scope_label);
    let mut lines = Vec::new();
    lines.push(trf(
        "Revise as mudanças Git no escopo \"{scope}\". Foque em bugs reais, regressões, segurança e edge cases, apontando arquivo e linha:",
        &[("scope", &scope)],
    ));
    lines.push(String::new());
    for file in files.iter().take(MAX_GIT_FILES) {
        let display = display_path_for_agent(file, Some(repo_root), agent_dir);
        lines.push(format!("- {display}"));
    }
    if files.len() > MAX_GIT_FILES {
        let omitted = files.len() - MAX_GIT_FILES;
        lines.push(trf("... e mais {n} arquivos.", &[("n", &omitted)]));
    }
    Some(sanitize_prompt_text(&lines.join("\n")))
}

/// Monta o pedido de geração de testes cobrindo as mudanças do escopo Git atual.
pub(crate) fn build_git_tests_prompt(
    scope_label: &str,
    files: &[String],
    repo_root: &Path,
    agent_dir: Option<&Path>,
) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let scope = sanitize_single_line(scope_label);
    let mut lines = Vec::new();
    lines.push(trf(
        "Gere testes automatizados cobrindo o diff Git no escopo \"{scope}\", seguindo os padrões de teste existentes no projeto e executando-os ao final:",
        &[("scope", &scope)],
    ));
    lines.push(String::new());
    for file in files.iter().take(MAX_GIT_FILES) {
        let display = display_path_for_agent(file, Some(repo_root), agent_dir);
        lines.push(format!("- {display}"));
    }
    if files.len() > MAX_GIT_FILES {
        let omitted = files.len() - MAX_GIT_FILES;
        lines.push(trf("... e mais {n} arquivos.", &[("n", &omitted)]));
    }
    Some(sanitize_prompt_text(&lines.join("\n")))
}

/// Monta o pedido de revisão de um único arquivo.
pub(crate) fn build_file_review_prompt(
    rel_path: &str,
    repo_root: Option<&Path>,
    agent_dir: Option<&Path>,
) -> String {
    let path = display_path_for_agent(rel_path, repo_root, agent_dir);
    sanitize_prompt_text(&trf(
        "Revise o arquivo `{path}` focando em bugs, segurança, edge cases e clareza, citando as linhas relevantes.",
        &[("path", &path)],
    ))
}

/// Monta o pedido de geração de testes para um único arquivo.
pub(crate) fn build_file_tests_prompt(
    rel_path: &str,
    repo_root: Option<&Path>,
    agent_dir: Option<&Path>,
) -> String {
    let path = display_path_for_agent(rel_path, repo_root, agent_dir);
    sanitize_prompt_text(&trf(
        "Gere testes automatizados para o arquivo `{path}` cobrindo casos principais e edge cases, seguindo os padrões do projeto e rodando os testes ao final.",
        &[("path", &path)],
    ))
}

impl OrbitApp {
    /// Procura um agente aberto e vivo no mesmo repositório (ou mesma pasta) que `root`.
    /// Dá preferência à aba ativa se ela mesma já for um agente nesse projeto.
    fn find_project_agent_session(&self, root: &Path) -> Option<SessionId> {
        let matches_root = |cwd: &Path| {
            repo_root_of(cwd).is_some_and(|r| same_dir(&r, root)) || same_dir(cwd, root)
        };
        let is_live_agent = |sid: SessionId| {
            self.host.contains(sid)
                && self.session_ref(sid).is_some_and(|s| {
                    (s.custom_agent.is_some() || self.session_active_agent(sid).is_some())
                        && matches_root(&s.cwd)
                })
        };
        if let Some(active) = self.active_session_id().filter(|&sid| is_live_agent(sid)) {
            return Some(active);
        }
        self.workspaces
            .iter()
            .flat_map(|w| w.sessions.iter())
            .map(|s| s.id)
            .find(|&sid| is_live_agent(sid))
    }

    /// Envia um prompt construído sob medida para o agente do projeto em `root`, ou abre um novo.
    pub(super) fn send_prompt_to_project_agent(
        &mut self,
        root: &Path,
        build_prompt: impl FnOnce(Option<&Path>) -> Option<String>,
        sent_notice: &str,
    ) -> Task<Message> {
        if let Some(sid) = self.find_project_agent_session(root) {
            let label = self.session_tab_title(sid);
            if self.session_credential_prompt(sid).is_some() || self.agent_asks_choice(sid) {
                self.block_notice = Some(trf(
                    "{name} está com uma pergunta aberta. Responda a ela e tente de novo.",
                    &[("name", &label)],
                ));
                return Task::none();
            }
            let dir = self.session_ref(sid).map(|s| s.cwd.clone());
            let Some(prompt) = build_prompt(dir.as_deref()) else {
                return Task::none();
            };
            self.git.close();
            self.focus_session_anywhere(sid);
            let task = self.submit_agent_prompt(sid, &prompt, PromptSource::GitAction);
            self.block_notice = Some(format!("{sent_notice}: {label}"));
            return task;
        }

        let Some(kind) = self.first_available_agent() else {
            self.block_notice = Some(tr("Nenhum agente encontrado no PATH").to_string());
            return Task::none();
        };
        let Some(prompt) = build_prompt(Some(root)) else {
            return Task::none();
        };
        let Some(sid) = self.launch_agent_at(kind, Some(root.to_path_buf())) else {
            return Task::none();
        };
        self.git.close();
        let _ = self.submit_agent_prompt(sid, &prompt, PromptSource::GitActionLaunch);
        self.sync_terminal_focus();
        self.block_notice = Some(format!("{sent_notice}: {}", kind.tab_title()));
        Task::none()
    }

    /// Resolve o projeto (raiz Git ou pasta do workspace/arquivo) e o caminho relativo de `path`.
    fn project_root_and_relative(&self, path: &Path) -> (PathBuf, String) {
        let base_dir = path.parent().unwrap_or(path);
        let root = repo_root_of(base_dir)
            .or_else(|| self.active_workspace_root())
            .unwrap_or_else(|| base_dir.to_path_buf());
        let relative = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        (root, relative)
    }

    /// Envia os diagnósticos LSP do arquivo `file_id` para o agente corrigir.
    pub(super) fn lsp_fix_file_with_agent(&mut self, file_id: FileId) -> Task<Message> {
        let Some(doc) = self.editors.get(&file_id) else {
            self.block_notice = Some(tr("Abra um arquivo no editor primeiro").to_string());
            return Task::none();
        };
        if doc.is_virtual() {
            self.block_notice = Some(tr("O arquivo atual não está salvo em disco").to_string());
            return Task::none();
        }
        let diags = self
            .lsp_diags
            .get(&file_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let items = crate::diagnostics::problem_items(diags, &|line| {
            doc.content.line(line).map(|l| l.to_string())
        });
        if items.is_empty() {
            self.block_notice = Some(tr("Nenhum diagnóstico LSP neste arquivo").to_string());
            return Task::none();
        }
        let path = doc.path.clone();
        let is_dirty = doc.is_dirty();
        self.lsp_list_open = false;
        let (root, relative) = self.project_root_and_relative(&path);
        let notice = if is_dirty {
            tr("Diagnósticos enviados (há alterações não salvas no editor)").to_string()
        } else {
            tr("Diagnósticos enviados ao agente").to_string()
        };
        self.send_prompt_to_project_agent(
            &root,
            |agent_dir| build_lsp_fix_prompt(&relative, &items, Some(&root), agent_dir),
            &notice,
        )
    }

    /// Pede ao agente para revisar um arquivo específico.
    pub(super) fn review_file_with_agent(&mut self, path: &Path) -> Task<Message> {
        let (root, relative) = self.project_root_and_relative(path);
        let notice = tr("Revisão de arquivo enviada").to_string();
        self.send_prompt_to_project_agent(
            &root,
            |agent_dir| Some(build_file_review_prompt(&relative, Some(&root), agent_dir)),
            &notice,
        )
    }

    /// Pede ao agente para gerar testes para um arquivo específico.
    pub(super) fn generate_tests_for_file(&mut self, path: &Path) -> Task<Message> {
        let (root, relative) = self.project_root_and_relative(path);
        let notice = tr("Pedido de testes enviado").to_string();
        self.send_prompt_to_project_agent(
            &root,
            |agent_dir| Some(build_file_tests_prompt(&relative, Some(&root), agent_dir)),
            &notice,
        )
    }

    /// Pede ao agente para revisar o diff Git do escopo atual.
    pub(super) fn review_git_changes_with_agent(
        &mut self,
        root: &Path,
        scope_label: &str,
        files: &[String],
    ) -> Task<Message> {
        if files.is_empty() {
            self.block_notice = Some(tr("Nenhuma mudança Git neste escopo").to_string());
            return Task::none();
        }
        let notice = tr("Revisão Git enviada").to_string();
        self.send_prompt_to_project_agent(
            root,
            |agent_dir| build_git_review_prompt(scope_label, files, root, agent_dir),
            &notice,
        )
    }

    /// Pede ao agente para gerar testes cobrindo o diff Git do escopo atual.
    pub(super) fn generate_tests_for_git_diff(
        &mut self,
        root: &Path,
        scope_label: &str,
        files: &[String],
    ) -> Task<Message> {
        if files.is_empty() {
            self.block_notice = Some(tr("Nenhuma mudança Git neste escopo").to_string());
            return Task::none();
        }
        let notice = tr("Pedido de testes do diff enviado").to_string();
        self.send_prompt_to_project_agent(
            root,
            |agent_dir| build_git_tests_prompt(scope_label, files, root, agent_dir),
            &notice,
        )
    }

    /// Inicia uma ação Git para o agente (revisão ou geração de testes): usa o estado já lido do
    /// painel/área Git ou lê `git status` em thread de fundo sem bloquear a UI.
    pub(super) fn trigger_git_agent_action(&mut self, generate_tests: bool) -> Task<Message> {
        let ready = if self.git.is_open() {
            self.git.current_scope_summary()
        } else if self.git_tab_active() {
            self.git_view.changes_summary()
        } else {
            None
        };
        if let Some((root, scope, files)) = ready {
            return if generate_tests {
                self.generate_tests_for_git_diff(&root, &scope, &files)
            } else {
                self.review_git_changes_with_agent(&root, &scope, &files)
            };
        }
        let Some(root) = self
            .active_live_cwd()
            .or_else(|| self.active_workspace_root())
            .and_then(|cwd| repo_root_of(&cwd))
        else {
            self.block_notice = Some(tr("Nenhum repositório Git aberto").to_string());
            return Task::none();
        };
        let root_bg = root.clone();
        Task::perform(
            git_panel::run_blocking(move || {
                orbit_core::git::read_status(&root_bg).map(|status| {
                    let mut files: Vec<String> =
                        status.entries.into_iter().map(|e| e.path).collect();
                    files.sort();
                    files.dedup();
                    files
                })
            }),
            move |res| {
                let files = match res {
                    Some(Ok(files)) => Ok(files),
                    Some(Err(err)) => Err(err.to_string()),
                    None => Err(tr("o git não respondeu").to_string()),
                };
                Message::GitScopeResolvedForAgent(root.clone(), generate_tests, files)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_prompt_removes_ansi_and_control_bytes() {
        let raw = "linha 1\r\n\x1b[31merro\x1b[0m\x07\tcol\x00fim";
        let clean = sanitize_prompt_text(raw);
        assert_eq!(clean, "linha 1\nerro\tcolfim");
        assert!(!clean.contains('\x1b'));
        assert!(!clean.contains('\r'));
    }

    #[test]
    fn build_lsp_fix_prompt_formats_and_caps_items() {
        assert!(build_lsp_fix_prompt("src/lib.rs", &[], None, None).is_none());
        let mut items = Vec::new();
        for i in 0..65 {
            items.push(ProblemItem {
                severity: if i == 0 {
                    LspSeverity::Error
                } else {
                    LspSeverity::Warning
                },
                message: format!("msg {i}\x1b[31m!"),
                line: i,
                col: 3,
            });
        }
        let root = Path::new("/tmp/repo");
        let prompt = build_lsp_fix_prompt("src/lib.rs", &items, Some(root), Some(root)).unwrap();
        assert!(prompt.contains("`src/lib.rs`"));
        assert!(prompt.contains("1. 1:4 [Erro] msg 0!"));
        assert!(prompt.contains("60. 60:4 [Aviso] msg 59!"));
        assert!(!prompt.contains("61. "));
        assert!(prompt.contains("5"));
        assert!(!prompt.contains('\x1b'));
    }

    #[test]
    fn build_git_prompts_handle_empty_and_cap_files() {
        let root = Path::new("/tmp/repo");
        assert!(build_git_review_prompt("Alterações", &[], root, Some(root)).is_none());
        assert!(build_git_tests_prompt("Preparadas", &[], root, Some(root)).is_none());

        let files: Vec<String> = (0..55).map(|i| format!("src/f{i}.rs")).collect();
        let review = build_git_review_prompt("Preparadas", &files, root, Some(root)).unwrap();
        assert!(review.contains("Preparadas"));
        assert!(review.contains("- src/f0.rs"));
        assert!(review.contains("- src/f49.rs"));
        assert!(!review.contains("- src/f50.rs"));
        assert!(review.contains("5"));

        let tests = build_git_tests_prompt("Contra main", &files[..2], root, Some(root)).unwrap();
        assert!(tests.contains("Contra main"));
        assert!(tests.contains("- src/f0.rs"));
        assert!(tests.contains("- src/f1.rs"));
    }

    #[test]
    fn build_file_prompts_include_clean_path() {
        let root = Path::new("/tmp/repo");
        let r = build_file_review_prompt("src/app.rs", Some(root), Some(root));
        assert!(r.contains("`src/app.rs`"));
        let t = build_file_tests_prompt("src\\app.rs", Some(root), Some(root));
        assert!(t.contains("`src/app.rs`"));
    }
}

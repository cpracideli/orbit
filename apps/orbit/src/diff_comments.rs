//! Comentários nas linhas de um diff, para mandar de volta ao agente.
//!
//! Quem revisa clica no número de uma linha, escreve o que quer mudar e, no fim, manda todos
//! os comentários numa mensagem só para um agente aberto no projeto (ou para um novo). O
//! painel Git e a área de Git desenham os mesmos comentários: eles ficam por repositório e
//! somem quando o Orbit fecha.
//!
//! Um comentário guarda o arquivo, o lado do diff, o número e o texto da linha. Se o arquivo
//! muda depois, ele acompanha a linha pelo texto; se a linha some, continua na lista.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use iced::widget::{
    button, column, container, horizontal_space, pick_list, row, scrollable, text, text_input,
    Column, Row,
};
use iced::{Alignment, Background, Border, Color, Element, Font, Length, Theme};
use orbit_core::git::{DiffLine, DiffLineKind, FileDiff};
use orbit_core::SessionId;

use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{self, ThemeTokens};

/// Trecho da linha comentada que vai na mensagem.
const MAX_QUOTED_CHARS: usize = 240;

/// Campo em que se escreve o comentário.
pub fn input_id() -> text_input::Id {
    text_input::Id::new("orbit-diff-comment")
}

/// De que versão do arquivo é o número da linha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

/// Linha comentada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub path: String,
    /// Commit em que a linha foi vista; `None` são as alterações locais.
    pub rev: Option<String>,
    pub side: Side,
    pub line: u32,
    pub code: String,
}

impl Anchor {
    /// Linha removida vale pelo número antigo; as outras, pelo novo.
    pub fn of(path: &str, rev: Option<&str>, line: &DiffLine) -> Option<Self> {
        let (side, no) = side_and_number(line)?;
        Some(Self {
            path: path.to_string(),
            rev: rev.map(str::to_string),
            side,
            line: no,
            code: line.text.clone(),
        })
    }

    /// `src/main.rs:12`, com o que for preciso para achar a linha.
    fn place(&self) -> String {
        let at = format!("{}:{}", self.path, self.line);
        let rev = self.rev.as_deref().map(short_rev);
        match (self.side, rev) {
            (Side::New, None) => at,
            (Side::Old, None) => trf("{at} (linha removida)", &[("at", &at)]),
            (Side::New, Some(rev)) => trf("{at} (commit {rev})", &[("at", &at), ("rev", &rev)]),
            (Side::Old, Some(rev)) => trf(
                "{at} (linha removida no commit {rev})",
                &[("at", &at), ("rev", &rev)],
            ),
        }
    }
}

fn short_rev(rev: &str) -> &str {
    rev.get(..8).unwrap_or(rev)
}

fn side_and_number(line: &DiffLine) -> Option<(Side, u32)> {
    match line.kind {
        DiffLineKind::Removed => line.old_no.map(|n| (Side::Old, n)),
        DiffLineKind::Added | DiffLineKind::Context => line.new_no.map(|n| (Side::New, n)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    id: u64,
    anchor: Anchor,
    text: String,
}

/// Comentário sendo escrito.
#[derive(Debug, Clone)]
struct Draft {
    root: PathBuf,
    anchor: Anchor,
    /// Comentário que está sendo corrigido; `None` é um novo.
    editing: Option<u64>,
    text: String,
}

/// Para quem mandar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// `None` abre um agente novo.
    pub session: Option<SessionId>,
    pub label: String,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Clique no número de uma linha.
    Open(Anchor),
    Input(String),
    Save,
    Cancel,
    Edit(u64),
    Remove(u64),
    ToggleList,
    /// Primeiro clique em "Limpar": pede a confirmação.
    AskClear,
    Clear,
    Pick(Target),
    /// Tratado pelo app, que conhece os agentes.
    Send,
}

#[derive(Debug, Default)]
pub struct DiffComments {
    by_root: HashMap<PathBuf, Vec<Comment>>,
    next_id: u64,
    draft: Option<Draft>,
    list_open: bool,
    clear_armed: bool,
    targets: Vec<Target>,
    picked: Option<Target>,
}

impl DiffComments {
    fn of(&self, root: &Path) -> &[Comment] {
        self.by_root.get(root).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn count(&self, root: &Path) -> usize {
        self.of(root).len()
    }

    /// Aplica a mensagem; `true` quando o campo do comentário deve receber o foco.
    pub fn update(&mut self, root: &Path, msg: Msg) -> bool {
        if !matches!(msg, Msg::AskClear) {
            self.clear_armed = false;
        }
        match msg {
            Msg::Open(anchor) => {
                // Clicar noutra linha não joga fora o que já foi escrito.
                self.save_draft();
                self.draft = Some(Draft {
                    root: root.to_path_buf(),
                    anchor,
                    editing: None,
                    text: String::new(),
                });
                return true;
            }
            Msg::Input(value) => {
                if let Some(draft) = &mut self.draft {
                    draft.text = value;
                }
            }
            Msg::Save => self.save_draft(),
            Msg::Cancel => self.draft = None,
            Msg::Edit(id) => {
                self.save_draft();
                if let Some(comment) = self.of(root).iter().find(|c| c.id == id).cloned() {
                    self.draft = Some(Draft {
                        root: root.to_path_buf(),
                        anchor: comment.anchor,
                        editing: Some(id),
                        text: comment.text,
                    });
                    return true;
                }
            }
            Msg::Remove(id) => {
                if let Some(list) = self.by_root.get_mut(root) {
                    list.retain(|c| c.id != id);
                }
                if self.draft.as_ref().is_some_and(|d| d.editing == Some(id)) {
                    self.draft = None;
                }
            }
            Msg::ToggleList => self.list_open = !self.list_open,
            Msg::AskClear => self.clear_armed = true,
            Msg::Clear => self.clear(root),
            Msg::Pick(target) => self.picked = Some(target),
            Msg::Send => {}
        }
        false
    }

    /// Guarda o rascunho; vazio, um comentário novo é abandonado e um antigo fica como estava.
    fn save_draft(&mut self) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        let body = draft.text.trim();
        if body.is_empty() {
            return;
        }
        let list = self.by_root.entry(draft.root).or_default();
        if let Some(id) = draft.editing {
            if let Some(comment) = list.iter_mut().find(|c| c.id == id) {
                comment.text = body.to_string();
                return;
            }
        }
        self.next_id += 1;
        list.push(Comment {
            id: self.next_id,
            anchor: draft.anchor,
            text: body.to_string(),
        });
    }

    /// Apaga os comentários do repositório.
    pub fn clear(&mut self, root: &Path) {
        self.by_root.remove(root);
        self.list_open = false;
        if self.draft.as_ref().is_some_and(|d| d.root == root) {
            self.draft = None;
        }
    }

    pub fn set_targets(&mut self, targets: Vec<Target>) {
        self.targets = targets;
    }

    /// O escolhido, enquanto continua aberto; senão o primeiro da lista.
    pub fn target(&self) -> Option<&Target> {
        self.picked
            .as_ref()
            .and_then(|p| self.targets.iter().find(|t| t.session == p.session))
            .or_else(|| self.targets.first())
    }

    /// Mensagem com todos os comentários, na ordem dos arquivos e das linhas. O rascunho
    /// aberto entra junto. `agent_dir` é a pasta do agente: fora da raiz do repositório, a
    /// mensagem diz de onde partem os caminhos.
    pub fn message(&mut self, root: &Path, agent_dir: Option<&Path>) -> Option<String> {
        if self.draft.as_ref().is_some_and(|d| d.root == root) {
            self.save_draft();
        }
        let mut list: Vec<&Comment> = self.of(root).iter().collect();
        if list.is_empty() {
            return None;
        }
        sort(&mut list);
        let mut out = String::from(if list.len() == 1 {
            tr("Revisei o código e deixei um comentário. Faça o ajuste pedido:")
        } else {
            tr("Revisei o código e deixei comentários. Faça os ajustes pedidos em cada ponto:")
        });
        if agent_dir != Some(root) {
            out.push('\n');
            out.push_str(&trf(
                "Os caminhos partem de {root}.",
                &[("root", &root.display())],
            ));
        }
        for (i, comment) in list.iter().enumerate() {
            out.push_str(&format!("\n\n{}. {}", i + 1, comment.anchor.place()));
            let code = quoted(&comment.anchor.code);
            if !code.is_empty() {
                out.push_str("\n> ");
                out.push_str(&code);
            }
            out.push('\n');
            out.push_str(&comment.text);
        }
        Some(
            out.chars()
                .filter(|c| *c == '\n' || !c.is_control())
                .collect(),
        )
    }

    /// Onde cada comentário aparece neste diff.
    pub fn on_diff<'a>(
        &'a self,
        root: Option<&Path>,
        path: &'a str,
        rev: Option<&'a str>,
        diff: &FileDiff,
    ) -> OnDiff<'a> {
        let mut out = OnDiff {
            path,
            rev,
            comments: BTreeMap::new(),
            draft: None,
        };
        let Some(root) = root else {
            return out;
        };
        let here = |anchor: &Anchor| anchor.path == path && anchor.rev.as_deref() == rev;
        let editing = self.draft.as_ref().and_then(|d| d.editing);
        for comment in self.of(root) {
            if here(&comment.anchor) && editing != Some(comment.id) {
                if let Some(pos) = position(diff, &comment.anchor) {
                    out.comments.entry(pos).or_default().push(comment);
                }
            }
        }
        if let Some(draft) = &self.draft {
            if draft.root == root && here(&draft.anchor) {
                out.draft = position(diff, &draft.anchor).map(|pos| (pos, draft));
            }
        }
        out
    }

    /// Barra com o total, para quem mandar e o botão de enviar; nada sem comentários.
    pub fn view_bar<'a>(
        &'a self,
        root: Option<&Path>,
        tokens: ThemeTokens,
        mono: Font,
    ) -> Option<Element<'a, Msg>> {
        let mut list: Vec<&Comment> = self.of(root?).iter().collect();
        if list.is_empty() {
            return None;
        }
        sort(&mut list);
        let small = |label: String| text(label).size(12).font(tokens.font_regular());
        let count = if list.len() == 1 {
            tr("1 comentário").to_string()
        } else {
            trf("{n} comentários", &[("n", &list.len())])
        };
        let toggle = button(
            row![
                icons::icon(
                    if self.list_open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    12.0,
                    tokens.text_muted
                ),
                text(count)
                    .size(12)
                    .font(tokens.font_medium())
                    .color(tokens.text_primary),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([4, 6])
        .style(theme::icon_ghost_button)
        .on_press(Msg::ToggleList);
        let clear = if self.clear_armed {
            button(small(tr("Apagar todos").into()))
                .padding([4, 10])
                .style(theme::danger_button)
                .on_press(Msg::Clear)
        } else {
            button(small(tr("Limpar").into()))
                .padding([4, 10])
                .style(theme::danger_ghost_button)
                .on_press(Msg::AskClear)
        };
        let mut bar: Row<'a, Msg> = row![toggle, horizontal_space(), clear]
            .spacing(8)
            .align_y(Alignment::Center);
        let target = self.target();
        match target {
            None => {
                bar = bar.push(
                    small(tr("Nenhum agente encontrado no PATH").into()).color(tokens.text_muted),
                );
            }
            Some(only) if self.targets.len() == 1 => {
                bar = bar.push(small(only.label.clone()).color(tokens.text_secondary));
            }
            Some(current) => {
                bar = bar.push(
                    pick_list(self.targets.as_slice(), Some(current.clone()), Msg::Pick)
                        .text_size(12)
                        .padding([4, 8])
                        .style(theme::settings_pick_list)
                        .menu_style(theme::settings_pick_menu),
                );
            }
        }
        bar = bar.push(
            button(
                text(tr("Enviar ao agente"))
                    .size(12)
                    .font(tokens.font_medium()),
            )
            .padding([4, 12])
            .style(theme::primary_button)
            .on_press_maybe(target.is_some().then_some(Msg::Send)),
        );
        let mut col = Column::new().spacing(6).push(bar);
        if self.list_open {
            let mut rows = Column::new().spacing(2);
            for comment in list {
                rows = rows.push(
                    row![
                        column![
                            text(comment.anchor.place())
                                .size(11)
                                .font(mono)
                                .color(tokens.text_muted),
                            text(comment.text.clone())
                                .size(12)
                                .font(tokens.font_regular())
                                .color(tokens.text_primary),
                        ]
                        .spacing(1)
                        .width(Length::Fill),
                        remove_button(comment.id, tokens),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
            col = col.push(
                container(
                    scrollable(container(rows).padding([2, 8])).style(theme::subtle_scrollbar),
                )
                .max_height(180),
            );
        }
        Some(
            container(col)
                .width(Length::Fill)
                .padding([6, 10])
                .style(|theme: &Theme| {
                    let t = theme::tokens_from_theme(theme);
                    container::Style {
                        background: Some(Background::Color(t.bg_chrome)),
                        border: Border {
                            color: t.line,
                            width: 1.0,
                            radius: theme::radius::CONTROL.into(),
                        },
                        ..Default::default()
                    }
                })
                .into(),
        )
    }
}

fn sort(list: &mut [&Comment]) {
    list.sort_by(|a, b| {
        (&a.anchor.path, a.anchor.line, a.id).cmp(&(&b.anchor.path, b.anchor.line, b.id))
    });
}

/// Uma linha só, sem o recuo e sem passar do limite.
fn quoted(code: &str) -> String {
    let code = code.trim();
    if code.chars().count() <= MAX_QUOTED_CHARS {
        return code.to_string();
    }
    let mut cut: String = code.chars().take(MAX_QUOTED_CHARS).collect();
    cut.push('…');
    cut
}

/// Posição da linha comentada em `diff.lines`: a de mesmo número e texto, senão a de mesmo
/// texto mais perto.
fn position(diff: &FileDiff, anchor: &Anchor) -> Option<usize> {
    diff.lines
        .iter()
        .enumerate()
        .filter_map(|(pos, line)| {
            let (side, no) = side_and_number(line)?;
            (side == anchor.side && line.text == anchor.code)
                .then(|| (no.abs_diff(anchor.line), pos))
        })
        .min()
        // Uma linha em branco ou só com `}` se repete: longe demais, não é a mesma.
        .filter(|(distance, _)| *distance == 0 || anchor.code.trim().len() > 2)
        .map(|(_, pos)| pos)
}

/// Linhas do fim da tela em que uma pergunta aberta aparece.
const CHOICE_LINES: usize = 14;

/// O fim da tela do agente mostra uma escolha: uma opção numerada marcada (`❯ 1. Sim`) ou o
/// rodapé de confirmação do Claude Code. Colar um texto e apertar Enter ali responderia a ela.
pub fn screen_asks_choice(screen: &str) -> bool {
    screen
        .lines()
        .rev()
        .filter(|line| !line.trim().is_empty())
        .take(CHOICE_LINES)
        .any(|line| picked_option(line) || confirm_footer(line))
}

fn picked_option(line: &str) -> bool {
    let line = line.trim_start_matches([' ', '│', '┃', '|']);
    let Some(rest) = line.strip_prefix('❯').or_else(|| line.strip_prefix('›')) else {
        return false;
    };
    let rest = rest.trim_start();
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && rest[digits..].starts_with(". ")
}

/// `enter to confirm · esc to cancel` e variações.
fn confirm_footer(line: &str) -> bool {
    let line = line.to_lowercase();
    ["enter to confirm", "enter to select"]
        .iter()
        .any(|hint| line.contains(hint))
}

/// Comentários de um arquivo aberto, já na posição de cada um.
pub struct OnDiff<'a> {
    path: &'a str,
    rev: Option<&'a str>,
    comments: BTreeMap<usize, Vec<&'a Comment>>,
    draft: Option<(usize, &'a Draft)>,
}

impl<'a> OnDiff<'a> {
    /// Faz dos números da linha o botão que abre o comentário. Os textos vêm sem cor: `color`
    /// vale até o mouse passar por cima.
    pub fn numbers<M: Clone + 'a>(
        &self,
        numbers: impl Into<Element<'a, M>>,
        color: Color,
        line: &'a DiffLine,
        wrap: fn(Msg) -> M,
    ) -> Element<'a, M> {
        if side_and_number(line).is_none() {
            return numbers.into();
        }
        let (path, rev) = (self.path, self.rev);
        button(numbers)
            .padding(0)
            .style(number_style(color))
            .on_press_with(move || {
                wrap(match Anchor::of(path, rev, line) {
                    Some(anchor) => Msg::Open(anchor),
                    None => Msg::Cancel,
                })
            })
            .into()
    }

    /// Comentários e campo de escrita logo abaixo da linha `pos` de `diff.lines`.
    pub fn below(&self, pos: usize, tokens: ThemeTokens) -> Option<Element<'a, Msg>> {
        let comments = self.comments.get(&pos);
        let draft = self.draft.filter(|(at, _)| *at == pos).map(|(_, d)| d);
        if comments.is_none() && draft.is_none() {
            return None;
        }
        let mut col = Column::new().spacing(6);
        for comment in comments.into_iter().flatten() {
            col = col.push(card(
                row![
                    text(comment.text.clone())
                        .size(13)
                        .font(tokens.font_regular())
                        .color(tokens.text_primary)
                        .width(Length::Fill),
                    button(icons::icon(Icon::Edit, 12.0, tokens.text_muted))
                        .padding([3, 5])
                        .style(theme::icon_ghost_button)
                        .on_press(Msg::Edit(comment.id)),
                    remove_button(comment.id, tokens),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
                tokens,
            ));
        }
        if let Some(draft) = draft {
            let small = |label| text(label).size(12).font(tokens.font_regular());
            col = col.push(card(
                row![
                    text_input(tr("O que mudar nesta linha?"), &draft.text)
                        .id(input_id())
                        .on_input(Msg::Input)
                        .on_submit(Msg::Save)
                        .size(13)
                        .padding([5, 8])
                        .font(tokens.font_regular())
                        .style(theme::command_input_style),
                    button(small(tr("Cancelar")))
                        .padding([5, 10])
                        .style(theme::secondary_button)
                        .on_press(Msg::Cancel),
                    button(small(if draft.editing.is_some() {
                        tr("Salvar")
                    } else {
                        tr("Comentar")
                    }))
                    .padding([5, 12])
                    .style(theme::primary_button)
                    .on_press_maybe((!draft.text.trim().is_empty()).then_some(Msg::Save)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                tokens,
            ));
        }
        Some(container(col).width(Length::Fill).padding([6, 12]).into())
    }
}

fn remove_button<'a>(id: u64, tokens: ThemeTokens) -> Element<'a, Msg> {
    button(icons::icon(Icon::Trash, 12.0, tokens.text_muted))
        .padding([3, 5])
        .style(theme::danger_ghost_button)
        .on_press(Msg::Remove(id))
        .into()
}

fn card<'a>(content: Row<'a, Msg>, tokens: ThemeTokens) -> Element<'a, Msg> {
    let accent = tokens.accent;
    container(content)
        .width(Length::Fill)
        .max_width(760)
        .padding([6, 10])
        .style(move |theme: &Theme| {
            let t = theme::tokens_from_theme(theme);
            container::Style {
                background: Some(Background::Color(t.raised)),
                border: Border {
                    color: Color { a: 0.45, ..accent },
                    width: 1.0,
                    radius: theme::radius::CONTROL.into(),
                },
                ..Default::default()
            }
        })
        .into()
}

/// Discreto até o mouse passar por cima.
fn number_style(color: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = theme::tokens_from_theme(theme);
        let over = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: over.then_some(Background::Color(Color {
                a: 0.30,
                ..t.accent
            })),
            text_color: if over { t.text_primary } else { color },
            border: Border {
                radius: 3.0.into(),
                ..Border::default()
            },
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: DiffLineKind, old: Option<u32>, new: Option<u32>, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old_no: old,
            new_no: new,
            text: text.into(),
        }
    }

    fn diff(lines: Vec<DiffLine>) -> FileDiff {
        FileDiff {
            lines,
            ..FileDiff::default()
        }
    }

    fn sample() -> FileDiff {
        diff(vec![
            line(DiffLineKind::Hunk, None, None, "@@ -1,3 +1,3 @@"),
            line(DiffLineKind::Context, Some(1), Some(1), "fn main() {"),
            line(DiffLineKind::Removed, Some(2), None, "    velho();"),
            line(DiffLineKind::Added, None, Some(2), "    novo();"),
            line(DiffLineKind::Context, Some(3), Some(3), "}"),
        ])
    }

    fn add(c: &mut DiffComments, root: &Path, path: &str, line: &DiffLine, body: &str) {
        let anchor = Anchor::of(path, None, line).unwrap();
        assert!(c.update(root, Msg::Open(anchor)));
        c.update(root, Msg::Input(body.into()));
        c.update(root, Msg::Save);
    }

    #[test]
    fn message_lists_every_comment_in_file_and_line_order() {
        let root = Path::new("/repo");
        let d = sample();
        let mut c = DiffComments::default();
        add(&mut c, root, "src/b.rs", &d.lines[3], "use o nome antigo");
        add(&mut c, root, "src/a.rs", &d.lines[2], " por que saiu? ");
        assert_eq!(
            c.message(root, Some(root)).unwrap(),
            "Revisei o código e deixei comentários. Faça os ajustes pedidos em cada ponto:\n\n\
             1. src/a.rs:2 (linha removida)\n> velho();\npor que saiu?\n\n\
             2. src/b.rs:2\n> novo();\nuse o nome antigo"
        );
        // Outro repositório não tem nada.
        assert_eq!(c.message(Path::new("/outro"), None), None);
    }

    #[test]
    fn message_says_where_paths_start_when_the_agent_is_elsewhere() {
        let root = Path::new("/repo");
        let mut c = DiffComments::default();
        add(&mut c, root, "a.rs", &sample().lines[3], "x");
        let msg = c.message(root, Some(Path::new("/repo/web"))).unwrap();
        assert!(msg.contains("Os caminhos partem de /repo."), "{msg}");
    }

    #[test]
    fn message_never_carries_control_characters() {
        let root = Path::new("/repo");
        let mut c = DiffComments::default();
        let l = line(DiffLineKind::Added, None, Some(1), "a\u{1b}[201~\rb");
        add(&mut c, root, "a.rs", &l, "troque\u{1b}[201~ isto");
        let msg = c.message(root, Some(root)).unwrap();
        assert!(!msg.contains(['\u{1b}', '\r']), "{msg:?}");
    }

    #[test]
    fn open_draft_goes_along_and_empty_one_does_not() {
        let root = Path::new("/repo");
        let d = sample();
        let mut c = DiffComments::default();
        c.update(
            root,
            Msg::Open(Anchor::of("a.rs", None, &d.lines[3]).unwrap()),
        );
        assert_eq!(c.message(root, Some(root)), None);
        c.update(
            root,
            Msg::Open(Anchor::of("a.rs", None, &d.lines[3]).unwrap()),
        );
        c.update(root, Msg::Input("renomeie".into()));
        // Clicar noutra linha guarda o que já estava escrito.
        c.update(
            root,
            Msg::Open(Anchor::of("a.rs", None, &d.lines[1]).unwrap()),
        );
        assert_eq!(c.count(root), 1);
        c.update(root, Msg::Input("e isto".into()));
        assert!(c.message(root, Some(root)).unwrap().contains("e isto"));
        assert_eq!(c.count(root), 2);
    }

    #[test]
    fn editing_keeps_the_comment_and_clearing_removes_all() {
        let root = Path::new("/repo");
        let mut c = DiffComments::default();
        add(&mut c, root, "a.rs", &sample().lines[3], "um");
        let id = c.of(root)[0].id;
        assert!(c.update(root, Msg::Edit(id)));
        c.update(root, Msg::Input("dois".into()));
        c.update(root, Msg::Save);
        assert_eq!(c.count(root), 1);
        assert_eq!(c.of(root)[0].text, "dois");
        // Apagar o texto na correção não perde o comentário.
        c.update(root, Msg::Edit(id));
        c.update(root, Msg::Input("  ".into()));
        c.update(root, Msg::Save);
        assert_eq!(c.of(root)[0].text, "dois");
        c.update(root, Msg::Clear);
        assert_eq!(c.count(root), 0);
    }

    #[test]
    fn comment_follows_its_line_when_the_file_changes() {
        let d = sample();
        let anchor = Anchor::of("a.rs", None, &d.lines[3]).unwrap();
        assert_eq!(position(&d, &anchor), Some(3));
        let moved = diff(vec![
            line(DiffLineKind::Added, None, Some(1), "// topo"),
            line(DiffLineKind::Added, None, Some(9), "    novo();"),
        ]);
        assert_eq!(position(&moved, &anchor), Some(1));
        assert_eq!(position(&diff(vec![]), &anchor), None);
        // `}` está em todo lugar: só vale no mesmo número.
        let brace = Anchor::of("a.rs", None, &d.lines[4]).unwrap();
        let other = diff(vec![line(DiffLineKind::Context, Some(9), Some(9), "}")]);
        assert_eq!(position(&other, &brace), None);
    }

    #[test]
    fn comments_show_only_on_their_own_file_and_version() {
        let root = Path::new("/repo");
        let d = sample();
        let mut c = DiffComments::default();
        add(&mut c, root, "a.rs", &d.lines[3], "um");
        let at = |path, rev, root| c.on_diff(root, path, rev, &d).comments.len();
        assert_eq!(at("a.rs", None, Some(root)), 1);
        assert_eq!(at("b.rs", None, Some(root)), 0);
        assert_eq!(at("a.rs", Some("abc"), Some(root)), 0);
        assert_eq!(at("a.rs", None, Some(Path::new("/outro"))), 0);
        assert_eq!(at("a.rs", None, None), 0);
    }

    #[test]
    fn picked_target_holds_until_it_closes() {
        let t = |id: u128, label: &str| Target {
            session: Some(SessionId::from_u128(id)),
            label: label.into(),
        };
        let mut c = DiffComments::default();
        assert_eq!(c.target(), None);
        c.set_targets(vec![t(1, "a"), t(2, "b")]);
        assert_eq!(c.target().unwrap().label, "a");
        c.update(Path::new("/r"), Msg::Pick(t(2, "b")));
        // O nome da aba pode mudar; vale a sessão.
        c.set_targets(vec![t(1, "a"), t(2, "b novo")]);
        assert_eq!(c.target().unwrap().label, "b novo");
        c.set_targets(vec![t(1, "a")]);
        assert_eq!(c.target().unwrap().label, "a");
    }

    #[test]
    fn open_choice_on_the_agent_screen_is_noticed() {
        assert!(screen_asks_choice(
            "Do you want to proceed?\r\n ❯ 1. Yes\r\n   2. No"
        ));
        assert!(screen_asks_choice("│ ❯ 2. No, exit"));
        assert!(screen_asks_choice("› 1. Approve and run now"));
        assert!(screen_asks_choice(
            "❯ No, exit\n  Yes, I trust this folder\n\n enter to confirm · esc to cancel"
        ));
        // Uma pergunta já respondida que ficou para trás na tela não conta.
        let answered = format!("❯ 1. Yes\n{}❯ ", "● feito\n".repeat(20));
        assert!(!screen_asks_choice(&answered));
        assert!(!screen_asks_choice("❯ \n  ? for shortcuts"));
        assert!(!screen_asks_choice("❯ corrija 1. o nome"));
        assert!(!screen_asks_choice("1. primeiro passo"));
    }
}

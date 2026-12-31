//! Menu do botao direito numa branch, na barra lateral ou no rotulo dela no historico, com as
//! acoes que valem para ela: a atual, outra local ou uma do remoto. Os atalhos do menu tambem
//! valem com ele fechado, para a branch escolhida (ver [`shortcut`]).

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::text::Wrapping;
use iced::widget::{
    button, container, horizontal_rule, mouse_area, row, scrollable, text, Column, Space,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Point, Size, Task, Theme,
};
use orbit_core::git_branch::{self, PushTarget};
use orbit_core::git_history::BranchRef;

use super::view::ellipsize;
use super::{Dialog, GitView, Msg, Op, SideItem};
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::shortcuts::{match_shortcut, AppShortcut};
use crate::theme::{self, type_scale, with_alpha, ThemeTokens};
use crate::ui;

const ROW: f32 = 28.0;
/// Linha entre grupos, com a folga dela.
const DIVIDER: f32 = 7.0;
/// Folga de dentro do cartao e a borda.
const EDGE: f32 = 5.0;
const MIN_WIDTH: f32 = 240.0;
const MAX_WIDTH: f32 = 560.0;
const TRACKING_WIDTH: f32 = 280.0;
/// Branches do remoto visiveis de uma vez na lista de acompanhar.
const TRACKING_ROWS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Checkout,
    FastForward,
    Pull,
    Push,
    Merge,
    Rebase,
    InteractiveRebase,
    PullRequest,
    NewBranch,
    NewTag,
    Tracking,
    Rename,
    Delete,
    CopyName,
}

impl Action {
    fn icon(self) -> Option<Icon> {
        Some(match self {
            Self::Checkout => Icon::Check,
            Self::Pull => Icon::Pull,
            Self::Push => Icon::Push,
            Self::Merge => Icon::GitMerge,
            Self::PullRequest => Icon::GitPullRequest,
            Self::NewBranch => Icon::GitBranch,
            Self::NewTag => Icon::Tag,
            Self::Tracking => Icon::Link,
            Self::Rename => Icon::Edit,
            Self::Delete => Icon::Trash,
            Self::CopyName => Icon::Copy,
            Self::FastForward | Self::Rebase | Self::InteractiveRebase => return None,
        })
    }

    fn keys(self) -> Option<&'static str> {
        match self {
            Self::Pull => Some("Ctrl+Shift+L"),
            Self::NewBranch => Some("Ctrl+Shift+B"),
            Self::NewTag => Some("Ctrl+Shift+G"),
            Self::Rename => Some("F2"),
            Self::Delete => Some("Delete"),
            Self::CopyName => Some("Ctrl+C"),
            _ => None,
        }
    }
}

/// Acao pedida pelo teclado para a branch escolhida. Um atalho do Orbit que a pessoa pos numa
/// dessas teclas vence; os de fabrica delas (blocos, painel Git, fluxo ao vivo, nome da aba) nao
/// tem o que fazer com a area de Git na tela.
pub fn shortcut(key: &Key, modified_key: &Key, modifiers: Modifiers) -> Option<Action> {
    let letter = |target: char| {
        [key, modified_key].into_iter().any(|k| {
            matches!(k, Key::Character(s) if s.chars().eq([target])
                || s.chars().eq([target.to_ascii_uppercase()]))
        })
    };
    let plain = modifiers.is_empty();
    // No macOS valem o Ctrl, que o menu mostra, e o Command.
    let ctrl = (modifiers.control() || modifiers.command()) && !modifiers.alt();
    let action = if ctrl && modifiers.shift() {
        if letter('l') {
            Action::Pull
        } else if letter('b') {
            Action::NewBranch
        } else if letter('g') {
            Action::NewTag
        } else {
            return None;
        }
    } else if ctrl && letter('c') {
        Action::CopyName
    } else if plain && matches!(key, Key::Named(Named::F2)) {
        Action::Rename
    } else if plain && matches!(key, Key::Named(Named::Delete)) {
        Action::Delete
    } else {
        return None;
    };
    match match_shortcut(key, modified_key, modifiers) {
        None
        | Some(
            AppShortcut::ToggleAgentFlow
            | AppShortcut::ToggleBlocksMode
            | AppShortcut::ToggleGit
            | AppShortcut::RenameTab,
        ) => Some(action),
        Some(_) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    Shortcut(Action),
}

/// Tecla apertada com o menu aberto.
pub fn menu_key(key: &Key, modified_key: &Key, modifiers: Modifiers) -> Option<MenuKey> {
    Some(match key {
        Key::Named(Named::Escape) => MenuKey::Escape,
        Key::Named(Named::ArrowUp) => MenuKey::Up,
        Key::Named(Named::ArrowDown) => MenuKey::Down,
        Key::Named(Named::ArrowLeft) => MenuKey::Left,
        Key::Named(Named::ArrowRight) => MenuKey::Right,
        Key::Named(Named::Enter) => MenuKey::Enter,
        _ => MenuKey::Shortcut(shortcut(key, modified_key, modifiers)?),
    })
}

#[derive(Debug, Clone)]
pub enum MenuMsg {
    /// Botao direito em algum lugar da area, na posicao da janela. So vira menu se a branch
    /// debaixo do mouse disser qual e.
    OpenAt(Point),
    Target(SideItem),
    Hover(usize),
    HoverTracking(usize),
    Run(Action),
    /// Escolhe a branch que a do menu acompanha.
    Track(Option<String>),
    Key(MenuKey),
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    action: Action,
    label: String,
    enabled: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BranchMenu {
    at: Point,
    item: Option<SideItem>,
    focus: Option<usize>,
    /// Lista de acompanhar aberta e a linha escolhida nela.
    tracking: Option<Option<usize>>,
}

/// Canto de um cartao para ele caber inteiro na janela.
fn place(at: Point, size: Size, window: Size) -> Point {
    let fit = |at: f32, size: f32, room: f32| at.min(room - size - 8.0).max(8.0);
    Point::new(
        fit(at.x, size.width, window.width),
        fit(at.y, size.height, window.height),
    )
}

/// Altura do cartao com estes grupos, e a do comeco da linha `index`.
fn heights(groups: &[Vec<Entry>], index: usize) -> (f32, f32) {
    let mut y = EDGE;
    let mut at = EDGE;
    let mut seen = 0;
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            y += DIVIDER;
        }
        if (seen..seen + group.len()).contains(&index) {
            at = y + (index - seen) as f32 * ROW;
        }
        seen += group.len();
        y += group.len() as f32 * ROW;
    }
    (y + EDGE, at)
}

/// A linha com o foco, um passo adiante ou atras, pulando as apagadas.
fn step(enabled: &[bool], from: Option<usize>, down: bool) -> Option<usize> {
    let n = enabled.len();
    let start = match (from, down) {
        (Some(i), true) => i + 1,
        (Some(i), false) => i + n - 1,
        (None, true) => 0,
        (None, false) => n.checked_sub(1)?,
    };
    (0..n)
        .map(|k| {
            if down {
                (start + k) % n
            } else {
                (start + n - k) % n
            }
        })
        .find(|i| enabled[*i])
}

impl GitView {
    /// A branch do item, se ele ainda existe.
    fn branch_of(&self, item: &SideItem) -> Option<&BranchRef> {
        let (list, name) = match item {
            SideItem::Local(name) => (&self.refs.locals, name),
            SideItem::Remote(name) => (&self.refs.remotes, name),
            _ => return None,
        };
        list.iter().find(|b| &b.name == name)
    }

    pub fn menu_open(&self) -> bool {
        self.menu_item().is_some()
    }

    fn menu_item(&self) -> Option<&SideItem> {
        let item = self.branch_menu.as_ref()?.item.as_ref()?;
        self.branch_of(item).is_some().then_some(item)
    }

    /// Uma branch esta escolhida na barra lateral: os atalhos do menu valem para ela.
    pub fn branch_selected(&self) -> bool {
        self.selected_branch().is_some()
    }

    fn selected_branch(&self) -> Option<&SideItem> {
        let item = self.side_item.as_ref()?;
        self.branch_of(item).is_some().then_some(item)
    }

    /// Itens do menu, por grupo. So aparece o que faz sentido para a branch; fica apagado o que
    /// faz sentido mas nao agora.
    fn menu_groups(&self, item: &SideItem) -> Vec<Vec<Entry>> {
        let Some(branch) = self.branch_of(item) else {
            return Vec::new();
        };
        let idle = self.busy.is_none();
        let entry = |action: Action, label: String, enabled: bool| Entry {
            action,
            label,
            enabled,
        };
        let short = |name: &str| ellipsize(name, 24);
        let name = short(&branch.name);
        let is_head = branch.is_head;
        let head = self
            .refs
            .head_branch
            .as_deref()
            .filter(|_| !is_head)
            .map(short);
        let has_remote = !self.refs.remote_names.is_empty();

        let checkout = entry(Action::Checkout, "Checkout".into(), idle && !is_head);
        let onto_head: Vec<Entry> = head
            .iter()
            .flat_map(|head| {
                let fields: [(&str, &dyn std::fmt::Display); 2] = [("head", head), ("name", &name)];
                [
                    entry(
                        Action::Merge,
                        trf("Mesclar em '{head}'", &[("head", head)]),
                        idle,
                    ),
                    entry(
                        Action::Rebase,
                        trf("Rebase de '{head}' sobre '{name}'...", &fields),
                        idle,
                    ),
                    entry(
                        Action::InteractiveRebase,
                        trf("Rebase interativo de '{head}' sobre '{name}'...", &fields),
                        idle,
                    ),
                ]
            })
            .collect();
        let create = [
            entry(Action::NewBranch, tr("Nova branch...").into(), idle),
            entry(Action::NewTag, tr("Nova tag...").into(), idle),
        ];
        let pull_request = |remote: &str| {
            entry(
                Action::PullRequest,
                trf("Criar pull request em '{remote}'", &[("remote", &remote)]),
                true,
            )
        };
        let copy = entry(Action::CopyName, tr("Copiar o nome da branch").into(), true);

        let groups = if matches!(item, SideItem::Remote(_)) {
            let remote = git_branch::split_remote(&branch.name, &self.refs.remote_names)
                .map_or("", |(remote, _)| remote);
            let mut more = vec![pull_request(remote)];
            more.extend(create);
            vec![
                vec![checkout],
                head.iter()
                    .map(|head| {
                        entry(
                            Action::Pull,
                            trf("Puxar para '{head}'...", &[("head", head)]),
                            idle,
                        )
                    })
                    .collect(),
                onto_head,
                more,
                vec![entry(Action::Delete, tr("Apagar...").into(), idle)],
                vec![copy],
            ]
        } else {
            let mut sync = Vec::new();
            if let Some(up) = branch.upstream.as_deref().filter(|_| !branch.gone) {
                let up = short(up);
                sync.push(entry(
                    Action::FastForward,
                    trf("Avançar até '{name}' (fast-forward)", &[("name", &up)]),
                    idle && branch.behind > 0 && branch.ahead == 0,
                ));
                if is_head {
                    sync.push(entry(
                        Action::Pull,
                        trf("Puxar '{name}'...", &[("name", &up)]),
                        idle,
                    ));
                }
            }
            if let Some(target) = git_branch::push_target(&self.refs, &branch.name) {
                sync.push(entry(
                    Action::Push,
                    trf("Enviar para '{remote}'...", &[("remote", &target.remote)]),
                    idle,
                ));
                sync.push(pull_request(&target.remote));
            }
            let mut own = Vec::new();
            if has_remote {
                own.push(entry(
                    Action::Tracking,
                    tr("Acompanhar").into(),
                    idle && !self.refs.remotes.is_empty(),
                ));
            }
            own.push(entry(Action::Rename, tr("Renomear...").into(), idle));
            own.push(entry(
                Action::Delete,
                tr("Apagar...").into(),
                idle && !is_head,
            ));
            vec![
                vec![checkout],
                sync,
                onto_head,
                create.into(),
                own,
                vec![copy],
            ]
        };
        groups.into_iter().filter(|g| !g.is_empty()).collect()
    }

    /// Branches do remoto para acompanhar: nenhuma primeiro, se ja houver uma, depois as de
    /// mesmo nome e as outras.
    fn tracking_choices(&self, item: &SideItem) -> Vec<Option<&str>> {
        let Some(branch) = self.branch_of(item) else {
            return Vec::new();
        };
        let mut remotes: Vec<&str> = self.refs.remotes.iter().map(|b| b.name.as_str()).collect();
        remotes.sort_by_key(|name| {
            git_branch::split_remote(name, &self.refs.remote_names)
                .is_none_or(|(_, short)| short != branch.name)
        });
        branch
            .upstream
            .is_some()
            .then_some(None)
            .into_iter()
            .chain(remotes.into_iter().map(Some))
            .collect()
    }

    pub(super) fn update_menu(&mut self, msg: MenuMsg) -> Task<Msg> {
        match msg {
            // Com uma janela aberta, a barra lateral espera a resposta dela.
            MenuMsg::OpenAt(_) if self.dialog.is_some() => {}
            MenuMsg::OpenAt(at) => {
                self.branch_menu = Some(BranchMenu {
                    at,
                    ..BranchMenu::default()
                });
            }
            MenuMsg::Target(item) => {
                if let Some(menu) = &mut self.branch_menu {
                    menu.item = Some(item.clone());
                    self.side_item = Some(item);
                    self.drag = None;
                    self.last_click = None;
                }
            }
            MenuMsg::Hover(index) => {
                let action = self.menu_entry(index).map(|e| e.action);
                if let Some(menu) = &mut self.branch_menu {
                    menu.focus = Some(index);
                    if action != Some(Action::Tracking) {
                        menu.tracking = None;
                    } else if menu.tracking.is_none() {
                        menu.tracking = Some(None);
                    }
                }
            }
            MenuMsg::HoverTracking(index) => {
                if let Some(menu) = &mut self.branch_menu {
                    menu.tracking = Some(Some(index));
                }
            }
            MenuMsg::Run(Action::Tracking) => {
                if let Some(menu) = &mut self.branch_menu {
                    menu.tracking = Some(menu.tracking.flatten());
                }
            }
            MenuMsg::Run(action) => {
                if let Some(item) = self.branch_menu.take().and_then(|m| m.item) {
                    return self.run_branch_action(action, &item);
                }
            }
            MenuMsg::Track(upstream) => {
                if let Some(SideItem::Local(name)) = self.branch_menu.take().and_then(|m| m.item) {
                    let current = self
                        .branch_of(&SideItem::Local(name.clone()))
                        .and_then(|b| b.upstream.clone());
                    if current != upstream {
                        return self.update(Msg::Run(Op::SetUpstream { name, upstream }));
                    }
                }
            }
            MenuMsg::Key(key) => return self.menu_key_pressed(key),
            MenuMsg::Close => self.branch_menu = None,
        }
        Task::none()
    }

    fn menu_entry(&self, index: usize) -> Option<Entry> {
        self.menu_groups(self.menu_item()?)
            .into_iter()
            .flatten()
            .nth(index)
    }

    fn menu_key_pressed(&mut self, key: MenuKey) -> Task<Msg> {
        let Some(item) = self.menu_item().cloned() else {
            self.branch_menu = None;
            return Task::none();
        };
        let entries: Vec<Entry> = self.menu_groups(&item).into_iter().flatten().collect();
        let enabled: Vec<bool> = entries.iter().map(|e| e.enabled).collect();
        let choices: Vec<Option<String>> = self
            .tracking_choices(&item)
            .into_iter()
            .map(|c| c.map(str::to_string))
            .collect();
        let Some(menu) = &mut self.branch_menu else {
            return Task::none();
        };
        // Com uma linha da lista de acompanhar escolhida, as setas andam nela.
        if let Some(Some(index)) = menu.tracking {
            match key {
                MenuKey::Up | MenuKey::Down => {
                    let all = vec![true; choices.len()];
                    let next = step(&all, Some(index), key == MenuKey::Down);
                    menu.tracking = Some(next);
                    return tracking_scroll(next.unwrap_or(0));
                }
                MenuKey::Left | MenuKey::Escape => {
                    menu.tracking = None;
                    return Task::none();
                }
                MenuKey::Enter => {
                    if let Some(choice) = choices.into_iter().nth(index) {
                        return self.update_menu(MenuMsg::Track(choice));
                    }
                    return Task::none();
                }
                MenuKey::Right => return Task::none(),
                MenuKey::Shortcut(_) => {}
            }
        }
        match key {
            MenuKey::Up | MenuKey::Down => {
                menu.focus = step(&enabled, menu.focus, key == MenuKey::Down);
                menu.tracking = None;
                Task::none()
            }
            MenuKey::Escape => {
                self.branch_menu = None;
                Task::none()
            }
            MenuKey::Left => Task::none(),
            MenuKey::Right | MenuKey::Enter => {
                let Some(entry) = menu.focus.and_then(|i| entries.get(i)) else {
                    return Task::none();
                };
                if !entry.enabled {
                    return Task::none();
                }
                if entry.action == Action::Tracking {
                    menu.tracking = Some((!choices.is_empty()).then_some(0));
                    return Task::none();
                }
                if key == MenuKey::Enter {
                    let action = entry.action;
                    return self.update_menu(MenuMsg::Run(action));
                }
                Task::none()
            }
            MenuKey::Shortcut(action) => {
                if entries.iter().any(|e| e.action == action && e.enabled) {
                    return self.update_menu(MenuMsg::Run(action));
                }
                Task::none()
            }
        }
    }

    /// Atalho com o menu fechado: vale para a branch escolhida.
    pub(super) fn branch_shortcut(&mut self, action: Action) -> Task<Msg> {
        match self.selected_branch().cloned() {
            Some(item) => self.run_branch_action(action, &item),
            None => Task::none(),
        }
    }

    /// Roda uma acao do menu, se ela vale para a branch agora.
    fn run_branch_action(&mut self, action: Action, item: &SideItem) -> Task<Msg> {
        let offered = self
            .menu_groups(item)
            .iter()
            .flatten()
            .any(|e| e.action == action && e.enabled);
        let (true, Some(branch)) = (offered, self.branch_of(item).cloned()) else {
            return Task::none();
        };
        let name = branch.name;
        let remote = matches!(item, SideItem::Remote(_));
        let split = git_branch::split_remote(&name, &self.refs.remote_names)
            .map(|(remote, branch)| (remote.to_string(), branch.to_string()));
        let msg = match action {
            Action::Checkout if remote => {
                let local = split.map_or_else(|| name.clone(), |(_, branch)| branch);
                Msg::Run(Op::CheckoutRemote {
                    local_exists: self.refs.locals.iter().any(|b| b.name == local),
                    name,
                })
            }
            Action::Checkout => Msg::Run(Op::Checkout(name)),
            Action::FastForward => Msg::Run(Op::FastForward(name)),
            Action::Pull => Msg::Open(Dialog::Pull {
                rebase: false,
                from: if remote { split } else { None },
            }),
            Action::Push => Msg::Open(Dialog::Push {
                force: false,
                branch: Some(name),
            }),
            Action::Merge => Msg::Run(Op::Merge(name)),
            Action::Rebase => Msg::Run(Op::Rebase(name)),
            Action::InteractiveRebase => {
                self.rebase_onto = Some((branch.oid.clone(), name));
                Msg::StartRebase(branch.oid)
            }
            Action::PullRequest if remote => match split {
                Some((remote, branch)) => return self.open_new_pull_request(remote, branch),
                None => return Task::none(),
            },
            Action::PullRequest => match git_branch::push_target(&self.refs, &name) {
                Some(PushTarget {
                    remote,
                    branch,
                    exists: true,
                    ..
                }) => return self.open_new_pull_request(remote, branch),
                Some(target) => {
                    self.set_notice(
                        trf(
                            "{name} ainda não está em {remote}. Envie a branch e crie o pull request em seguida.",
                            &[("name", &name), ("remote", &target.remote)],
                        ),
                        false,
                    );
                    Msg::Open(Dialog::Push {
                        force: false,
                        branch: Some(name),
                    })
                }
                None => return Task::none(),
            },
            Action::NewBranch => Msg::Open(Dialog::NewBranch {
                name: String::new(),
                at: Some(branch.oid),
                checkout: true,
            }),
            Action::NewTag => Msg::Open(Dialog::NewTag {
                name: String::new(),
                at: branch.oid,
            }),
            Action::Rename => Msg::Open(Dialog::RenameBranch {
                from: name.clone(),
                name,
            }),
            Action::Delete if remote => Msg::Run(Op::DeleteRemoteBranch(name)),
            Action::Delete => Msg::Run(Op::DeleteBranch { name, force: false }),
            Action::CopyName => Msg::CopyText(name),
            // Abre a lista; quem escolhe e [`MenuMsg::Track`].
            Action::Tracking => return Task::none(),
        };
        self.update(msg)
    }

    /// O menu por cima da janela: o fundo que o fecha, o cartao e a lista de acompanhar.
    pub fn view_branch_menu(
        &self,
        window: Size,
        tokens: ThemeTokens,
    ) -> Option<Vec<Element<'_, Msg>>> {
        let item = self.menu_item()?;
        let menu = self.branch_menu.as_ref()?;
        let groups = self.menu_groups(item);
        let width = groups
            .iter()
            .flatten()
            .map(|e| {
                let keys = e.action.keys().map_or(0.0, |k| {
                    k.split('+').map(|c| c.len() as f32 * 6.5 + 14.0).sum()
                });
                e.label.chars().count() as f32 * 6.4 + keys + 70.0
            })
            .fold(MIN_WIDTH, f32::max)
            .min(MAX_WIDTH);
        let tracking_row = groups
            .iter()
            .flatten()
            .position(|e| e.action == Action::Tracking);
        let (height, tracking_y) = heights(&groups, tracking_row.unwrap_or(0));
        let at = place(menu.at, Size::new(width, height), window);

        let mut list = Column::new().width(Length::Fill);
        let mut index = 0;
        for (i, group) in groups.into_iter().enumerate() {
            if i > 0 {
                list = list
                    .push(container(horizontal_rule(1).style(theme::subtle_rule)).padding([3, 4]));
            }
            for entry in group {
                list = list.push(menu_row(&entry, index, menu.focus == Some(index), tokens));
                index += 1;
            }
        }
        let float = |card: Element<'static, Msg>, at: Point| -> Element<'_, Msg> {
            container(
                mouse_area(card)
                    .on_press(Msg::Noop)
                    .on_right_press(Msg::Noop),
            )
            .padding(Padding {
                top: at.y,
                left: at.x,
                ..Padding::ZERO
            })
            .into()
        };
        let card = |content: Element<'static, Msg>, width: f32| -> Element<'static, Msg> {
            container(content)
                .padding(EDGE)
                .width(Length::Fixed(width))
                .style(theme::menu_card)
                .into()
        };
        let backdrop = mouse_area(Space::new(Length::Fill, Length::Fill))
            .on_press(Msg::Menu(MenuMsg::Close))
            .on_right_press(Msg::Menu(MenuMsg::Close));
        let mut layers = vec![backdrop.into(), float(card(list.into(), width), at)];

        if let Some(focus) = menu.tracking {
            let choices = self.tracking_choices(item);
            let current = self.branch_of(item).and_then(|b| b.upstream.as_deref());
            let rows = choices.len();
            let mut list = Column::new().width(Length::Fill);
            for (i, choice) in choices.into_iter().enumerate() {
                list = list.push(tracking_choice(
                    choice,
                    choice.is_some() && choice == current,
                    i,
                    focus == Some(i),
                    tokens,
                ));
            }
            let visible = rows.min(TRACKING_ROWS) as f32 * ROW;
            let list = scrollable(list)
                .id(tracking_list_id())
                .direction(theme::thin_scroll())
                .style(theme::subtle_scrollbar)
                .height(Length::Fixed(visible));
            // Do outro lado quando nao cabe a direita.
            let right = at.x + width - 3.0;
            let x = if right + TRACKING_WIDTH + 8.0 <= window.width {
                right
            } else {
                at.x - TRACKING_WIDTH + 3.0
            };
            let size = Size::new(TRACKING_WIDTH, visible + 2.0 * EDGE);
            let corner = place(Point::new(x, at.y + tracking_y - EDGE), size, window);
            layers.push(float(card(list.into(), TRACKING_WIDTH), corner));
        }
        Some(layers)
    }
}

fn tracking_list_id() -> scrollable::Id {
    scrollable::Id::new("orbit-git-tracking")
}

/// Mantem a linha `index` da lista de acompanhar a vista.
fn tracking_scroll(index: usize) -> Task<Msg> {
    let above = (index + 1).saturating_sub(TRACKING_ROWS);
    scrollable::scroll_to(
        tracking_list_id(),
        scrollable::AbsoluteOffset {
            x: 0.0,
            y: above as f32 * ROW,
        },
    )
}

fn row_style(focused: bool, enabled: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let t = theme::tokens_from_theme(theme);
        let lit = enabled
            && (focused || matches!(status, button::Status::Hovered | button::Status::Pressed));
        button::Style {
            background: Some(Background::Color(if lit {
                t.hover
            } else {
                Color::TRANSPARENT
            })),
            text_color: t.text_primary,
            border: Border {
                radius: t.radius_control().into(),
                ..Border::default()
            },
            ..Default::default()
        }
    }
}

fn menu_row(
    entry: &Entry,
    index: usize,
    focused: bool,
    tokens: ThemeTokens,
) -> Element<'static, Msg> {
    let danger = entry.action == Action::Delete;
    let (ink, icon_ink) = match (entry.enabled, danger) {
        (false, _) => {
            let faded = with_alpha(tokens.text_muted, 0.55);
            (faded, faded)
        }
        (true, true) => (tokens.danger, tokens.danger),
        (true, false) => (tokens.text_primary, tokens.text_secondary),
    };
    let icon: Element<'static, Msg> = match entry.action.icon() {
        Some(icon) => icons::icon(icon, 13.0, icon_ink),
        None => Space::with_width(Length::Fixed(13.0)).into(),
    };
    let mut line = row![
        container(icon).width(Length::Fixed(14.0)),
        container(
            text(entry.label.clone())
                .size(type_scale::META)
                .font(tokens.font_regular())
                .color(ink)
                .wrapping(Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(9)
    .height(Length::Fill)
    .align_y(Alignment::Center);
    if entry.action == Action::Tracking {
        line = line.push(icons::icon(Icon::ChevronRight, 11.0, icon_ink));
    } else if let Some(keys) = entry.action.keys().filter(|_| entry.enabled) {
        line = line.push(ui::keys(keys, tokens));
    }
    mouse_area(
        button(line)
            .width(Length::Fill)
            .height(Length::Fixed(ROW))
            .padding([0, 9])
            .style(row_style(focused, entry.enabled))
            .on_press_maybe(
                entry
                    .enabled
                    .then_some(Msg::Menu(MenuMsg::Run(entry.action))),
            ),
    )
    .on_enter(Msg::Menu(MenuMsg::Hover(index)))
    .into()
}

fn tracking_choice(
    name: Option<&str>,
    current: bool,
    index: usize,
    focused: bool,
    tokens: ThemeTokens,
) -> Element<'static, Msg> {
    let mark: Element<'static, Msg> = if current {
        icons::icon(Icon::Check, 12.0, tokens.accent)
    } else {
        Space::with_width(Length::Fixed(12.0)).into()
    };
    let label = match name {
        Some(name) => ellipsize(name, 36),
        None => tr("Não acompanhar nenhuma").to_string(),
    };
    let line = row![
        container(mark).width(Length::Fixed(14.0)),
        container(
            text(label)
                .size(type_scale::META)
                .font(tokens.font_regular())
                .color(if name.is_some() {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .wrapping(Wrapping::None)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(8)
    .height(Length::Fill)
    .align_y(Alignment::Center);
    mouse_area(
        button(line)
            .width(Length::Fill)
            .height(Length::Fixed(ROW))
            .padding([0, 9])
            .style(row_style(focused, true))
            .on_press(Msg::Menu(MenuMsg::Track(name.map(str::to_string)))),
    )
    .on_enter(Msg::Menu(MenuMsg::HoverTracking(index)))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_view::Confirm;
    use orbit_core::git_history::RepoRefs;

    fn branch(name: &str, upstream: Option<&str>) -> BranchRef {
        BranchRef {
            name: name.into(),
            oid: "abcdef1".into(),
            upstream: upstream.map(str::to_string),
            ahead: 0,
            behind: 0,
            gone: false,
            is_head: name == "dev",
        }
    }

    fn view() -> GitView {
        GitView {
            refs: RepoRefs {
                head_branch: Some("dev".into()),
                head_oid: Some("abcdef1".into()),
                locals: vec![branch("dev", Some("origin/dev")), branch("feat/menu", None)],
                remotes: vec![
                    branch("origin/dev", None),
                    branch("origin/feat/a", None),
                    branch("origin/main", None),
                ]
                .into_iter()
                .map(|b| BranchRef {
                    is_head: false,
                    ..b
                })
                .collect(),
                tags: Vec::new(),
                remote_names: vec!["origin".into()],
            },
            ..GitView::default()
        }
    }

    fn local(name: &str) -> SideItem {
        SideItem::Local(name.into())
    }

    fn remote(name: &str) -> SideItem {
        SideItem::Remote(name.into())
    }

    fn actions(view: &GitView, item: &SideItem) -> Vec<Vec<(Action, bool)>> {
        view.menu_groups(item)
            .into_iter()
            .map(|g| g.into_iter().map(|e| (e.action, e.enabled)).collect())
            .collect()
    }

    fn open(view: &mut GitView, item: SideItem) {
        let _ = view.update(Msg::Menu(MenuMsg::OpenAt(Point::new(10.0, 10.0))));
        assert!(!view.menu_open());
        let _ = view.update(Msg::Menu(MenuMsg::Target(item)));
        assert!(view.menu_open());
    }

    #[test]
    fn another_branch_offers_what_brings_it_into_the_current_one() {
        use Action::*;
        let view = view();
        let on = |list: &[Action]| list.iter().map(|a| (*a, true)).collect::<Vec<_>>();
        assert_eq!(
            actions(&view, &remote("origin/main")),
            [
                on(&[Checkout]),
                on(&[Pull]),
                on(&[Merge, Rebase, InteractiveRebase]),
                on(&[PullRequest, NewBranch, NewTag]),
                on(&[Delete]),
                on(&[CopyName]),
            ]
        );
        assert_eq!(
            actions(&view, &local("feat/menu")),
            [
                on(&[Checkout]),
                on(&[Push, PullRequest]),
                on(&[Merge, Rebase, InteractiveRebase]),
                on(&[NewBranch, NewTag]),
                on(&[Tracking, Rename, Delete]),
                on(&[CopyName]),
            ]
        );
        let labels: Vec<String> = view
            .menu_groups(&remote("origin/main"))
            .into_iter()
            .flatten()
            .map(|e| e.label)
            .collect();
        assert!(labels.contains(&"Rebase de 'dev' sobre 'origin/main'...".to_string()));
    }

    #[test]
    fn the_current_branch_cannot_be_deleted_or_checked_out() {
        use Action::*;
        let mut view = view();
        let groups = actions(&view, &local("dev"));
        assert_eq!(groups[0], [(Checkout, false)]);
        assert_eq!(
            groups[1],
            [
                (FastForward, false),
                (Pull, true),
                (Push, true),
                (PullRequest, true)
            ]
        );
        assert_eq!(
            groups[3],
            [(Tracking, true), (Rename, true), (Delete, false)]
        );
        assert!(!groups.iter().flatten().any(|(a, _)| *a == Merge));
        // So avanca quem esta atras e nao tem commits proprios.
        view.refs.locals[0].behind = 2;
        assert_eq!(actions(&view, &local("dev"))[1][0], (FastForward, true));
        view.refs.locals[0].ahead = 1;
        assert_eq!(actions(&view, &local("dev"))[1][0], (FastForward, false));
        // O atalho nao passa por cima do que esta apagado.
        view.side_item = Some(local("dev"));
        let _ = view.update(Msg::BranchShortcut(Delete));
        assert!(view.dialog.is_none());
    }

    #[test]
    fn without_a_branch_or_a_remote_the_menu_shrinks() {
        let mut view = view();
        view.refs.head_branch = None;
        view.refs.locals[0].is_head = false;
        view.refs.remotes.clear();
        view.refs.remote_names.clear();
        let all: Vec<Action> = actions(&view, &local("feat/menu"))
            .into_iter()
            .flatten()
            .map(|(a, _)| a)
            .collect();
        assert_eq!(
            all,
            [
                Action::Checkout,
                Action::NewBranch,
                Action::NewTag,
                Action::Rename,
                Action::Delete,
                Action::CopyName
            ]
        );
        // Com uma operacao rodando, so o que nao mexe no repositorio.
        view.busy = Some("...".into());
        assert!(actions(&view, &local("feat/menu"))
            .into_iter()
            .flatten()
            .all(|(a, enabled)| enabled == (a == Action::CopyName)));
    }

    #[test]
    fn actions_open_the_right_dialog_for_the_right_branch() {
        let mut view = view();
        open(&mut view, remote("origin/feat/a"));
        assert_eq!(view.side_item, Some(remote("origin/feat/a")));
        let _ = view.update(Msg::Menu(MenuMsg::Run(Action::Pull)));
        assert_eq!(
            view.dialog,
            Some(Dialog::Pull {
                rebase: false,
                from: Some(("origin".into(), "feat/a".into())),
            })
        );
        assert!(!view.menu_open());

        // Com a janela aberta, o botao direito nao abre outro menu.
        let _ = view.update(Msg::Menu(MenuMsg::OpenAt(Point::ORIGIN)));
        let _ = view.update(Msg::Menu(MenuMsg::Target(local("feat/menu"))));
        assert!(!view.menu_open());
        let _ = view.update(Msg::CloseDialog);

        open(&mut view, local("feat/menu"));
        let _ = view.update(Msg::Menu(MenuMsg::Run(Action::Rename)));
        assert_eq!(
            view.dialog,
            Some(Dialog::RenameBranch {
                from: "feat/menu".into(),
                name: "feat/menu".into(),
            })
        );

        // Sem a branch no remoto, primeiro o envio.
        let _ = view.update(Msg::CloseDialog);
        open(&mut view, local("feat/menu"));
        let _ = view.update(Msg::Menu(MenuMsg::Run(Action::PullRequest)));
        assert_eq!(
            view.dialog,
            Some(Dialog::Push {
                force: false,
                branch: Some("feat/menu".into()),
            })
        );

        for (item, op) in [
            (
                local("feat/menu"),
                Op::DeleteBranch {
                    name: "feat/menu".into(),
                    force: false,
                },
            ),
            (
                remote("origin/main"),
                Op::DeleteRemoteBranch("origin/main".into()),
            ),
        ] {
            let _ = view.update(Msg::CloseDialog);
            open(&mut view, item);
            let _ = view.update(Msg::Menu(MenuMsg::Run(Action::Delete)));
            assert!(
                matches!(&view.dialog, Some(Dialog::Confirm(Confirm { op: asked, danger: true, .. })) if *asked == op)
            );
        }
    }

    #[test]
    fn the_keyboard_walks_the_menu_and_the_tracking_list() {
        let mut view = view();
        let press = |view: &mut GitView, key| {
            let _ = view.update(Msg::Menu(MenuMsg::Key(key)));
        };
        open(&mut view, local("dev"));
        // O checkout e o avanco estao apagados: a primeira linha viva e a de puxar.
        press(&mut view, MenuKey::Down);
        assert_eq!(view.branch_menu.as_ref().unwrap().focus, Some(2));
        // Para cima da a volta pelo fim: copiar, renomear (apagar esta apagado) e acompanhar.
        press(&mut view, MenuKey::Up);
        press(&mut view, MenuKey::Up);
        press(&mut view, MenuKey::Up);
        assert_eq!(view.branch_menu.as_ref().unwrap().focus, Some(7));
        press(&mut view, MenuKey::Right);
        assert_eq!(view.branch_menu.as_ref().unwrap().tracking, Some(Some(0)));
        assert_eq!(
            view.tracking_choices(&local("dev")),
            [
                None,
                Some("origin/dev"),
                Some("origin/feat/a"),
                Some("origin/main")
            ]
        );
        press(&mut view, MenuKey::Escape);
        assert!(view.menu_open());
        press(&mut view, MenuKey::Escape);
        assert!(!view.menu_open());

        open(&mut view, remote("origin/main"));
        press(&mut view, MenuKey::Shortcut(Action::NewTag));
        assert_eq!(
            view.dialog,
            Some(Dialog::NewTag {
                name: String::new(),
                at: "abcdef1".into(),
            })
        );
    }

    #[test]
    fn a_branch_that_disappears_closes_its_menu() {
        let mut view = view();
        open(&mut view, remote("origin/main"));
        view.refs.remotes.retain(|b| b.name != "origin/main");
        assert!(!view.menu_open());
        assert!(!view.branch_selected());
    }

    #[test]
    fn the_shortcuts_are_the_ones_shown() {
        let key = |c: &str| Key::Character(c.into());
        let both = Modifiers::COMMAND | Modifiers::SHIFT;
        for (k, modified, modifiers, action) in [
            (key("l"), key("L"), both, Action::Pull),
            (key("b"), key("B"), both, Action::NewBranch),
            (key("g"), key("G"), both, Action::NewTag),
            (key("c"), key("c"), Modifiers::COMMAND, Action::CopyName),
            (
                Key::Named(Named::F2),
                Key::Named(Named::F2),
                Modifiers::empty(),
                Action::Rename,
            ),
            (
                Key::Named(Named::Delete),
                Key::Named(Named::Delete),
                Modifiers::empty(),
                Action::Delete,
            ),
        ] {
            assert_eq!(shortcut(&k, &modified, modifiers), Some(action));
            assert!(action.keys().is_some());
        }
        assert_eq!(shortcut(&key("c"), &key("C"), both), None);
        assert_eq!(shortcut(&key("b"), &key("b"), Modifiers::COMMAND), None);
        assert_eq!(shortcut(&key("c"), &key("c"), Modifiers::empty()), None);
    }

    #[test]
    fn the_cards_stay_inside_the_window() {
        let window = Size::new(1000.0, 600.0);
        let size = Size::new(300.0, 400.0);
        assert_eq!(
            place(Point::new(20.0, 30.0), size, window),
            Point::new(20.0, 30.0)
        );
        assert_eq!(
            place(Point::new(990.0, 590.0), size, window),
            Point::new(692.0, 192.0)
        );
        let entry = |action| Entry {
            action,
            label: String::new(),
            enabled: true,
        };
        let groups = [
            vec![entry(Action::Checkout)],
            vec![entry(Action::Tracking), entry(Action::Rename)],
        ];
        assert_eq!(
            heights(&groups, 2),
            (2.0 * EDGE + 3.0 * ROW + DIVIDER, EDGE + 2.0 * ROW + DIVIDER)
        );
    }
}

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use iced::event::{self, Event};
use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, mouse_area, pane_grid, row,
    scrollable, stack, text, text_input, vertical_rule,
};
use iced::{window, Alignment, Element, Length, Padding, Subscription, Task, Theme};
use orbit_core::{
    BlockId, BlockStatus, CommandBlock, Session, SessionId, SessionKind, Workspace, WorkspaceId,
};
use orbit_pty::{LocalPtySession, Osc133Event, PtyEvent, PtyWaker, ShellConfig};
use orbit_term::{encode_paste, GridSize, TermEvent};

use crate::palette::{Command, CommandPalette};
use crate::shortcuts::{match_shortcut, AppShortcut};
use crate::tabs::{resolve_tab_title, TabId, TabManager, TerminalTab};
use crate::terminal::{TerminalEvent, TerminalSession, TerminalWidget, FONT_REGULAR};
use crate::theme;

#[derive(Debug, Clone)]
pub enum Message {
    SelectWorkspace(WorkspaceId),
    AddWorkspace,
    SelectSession(SessionId),
    NewSession(SessionKind),

    // Tabs & Splits
    NewTab,
    SelectTab(TabId),
    CloseTab(TabId),
    SplitVertical,
    SplitHorizontal,
    FocusPane(pane_grid::Pane),
    ResizePane(pane_grid::ResizeEvent),
    ClosePane(pane_grid::Pane),

    // Global Shortcuts & Command Palette
    Shortcut(AppShortcut),
    ExecuteCommand(Command),
    PaletteOpen,
    PaletteClose,
    PaletteQueryChanged(String),
    PaletteMoveSelection(isize),
    PaletteExecuteSelected,
    WindowFocusChanged(bool),
    Noop,

    // Blocks Mode
    ToggleBlocksMode,
    SelectPrevBlock(SessionId),
    SelectNextBlock(SessionId),
    CopyBlockCommand(SessionId, BlockId),
    CopyBlockOutput(SessionId, BlockId),
    RerunBlock(SessionId, BlockId),

    // Terminal & PTY
    Terminal(SessionId, TerminalEvent),
    ClipboardPaste(SessionId, Option<String>),
    SendInterrupt,
    ClearTerminal,
    PtyWakeupReady(mpsc::UnboundedSender<()>),
    PollPty,
}

pub struct OrbitApp {
    workspaces: Vec<Workspace>,
    active_workspace: WorkspaceId,
    workspace_tabs: HashMap<WorkspaceId, TabManager>,
    ptys: HashMap<SessionId, LocalPtySession>,
    terminals: HashMap<SessionId, TerminalSession>,
    session_status: HashMap<SessionId, String>,
    session_titles: HashMap<SessionId, String>,
    session_shells: HashMap<SessionId, String>,
    last_grid_size: GridSize,
    window_focused: bool,
    workspace_counter: usize,
    session_counter: usize,
    blocks_mode: bool,
    block_notice: Option<String>,
    palette: CommandPalette,
    pty_wakeup_tx: Arc<Mutex<Option<mpsc::UnboundedSender<()>>>>,
}

impl OrbitApp {
    pub fn new() -> (Self, Task<Message>) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let default_name = cwd
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Local")
            .to_string();

        let mut workspace = Workspace::new(default_name, cwd.clone());
        let session_id = workspace.add_session("Shell 1", SessionKind::Shell);
        let workspace_id = workspace.id;

        let (tabs, _) = TabManager::with_initial_tab(session_id, "Shell 1");
        let mut workspace_tabs = HashMap::new();
        workspace_tabs.insert(workspace_id, tabs);

        let mut app = Self {
            workspaces: vec![workspace],
            active_workspace: workspace_id,
            workspace_tabs,
            ptys: HashMap::new(),
            terminals: HashMap::new(),
            session_status: HashMap::new(),
            session_titles: HashMap::new(),
            session_shells: HashMap::new(),
            last_grid_size: GridSize::new(115, 36),
            window_focused: true,
            workspace_counter: 1,
            session_counter: 1,
            blocks_mode: true,
            block_notice: None,
            palette: CommandPalette::new(),
            pty_wakeup_tx: Arc::new(Mutex::new(None)),
        };

        app.init_session_runtime(session_id, cwd);
        app.sync_terminal_focus();
        (app, Task::none())
    }

    pub fn theme(&self) -> Theme {
        theme::orbit_theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let pty_sub = Subscription::run(pty_wakeup_stream);
        let event_sub = if self.palette.is_open() {
            event::listen_with(listen_palette_events)
        } else {
            event::listen_with(listen_app_events)
        };
        Subscription::batch([pty_sub, event_sub])
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectWorkspace(workspace_id) => {
                if self.workspaces.iter().any(|w| w.id == workspace_id) {
                    self.active_workspace = workspace_id;
                    self.sync_terminal_focus();
                }
            }
            Message::AddWorkspace => {
                self.add_workspace();
            }
            Message::SelectSession(session_id) => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.focus_session(session_id);
                }
                self.sync_terminal_focus();
            }
            Message::NewSession(kind) => {
                self.open_new_tab(kind);
            }
            Message::NewTab => {
                self.open_new_tab(SessionKind::Shell);
            }
            Message::SelectTab(tab_id) => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.select_tab(tab_id);
                }
                self.sync_terminal_focus();
            }
            Message::CloseTab(tab_id) => {
                self.close_tab(tab_id);
            }
            Message::SplitVertical => {
                self.split_active_pane(pane_grid::Axis::Vertical);
            }
            Message::SplitHorizontal => {
                self.split_active_pane(pane_grid::Axis::Horizontal);
            }
            Message::FocusPane(pane) => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.focus_pane(pane);
                }
                self.sync_terminal_focus();
            }
            Message::ResizePane(event) => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.resize_pane(event);
                }
            }
            Message::ClosePane(pane) => {
                self.close_pane(pane);
            }
            Message::Shortcut(shortcut) => {
                return self.handle_shortcut(shortcut);
            }
            Message::ExecuteCommand(command) => {
                return self.execute_command(command);
            }
            Message::PaletteOpen => {
                self.palette.open();
                self.sync_terminal_focus();
                return text_input::focus(self.palette.input_id());
            }
            Message::PaletteClose => {
                self.palette.close();
                self.sync_terminal_focus();
            }
            Message::PaletteQueryChanged(query) => {
                self.palette.set_query(query);
            }
            Message::PaletteMoveSelection(delta) => {
                self.palette.move_selection(delta);
            }
            Message::PaletteExecuteSelected => {
                if let Some(command) = self.palette.selected_command() {
                    return self.execute_command(command);
                }
                self.palette.close();
                self.sync_terminal_focus();
            }
            Message::WindowFocusChanged(focused) => {
                self.window_focused = focused;
                self.sync_terminal_focus();
            }
            Message::Noop => {}
            Message::ToggleBlocksMode => {
                self.toggle_blocks_mode();
            }
            Message::SelectPrevBlock(session_id) => {
                self.block_notice = None;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.select_prev_block();
                }
            }
            Message::SelectNextBlock(session_id) => {
                self.block_notice = None;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.select_next_block();
                }
            }
            Message::CopyBlockCommand(session_id, block_id) => {
                return self.copy_block_command(session_id, block_id);
            }
            Message::CopyBlockOutput(session_id, block_id) => {
                return self.copy_block_output(session_id, block_id);
            }
            Message::RerunBlock(session_id, block_id) => {
                self.rerun_block(session_id, block_id);
            }
            Message::Terminal(session_id, term_event) => {
                return self.handle_terminal_event(session_id, term_event);
            }
            Message::ClipboardPaste(session_id, Some(text)) => {
                if !text.is_empty() && self.terminals.contains_key(&session_id) {
                    let mode = self
                        .terminals
                        .get(&session_id)
                        .map(|t| t.emulator().mode())
                        .unwrap_or_default();
                    let payload = encode_paste(&text, mode);
                    if let Some(term) = self.terminals.get_mut(&session_id) {
                        term.scroll_to_bottom();
                        term.clear_selection();
                    }
                    self.write_to_pty(session_id, &payload);
                }
            }
            Message::ClipboardPaste(_, None) => {}
            Message::SendInterrupt => {
                self.send_interrupt_to_active();
            }
            Message::ClearTerminal => {
                self.clear_active_terminal();
            }
            Message::PtyWakeupReady(tx) => {
                if let Ok(mut slot) = self.pty_wakeup_tx.lock() {
                    *slot = Some(tx);
                }
                return self.drain_all_ptys();
            }
            Message::PollPty => {
                return self.drain_all_ptys();
            }
        }

        Task::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let sidebar = self.view_sidebar();
        let main_pane = self.view_main_pane();

        let base: Element<'_, Message> = row![sidebar, vertical_rule(1), main_pane]
            .height(Length::Fill)
            .width(Length::Fill)
            .into();

        if self.palette.is_open() {
            let backdrop = mouse_area(
                container(horizontal_space())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(theme::palette_backdrop),
            )
            .on_press(Message::PaletteClose);

            let overlay = container(self.view_command_palette())
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .padding(Padding {
                    top: 68.0,
                    right: 24.0,
                    bottom: 24.0,
                    left: 24.0,
                });

            stack![base, backdrop, overlay]
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        } else {
            base
        }
    }

    fn view_sidebar(&self) -> Element<'_, Message> {
        let active_session = self.active_session_id();

        let header = column![
            text("ORBIT").size(18).color(theme::TEXT_PRIMARY),
            text("LOCAL TERMINAL").size(11).color(theme::TEXT_MUTED),
        ]
        .spacing(2);

        let mut ws_list = column![].spacing(4);
        for ws in &self.workspaces {
            let active = ws.id == self.active_workspace;
            let tab_count = self
                .workspace_tabs
                .get(&ws.id)
                .map(TabManager::len)
                .unwrap_or(0);
            let label = format!("> {} ({tab_count})", ws.name);
            let btn = button(text(label).size(13))
                .width(Length::Fill)
                .padding([8, 10])
                .style(theme::nav_item_button(active))
                .on_press(Message::SelectWorkspace(ws.id));
            ws_list = ws_list.push(btn);
        }

        let add_ws_btn = button(text("+ Workspace").size(12))
            .width(Length::Fill)
            .padding([6, 10])
            .style(theme::secondary_button)
            .on_press(Message::AddWorkspace);

        let mut session_list = column![].spacing(4);
        if let Some(ws) = self.active_workspace() {
            for session in &ws.sessions {
                let active = Some(session.id) == active_session;
                let title = self.session_display_title(session.id, &session.title);
                let label = format!("[{}] {}", session.kind.badge(), title);
                let btn = button(text(label).size(13))
                    .width(Length::Fill)
                    .padding([8, 10])
                    .style(theme::nav_item_button(active))
                    .on_press(Message::SelectSession(session.id));
                session_list = session_list.push(btn);
            }
        }

        let new_session_row = row![
            button(text("+ Shell").size(12))
                .width(Length::Fill)
                .padding([6, 8])
                .style(theme::secondary_button)
                .on_press(Message::NewSession(SessionKind::Shell)),
            button(text("+ Agent").size(12))
                .width(Length::Fill)
                .padding([6, 8])
                .style(theme::secondary_button)
                .on_press(Message::NewSession(SessionKind::Agent)),
        ]
        .spacing(6);

        let content = column![
            header,
            horizontal_rule(1),
            text("WORKSPACES").size(11).color(theme::TEXT_MUTED),
            ws_list,
            add_ws_btn,
            horizontal_rule(1),
            text("SESSIONS").size(11).color(theme::TEXT_MUTED),
            scrollable(session_list).height(Length::Fill),
            new_session_row,
        ]
        .spacing(12)
        .padding(14)
        .height(Length::Fill);

        container(content)
            .width(Length::Fixed(240.0))
            .height(Length::Fill)
            .style(theme::sidebar_container)
            .into()
    }

    fn view_main_pane(&self) -> Element<'_, Message> {
        let tab_bar = self.view_tab_bar();
        let status_bar = self.view_status_bar();

        let body: Element<'_, Message> = if let Some(tab) = self.active_tab() {
            self.view_tab_panes(tab)
        } else {
            self.view_empty_state()
        };

        column![
            tab_bar,
            horizontal_rule(1),
            status_bar,
            horizontal_rule(1),
            container(body).height(Length::Fill).width(Length::Fill),
        ]
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
    }

    fn view_tab_bar(&self) -> Element<'_, Message> {
        let mut tabs_row = row![].spacing(6).align_y(Alignment::Center);

        if let Some(manager) = self.active_tabs() {
            let active_idx = manager.active_index();
            for (idx, tab) in manager.tabs().iter().enumerate() {
                let is_active = active_idx == Some(idx);
                let title = self.tab_display_title(tab);
                let pane_count = tab.pane_count();

                let mut label_row = row![text(title).size(12)]
                    .spacing(6)
                    .align_y(Alignment::Center);

                if pane_count > 1 {
                    label_row = label_row.push(
                        text(format!("[{pane_count}]"))
                            .size(11)
                            .color(theme::TEXT_MUTED),
                    );
                }

                let select_btn = button(label_row)
                    .padding([4, 8])
                    .style(theme::tab_select_button(is_active))
                    .on_press(Message::SelectTab(tab.id));

                let close_btn = button(text("x").size(11))
                    .padding([3, 6])
                    .style(theme::icon_ghost_button)
                    .on_press(Message::CloseTab(tab.id));

                let pill = container(
                    row![select_btn, close_btn]
                        .spacing(2)
                        .align_y(Alignment::Center),
                )
                .padding([2, 4])
                .style(theme::tab_pill_container(is_active));

                tabs_row = tabs_row.push(pill);
            }
        }

        let add_tab_btn = button(text("+").size(14))
            .padding([4, 10])
            .style(theme::secondary_button)
            .on_press(Message::NewTab);

        tabs_row = tabs_row.push(add_tab_btn);

        let tabs_scroll = scrollable(tabs_row)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .width(Length::Fill);

        let split_v_btn = button(text("Split V").size(11))
            .padding([5, 8])
            .style(theme::secondary_button)
            .on_press(Message::SplitVertical);

        let split_h_btn = button(text("Split H").size(11))
            .padding([5, 8])
            .style(theme::secondary_button)
            .on_press(Message::SplitHorizontal);

        let palette_btn = button(text("Ctrl+K").size(11))
            .padding([5, 8])
            .style(theme::secondary_button)
            .on_press(Message::PaletteOpen);

        let bar = row![tabs_scroll, split_v_btn, split_h_btn, palette_btn]
            .spacing(6)
            .align_y(Alignment::Center);

        container(bar)
            .padding([6, 12])
            .width(Length::Fill)
            .style(theme::tab_bar_container)
            .into()
    }

    fn view_status_bar(&self) -> Element<'_, Message> {
        let ws = self.active_workspace();
        let active_session_id = self.active_session_id();
        let session = active_session_id.and_then(|id| self.session_ref(id));
        let active_term = active_session_id.and_then(|id| self.terminals.get(&id));

        let ws_name = ws.map(|w| w.name.as_str()).unwrap_or("Local");
        let cwd_text = session
            .map(|s| s.cwd.display().to_string())
            .or_else(|| ws.map(|w| w.cwd.display().to_string()))
            .unwrap_or_else(|| ".".to_string());

        let header_title = match (active_session_id, session) {
            (Some(sid), Some(s)) => {
                let title = self.session_display_title(sid, &s.title);
                format!("{ws_name} / [{}] {title}", s.kind.badge())
            }
            _ => format!("{ws_name} / No active tab"),
        };

        let status_text = active_session_id
            .and_then(|id| self.session_status.get(&id).cloned())
            .unwrap_or_else(|| "Idle".to_string());
        let is_online = active_session_id
            .map(|id| self.ptys.contains_key(&id))
            .unwrap_or(false);
        let status_color = if is_online {
            theme::SUCCESS
        } else if active_session_id.is_some() {
            theme::DANGER
        } else {
            theme::TEXT_MUTED
        };

        let mut bar_row = row![
            column![
                text(header_title).size(13).color(theme::TEXT_PRIMARY),
                text(cwd_text).size(11).color(theme::TEXT_MUTED),
            ]
            .spacing(1),
            horizontal_space(),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if let Some(term) = active_term {
            let offset = term.emulator().display_offset();
            if offset > 0 {
                bar_row = bar_row.push(
                    container(text(format!("SCROLL -{offset}")).size(11))
                        .padding([3, 8])
                        .style(theme::status_badge(theme::WARNING)),
                );
            }
            if let Some(ref notice) = self.block_notice {
                bar_row = bar_row.push(
                    container(text(notice.as_str()).size(11))
                        .padding([3, 8])
                        .style(theme::status_badge(theme::SUCCESS)),
                );
            }
            if self.blocks_mode && term.is_alt_screen() {
                bar_row = bar_row.push(
                    container(text("RAW (ALT)").size(11))
                        .padding([3, 8])
                        .style(theme::status_badge(theme::WARNING)),
                );
            } else {
                let (mode_label, mode_color) = if self.blocks_mode {
                    ("BLOCKS", theme::ACCENT)
                } else {
                    ("RAW", theme::TEXT_MUTED)
                };
                bar_row = bar_row.push(
                    button(text(mode_label).size(11))
                        .padding([3, 8])
                        .style(theme::mode_badge_button(mode_color))
                        .on_press(Message::ToggleBlocksMode),
                );
            }
            let size = term.size();
            bar_row = bar_row.push(
                container(text(format!("{}x{}", size.cols, size.rows)).size(11))
                    .padding([3, 8])
                    .style(theme::status_badge(theme::TEXT_MUTED)),
            );
        }

        bar_row = bar_row.push(
            container(text(status_text).size(11))
                .padding([3, 8])
                .style(theme::status_badge(status_color)),
        );

        if active_session_id.is_some() {
            bar_row = bar_row
                .push(
                    button(text("Ctrl+C").size(11))
                        .padding([4, 9])
                        .style(theme::secondary_button)
                        .on_press(Message::SendInterrupt),
                )
                .push(
                    button(text("Clear").size(11))
                        .padding([4, 9])
                        .style(theme::secondary_button)
                        .on_press(Message::ClearTerminal),
                );
        }

        container(bar_row)
            .padding([7, 14])
            .width(Length::Fill)
            .style(theme::topbar_container)
            .into()
    }

    fn view_tab_panes<'a>(&'a self, tab: &'a TerminalTab) -> Element<'a, Message> {
        let multi_pane = tab.pane_count() > 1;
        let palette_open = self.palette.is_open();

        let grid = pane_grid::PaneGrid::new(&tab.panes, |pane, &session_id, _is_maximized| {
            let is_focused = pane == tab.focused_pane;
            let accepts_keyboard = is_focused && !palette_open;

            let body: Element<'a, Message> = if let Some(term) = self.terminals.get(&session_id) {
                let effective_blocks = self.blocks_mode && !term.is_alt_screen();
                let term_widget: Element<'a, Message> = TerminalWidget::new(
                    term,
                    accepts_keyboard,
                    self.blocks_mode,
                    Message::Terminal,
                )
                .into();

                if effective_blocks {
                    if let Some(block) = term.blocks().selected_block() {
                        column![self.view_block_bar(session_id, term, block), term_widget,]
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into()
                    } else {
                        term_widget
                    }
                } else {
                    term_widget
                }
            } else {
                container(text("Session closed").size(13).color(theme::TEXT_MUTED))
                    .padding(16)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            };

            let mut content = pane_grid::Content::new(body)
                .style(theme::pane_content_style(is_focused, multi_pane));

            if multi_pane {
                let fallback = self
                    .session_ref(session_id)
                    .map(|s| s.title.as_str())
                    .unwrap_or("Terminal");
                let title = self.session_display_title(session_id, fallback);
                let marker = if is_focused { "[ACTIVE]" } else { "" };

                let mut title_row = row![].spacing(6).align_y(Alignment::Center);
                if !marker.is_empty() {
                    title_row = title_row.push(text(marker).size(10).color(theme::ACCENT));
                }
                title_row = title_row.push(text(title).size(11).color(if is_focused {
                    theme::TEXT_PRIMARY
                } else {
                    theme::TEXT_MUTED
                }));

                let mut controls_row = row![].spacing(6).align_y(Alignment::Center);
                if let Some(term) = self.terminals.get(&session_id) {
                    let sz = term.size();
                    controls_row = controls_row.push(
                        text(format!("{}x{}", sz.cols, sz.rows))
                            .size(10)
                            .color(theme::TEXT_MUTED),
                    );
                }
                controls_row = controls_row.push(
                    button(text("x").size(11))
                        .padding([1, 6])
                        .style(theme::icon_ghost_button)
                        .on_press(Message::ClosePane(pane)),
                );

                let title_bar = pane_grid::TitleBar::new(title_row)
                    .controls(pane_grid::Controls::new(controls_row))
                    .padding([4, 8])
                    .style(theme::pane_header_container(is_focused));

                content = content.title_bar(title_bar);
            }

            content
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .spacing(if multi_pane { 4 } else { 0 })
        .on_click(Message::FocusPane)
        .on_resize(6, Message::ResizePane)
        .style(theme::pane_grid_style);

        container(grid)
            .padding(if multi_pane { 4 } else { 0 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_empty_state(&self) -> Element<'_, Message> {
        let card = container(
            column![
                text("No open terminal tabs")
                    .size(16)
                    .color(theme::TEXT_PRIMARY),
                text("Press Ctrl+T to open a new shell tab or Ctrl+K for commands.")
                    .size(12)
                    .color(theme::TEXT_MUTED),
                row![
                    button(text("+ New Tab (Ctrl+T)").size(13))
                        .padding([8, 14])
                        .style(theme::primary_button)
                        .on_press(Message::NewTab),
                    button(text("Commands (Ctrl+K)").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button)
                        .on_press(Message::PaletteOpen),
                ]
                .spacing(10),
            ]
            .spacing(14)
            .align_x(Alignment::Center),
        )
        .padding(28)
        .style(theme::empty_state_card);

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    }

    fn view_command_palette(&self) -> Element<'_, Message> {
        let items = self.palette.filtered_commands();
        let selected = self.palette.selected_index();

        let input = text_input("Search commands...", self.palette.query())
            .id(self.palette.input_id())
            .on_input(Message::PaletteQueryChanged)
            .on_submit(Message::PaletteExecuteSelected)
            .padding([10, 12])
            .size(14)
            .style(theme::command_input_style);

        let mut list = column![].spacing(4);
        if items.is_empty() {
            list = list.push(
                container(
                    text("No matching commands")
                        .size(13)
                        .color(theme::TEXT_MUTED),
                )
                .padding([16, 12])
                .width(Length::Fill),
            );
        } else {
            for (idx, desc) in items.iter().enumerate() {
                let is_selected = idx == selected;
                let mut item_row = row![
                    text(desc.category).size(11).color(theme::TEXT_MUTED),
                    text(desc.title).size(13).color(theme::TEXT_PRIMARY),
                    horizontal_space(),
                ]
                .spacing(10)
                .align_y(Alignment::Center);

                if let Some(shortcut) = desc.shortcut {
                    item_row = item_row.push(
                        container(text(shortcut).size(11).color(theme::TEXT_MUTED))
                            .padding([2, 6])
                            .style(theme::shortcut_badge),
                    );
                }

                let btn = button(item_row)
                    .width(Length::Fill)
                    .padding([8, 10])
                    .style(theme::palette_item_button(is_selected))
                    .on_press(Message::ExecuteCommand(desc.command));

                list = list.push(btn);
            }
        }

        let footer = row![
            text("Up/Down: Navigate").size(11).color(theme::TEXT_MUTED),
            text("Enter: Run").size(11).color(theme::TEXT_MUTED),
            text("Esc: Close").size(11).color(theme::TEXT_MUTED),
            horizontal_space(),
            text(format!("{} commands", items.len()))
                .size(11)
                .color(theme::TEXT_MUTED),
        ]
        .spacing(14)
        .align_y(Alignment::Center);

        let card = container(
            column![
                input,
                horizontal_rule(1),
                scrollable(list).height(Length::Shrink).width(Length::Fill),
                horizontal_rule(1),
                footer,
            ]
            .spacing(10),
        )
        .padding(14)
        .width(Length::Fixed(540.0))
        .max_height(430.0)
        .style(theme::palette_card);

        // Absorb clicks on empty card padding so they don't hit the close backdrop behind it.
        mouse_area(card).on_press(Message::Noop).into()
    }

    fn view_block_bar<'a>(
        &'a self,
        session_id: SessionId,
        term: &'a TerminalSession,
        block: &'a CommandBlock,
    ) -> Element<'a, Message> {
        let total = term.blocks().blocks().len();
        let idx = term.blocks().selected_index().unwrap_or(0);
        let status_color = match block.status {
            BlockStatus::Succeeded => theme::SUCCESS,
            BlockStatus::Failed(_) => theme::DANGER,
            BlockStatus::Running | BlockStatus::Pending => theme::ACCENT,
        };
        let status_label = block.status.label();
        let duration_label = block.format_duration(Utc::now());
        let cmd_preview = truncate_single_line(&block.command, 56);

        let prev_btn = button(text("<").size(11))
            .padding([2, 6])
            .style(theme::block_action_button)
            .on_press(Message::SelectPrevBlock(session_id));

        let next_btn = button(text(">").size(11))
            .padding([2, 6])
            .style(theme::block_action_button)
            .on_press(Message::SelectNextBlock(session_id));

        let mut bar = row![
            prev_btn,
            next_btn,
            text(format!("{}/{total}", idx + 1))
                .size(11)
                .color(theme::TEXT_MUTED),
            container(text(status_label).size(10))
                .padding([2, 6])
                .style(theme::status_badge(status_color)),
            text(cmd_preview)
                .size(12)
                .font(FONT_REGULAR)
                .color(theme::TEXT_PRIMARY),
            horizontal_space(),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        if let Some(ref cwd) = block.cwd {
            let short = shorten_cwd(cwd);
            if !short.is_empty() {
                bar = bar.push(text(short).size(11).color(theme::TEXT_MUTED));
            }
        }

        bar = bar
            .push(text(duration_label).size(11).color(theme::TEXT_MUTED))
            .push(
                button(text("Copy Cmd").size(11))
                    .padding([3, 7])
                    .style(theme::block_action_button)
                    .on_press(Message::CopyBlockCommand(session_id, block.id)),
            )
            .push(
                button(text("Copy Out").size(11))
                    .padding([3, 7])
                    .style(theme::block_action_button)
                    .on_press(Message::CopyBlockOutput(session_id, block.id)),
            )
            .push(
                button(text("Rerun").size(11))
                    .padding([3, 7])
                    .style(theme::block_action_button)
                    .on_press(Message::RerunBlock(session_id, block.id)),
            );

        container(bar)
            .padding([5, 10])
            .width(Length::Fill)
            .style(theme::block_bar_container(status_color))
            .into()
    }

    fn handle_shortcut(&mut self, shortcut: AppShortcut) -> Task<Message> {
        match shortcut {
            AppShortcut::ToggleCommandPalette => {
                if self.palette.toggle() {
                    self.sync_terminal_focus();
                    return text_input::focus(self.palette.input_id());
                }
                self.sync_terminal_focus();
                Task::none()
            }
            AppShortcut::NewTab => self.execute_command(Command::NewTab),
            AppShortcut::ClosePane => self.execute_command(Command::ClosePane),
            AppShortcut::SplitVertical => self.execute_command(Command::SplitVertical),
            AppShortcut::SplitHorizontal => self.execute_command(Command::SplitHorizontal),
            AppShortcut::NextTab => self.execute_command(Command::NextTab),
            AppShortcut::PrevTab => self.execute_command(Command::PrevTab),
            AppShortcut::ToggleBlocksMode => self.execute_command(Command::ToggleBlocksMode),
            AppShortcut::SelectPrevBlock => {
                if self.active_effective_blocks_mode() {
                    return self.execute_command(Command::SelectPrevBlock);
                }
                Task::none()
            }
            AppShortcut::SelectNextBlock => {
                if self.active_effective_blocks_mode() {
                    return self.execute_command(Command::SelectNextBlock);
                }
                Task::none()
            }
            AppShortcut::SelectTab(index) => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.select_tab_index(index);
                }
                self.sync_terminal_focus();
                Task::none()
            }
        }
    }

    fn execute_command(&mut self, command: Command) -> Task<Message> {
        if self.palette.is_open() {
            self.palette.close();
        }

        let mut task = Task::none();
        match command {
            Command::NewTab => self.open_new_tab(SessionKind::Shell),
            Command::ClosePane => self.close_focused_pane(),
            Command::SplitVertical => self.split_active_pane(pane_grid::Axis::Vertical),
            Command::SplitHorizontal => self.split_active_pane(pane_grid::Axis::Horizontal),
            Command::NextTab => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.next_tab();
                }
            }
            Command::PrevTab => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.prev_tab();
                }
            }
            Command::FocusNextPane => {
                if let Some(tabs) = self.active_tabs_mut() {
                    tabs.focus_next_pane();
                }
            }
            Command::ToggleBlocksMode => self.toggle_blocks_mode(),
            Command::SelectPrevBlock => {
                if let Some(sid) = self.active_session_id() {
                    self.block_notice = None;
                    if let Some(term) = self.terminals.get_mut(&sid) {
                        term.select_prev_block();
                    }
                }
            }
            Command::SelectNextBlock => {
                if let Some(sid) = self.active_session_id() {
                    self.block_notice = None;
                    if let Some(term) = self.terminals.get_mut(&sid) {
                        term.select_next_block();
                    }
                }
            }
            Command::CopyBlockCmd => {
                if let Some((sid, bid)) = self.active_selected_block_ids() {
                    task = self.copy_block_command(sid, bid);
                }
            }
            Command::CopyBlockOutput => {
                if let Some((sid, bid)) = self.active_selected_block_ids() {
                    task = self.copy_block_output(sid, bid);
                }
            }
            Command::RerunBlock => {
                if let Some((sid, bid)) = self.active_selected_block_ids() {
                    self.rerun_block(sid, bid);
                }
            }
            Command::ClearTerminal => self.clear_active_terminal(),
            Command::SendInterrupt => self.send_interrupt_to_active(),
            Command::NewWorkspace => self.add_workspace(),
        }

        self.sync_terminal_focus();
        task
    }

    fn toggle_blocks_mode(&mut self) {
        self.blocks_mode = !self.blocks_mode;
        self.block_notice = None;
        for term in self.terminals.values_mut() {
            term.invalidate_cache();
        }
    }

    fn active_effective_blocks_mode(&self) -> bool {
        if !self.blocks_mode {
            return false;
        }
        self.active_session_id()
            .and_then(|sid| self.terminals.get(&sid))
            .map(|t| !t.is_alt_screen())
            .unwrap_or(false)
    }

    fn active_selected_block_ids(&self) -> Option<(SessionId, BlockId)> {
        let sid = self.active_session_id()?;
        let bid = self.terminals.get(&sid)?.blocks().selected_block()?.id;
        Some((sid, bid))
    }

    fn copy_block_command(&mut self, session_id: SessionId, block_id: BlockId) -> Task<Message> {
        if let Some(cmd) = self
            .terminals
            .get(&session_id)
            .and_then(|t| t.block_command(block_id))
        {
            self.block_notice = Some("Copied command".to_string());
            return iced::clipboard::write(cmd);
        }
        Task::none()
    }

    fn copy_block_output(&mut self, session_id: SessionId, block_id: BlockId) -> Task<Message> {
        if let Some(output) = self
            .terminals
            .get(&session_id)
            .and_then(|t| t.extract_block_output(block_id))
        {
            if output.is_empty() {
                self.block_notice = Some("Block has no output".to_string());
                return Task::none();
            }
            self.block_notice = Some("Copied output".to_string());
            return iced::clipboard::write(output);
        }
        Task::none()
    }

    fn rerun_block(&mut self, session_id: SessionId, block_id: BlockId) {
        let Some(cmd) = self
            .terminals
            .get(&session_id)
            .and_then(|t| t.block_command(block_id))
        else {
            return;
        };

        if let Some(term) = self.terminals.get_mut(&session_id) {
            term.scroll_to_bottom();
            term.clear_selection();
        }

        if let Some(pty) = self.ptys.get(&session_id) {
            if let Err(err) = pty.send_command(&cmd) {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    let _ = term.feed(format!("\r\n[pty write error] {err}\r\n").as_bytes());
                }
            } else {
                self.block_notice = Some("Rerunning command".to_string());
            }
        }
    }

    fn add_workspace(&mut self) {
        self.workspace_counter += 1;
        self.session_counter += 1;
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let fallback_title = format!("Shell {}", self.session_counter);
        let mut ws = Workspace::new(format!("Workspace {}", self.workspace_counter), cwd.clone());
        let session_id = ws.add_session(fallback_title.clone(), SessionKind::Shell);
        let ws_id = ws.id;
        self.workspaces.push(ws);

        let (tabs, _) = TabManager::with_initial_tab(session_id, fallback_title);
        self.workspace_tabs.insert(ws_id, tabs);
        self.active_workspace = ws_id;

        self.init_session_runtime(session_id, cwd);
        self.sync_terminal_focus();
    }

    fn create_session_in_active_workspace(
        &mut self,
        kind: SessionKind,
    ) -> Option<(SessionId, String)> {
        self.session_counter += 1;
        let index = self.session_counter;
        let title = match kind {
            SessionKind::Shell => format!("Shell {index}"),
            SessionKind::Agent => format!("Agent {index}"),
        };

        let (session_id, cwd) = {
            let ws = self.active_workspace_mut()?;
            let cwd = ws.cwd.clone();
            let id = ws.add_session(title.clone(), kind);
            (id, cwd)
        };

        self.init_session_runtime(session_id, cwd);
        Some((session_id, title))
    }

    fn open_new_tab(&mut self, kind: SessionKind) {
        let Some((session_id, fallback_title)) = self.create_session_in_active_workspace(kind)
        else {
            return;
        };

        let ws_id = self.active_workspace;
        let tabs = self.workspace_tabs.entry(ws_id).or_default();
        tabs.open_tab(session_id, fallback_title);
        self.sync_terminal_focus();
    }

    fn split_active_pane(&mut self, axis: pane_grid::Axis) {
        let has_active_tab = self
            .active_tabs()
            .and_then(TabManager::active_tab)
            .is_some();

        if !has_active_tab {
            self.open_new_tab(SessionKind::Shell);
            return;
        }

        let Some((session_id, _)) = self.create_session_in_active_workspace(SessionKind::Shell)
        else {
            return;
        };

        let split_ok = self
            .active_tabs_mut()
            .and_then(|tabs| tabs.split_focused(axis, session_id))
            .is_some();

        if !split_ok {
            self.cleanup_sessions(&[session_id]);
        }

        self.sync_terminal_focus();
    }

    fn close_focused_pane(&mut self) {
        let outcome = self
            .active_tabs_mut()
            .and_then(TabManager::close_focused_pane);
        if let Some(outcome) = outcome {
            self.cleanup_sessions(&outcome.closed_sessions);
            self.sync_terminal_focus();
        }
    }

    fn close_pane(&mut self, pane: pane_grid::Pane) {
        let outcome = self
            .active_tabs_mut()
            .and_then(|tabs| tabs.close_pane_in_active_tab(pane));
        if let Some(outcome) = outcome {
            self.cleanup_sessions(&outcome.closed_sessions);
            self.sync_terminal_focus();
        }
    }

    fn close_tab(&mut self, tab_id: TabId) {
        let outcome = self
            .active_tabs_mut()
            .and_then(|tabs| tabs.close_tab(tab_id));
        if let Some(outcome) = outcome {
            self.cleanup_sessions(&outcome.closed_sessions);
            self.sync_terminal_focus();
        }
    }

    fn close_exited_session(&mut self, session_id: SessionId) {
        let mut closed = Vec::new();
        for tabs in self.workspace_tabs.values_mut() {
            if let Some(outcome) = tabs.close_session(session_id) {
                closed.extend(outcome.closed_sessions);
                break;
            }
        }
        if !closed.contains(&session_id) {
            closed.push(session_id);
        }
        self.cleanup_sessions(&closed);
        self.sync_terminal_focus();
    }

    fn cleanup_sessions(&mut self, session_ids: &[SessionId]) {
        for &sid in session_ids {
            if let Some(pty) = self.ptys.remove(&sid) {
                pty.close();
            }
            self.terminals.remove(&sid);
            self.session_status.remove(&sid);
            self.session_titles.remove(&sid);
            self.session_shells.remove(&sid);
            for ws in &mut self.workspaces {
                if ws.remove_session(sid).is_some() {
                    break;
                }
            }
        }
    }

    fn send_interrupt_to_active(&mut self) {
        if let Some(session_id) = self.active_session_id() {
            if let Some(pty) = self.ptys.get(&session_id) {
                let _ = pty.send_interrupt();
            }
        }
    }

    fn clear_active_terminal(&mut self) {
        let Some(session_id) = self.active_session_id() else {
            return;
        };
        if let Some(term) = self.terminals.get_mut(&session_id) {
            term.clear();
        }
        if let Some(session) = self.session_mut(session_id) {
            session.clear_blocks();
        }
        self.write_to_pty(session_id, &[0x0c]);
    }

    fn handle_terminal_event(
        &mut self,
        session_id: SessionId,
        event: TerminalEvent,
    ) -> Task<Message> {
        match event {
            TerminalEvent::Input(bytes) => {
                self.block_notice = None;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.scroll_to_bottom();
                    term.clear_selection();
                }
                self.write_to_pty(session_id, &bytes);
            }
            TerminalEvent::Copy => {
                if let Some(text) = self
                    .terminals
                    .get(&session_id)
                    .and_then(|t| t.selection_text())
                {
                    return iced::clipboard::write(text);
                }
            }
            TerminalEvent::Paste => {
                return iced::clipboard::read()
                    .map(move |text| Message::ClipboardPaste(session_id, text));
            }
            TerminalEvent::Resize { cols, rows } => {
                if Some(session_id) == self.active_session_id() {
                    self.last_grid_size = GridSize::new(cols, rows);
                }
                self.resize_session(session_id, cols, rows);
            }
            TerminalEvent::Scroll(scroll) => {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.scroll_display(scroll);
                }
            }
            TerminalEvent::SelectionStart { col, row, side, ty } => {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.start_selection(col, row, side, ty);
                }
            }
            TerminalEvent::SelectionUpdate { col, row, side } => {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.update_selection(col, row, side);
                }
            }
            TerminalEvent::SelectionClear => {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.clear_selection();
                }
            }
            TerminalEvent::SelectBlockAtLine(abs_line) => {
                self.block_notice = None;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.select_block_at_abs_line(abs_line);
                }
            }
        }
        Task::none()
    }

    fn sync_terminal_focus(&mut self) {
        let focused_session = if self.window_focused && !self.palette.is_open() {
            self.active_session_id()
        } else {
            None
        };

        for (&sid, term) in &mut self.terminals {
            term.set_focused(Some(sid) == focused_session);
        }
    }

    fn resize_session(&mut self, session_id: SessionId, cols: u16, rows: u16) {
        let changed = self
            .terminals
            .get_mut(&session_id)
            .map(|t| t.resize(cols, rows))
            .unwrap_or(false);
        if changed {
            if let Some(pty) = self.ptys.get(&session_id) {
                let _ = pty.resize(cols, rows);
            }
        }
    }

    fn init_session_runtime(&mut self, session_id: SessionId, cwd: PathBuf) {
        let size = self.last_grid_size;
        let term = TerminalSession::new(session_id, size.cols, size.rows);
        self.terminals.insert(session_id, term);

        let config = ShellConfig::for_cwd(cwd).with_size(size.cols, size.rows);
        let waker = self.make_pty_waker();

        match LocalPtySession::spawn_with_waker(config, Some(waker)) {
            Ok(pty) => {
                let shell = pty.shell_name().to_string();
                self.session_shells.insert(session_id, shell.clone());
                self.session_status
                    .insert(session_id, format!("Connected ({shell})"));
                self.ptys.insert(session_id, pty);
            }
            Err(err) => {
                self.session_status
                    .insert(session_id, "PTY error".to_string());
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    let _ = term.feed(format!("[spawn error] {err}\r\n").as_bytes());
                }
                if let Some(session) = self.session_mut(session_id) {
                    session.append_output(&format!("[spawn error] {err}\n"));
                    session.finish_active_block(Some(1));
                }
            }
        }
    }

    fn make_pty_waker(&self) -> PtyWaker {
        let tx_slot = Arc::clone(&self.pty_wakeup_tx);
        Arc::new(move || {
            if let Ok(slot) = tx_slot.lock() {
                if let Some(ref tx) = *slot {
                    let _ = tx.unbounded_send(());
                }
            }
        })
    }

    fn write_to_pty(&mut self, session_id: SessionId, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(pty) = self.ptys.get(&session_id) {
            if let Err(err) = pty.write_bytes(bytes) {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    let _ = term.feed(format!("\r\n[pty write error] {err}\r\n").as_bytes());
                }
            }
        }
    }

    fn drain_all_ptys(&mut self) -> Task<Message> {
        let ids: Vec<SessionId> = self.ptys.keys().copied().collect();
        let mut exited_sessions = Vec::new();
        let mut tasks: Vec<Task<Message>> = Vec::new();

        for session_id in ids {
            let events = if let Some(pty) = self.ptys.get(&session_id) {
                pty.drain_events()
            } else {
                Vec::new()
            };

            if events.is_empty() {
                continue;
            }

            let mut raw_bytes = Vec::new();
            let mut term_writebacks: Vec<Vec<u8>> = Vec::new();

            for ev in events {
                match ev {
                    PtyEvent::Output(chunk) => {
                        raw_bytes.extend_from_slice(&chunk);
                    }
                    PtyEvent::Osc133(osc_event) => {
                        // Feed OSC 133 events in parallel to orbit-core blocks (used by M2).
                        if let Some(session) = self.session_mut(session_id) {
                            apply_osc133_to_session(session, osc_event);
                        }
                    }
                    PtyEvent::Error(msg) => {
                        raw_bytes
                            .extend_from_slice(format!("\r\n[pty error] {msg}\r\n").as_bytes());
                        if let Some(session) = self.session_mut(session_id) {
                            session.append_output(&format!("\n[pty error] {msg}\n"));
                            session.finish_active_block(Some(1));
                        }
                    }
                    PtyEvent::Exited => {
                        if let Some(session) = self.session_mut(session_id) {
                            session.finish_active_block(None);
                        }
                        exited_sessions.push(session_id);
                    }
                }
            }

            if !raw_bytes.is_empty() {
                let mut updated_cwd: Option<String> = None;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    let feed_res = term.feed(&raw_bytes);
                    updated_cwd = feed_res.cwd_changed;
                    for term_ev in feed_res.term_events {
                        match term_ev {
                            TermEvent::PtyWrite(reply) => term_writebacks.push(reply),
                            TermEvent::ClipboardStore(text) => {
                                tasks.push(iced::clipboard::write(text));
                            }
                            TermEvent::Title(title) => {
                                self.session_titles.insert(session_id, title);
                            }
                            TermEvent::ResetTitle => {
                                self.session_titles.remove(&session_id);
                            }
                            TermEvent::Bell => {}
                        }
                    }
                }
                if let Some(new_cwd) = updated_cwd {
                    if let Some(session) = self.session_mut(session_id) {
                        session.cwd = PathBuf::from(new_cwd);
                    }
                }
            }

            for reply in term_writebacks {
                self.write_to_pty(session_id, &reply);
            }
        }

        // Automatically close panes whose shell process exited cleanly.
        for id in exited_sessions {
            self.close_exited_session(id);
        }

        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    fn tab_display_title(&self, tab: &TerminalTab) -> String {
        if let Some(sid) = tab.focused_session() {
            return self.session_display_title(sid, &tab.fallback_title);
        }
        tab.fallback_title.clone()
    }

    fn session_display_title(&self, session_id: SessionId, fallback: &str) -> String {
        let osc = self.session_titles.get(&session_id).map(String::as_str);
        let shell = self.session_shells.get(&session_id).map(String::as_str);
        let cwd = self.session_ref(session_id).map(|s| s.cwd.as_path());
        resolve_tab_title(osc, shell, cwd, fallback)
    }

    fn active_workspace(&self) -> Option<&Workspace> {
        self.workspaces
            .iter()
            .find(|w| w.id == self.active_workspace)
    }

    fn active_workspace_mut(&mut self) -> Option<&mut Workspace> {
        self.workspaces
            .iter_mut()
            .find(|w| w.id == self.active_workspace)
    }

    fn active_tabs(&self) -> Option<&TabManager> {
        self.workspace_tabs.get(&self.active_workspace)
    }

    fn active_tabs_mut(&mut self) -> Option<&mut TabManager> {
        self.workspace_tabs.get_mut(&self.active_workspace)
    }

    fn active_tab(&self) -> Option<&TerminalTab> {
        self.active_tabs().and_then(TabManager::active_tab)
    }

    fn active_session_id(&self) -> Option<SessionId> {
        self.active_tabs().and_then(TabManager::active_session)
    }

    fn session_ref(&self, id: SessionId) -> Option<&Session> {
        self.workspaces.iter().find_map(|w| w.session(id))
    }

    fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.workspaces.iter_mut().find_map(|w| w.session_mut(id))
    }
}

fn listen_app_events(event: Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::Focused) => Some(Message::WindowFocusChanged(true)),
        Event::Window(window::Event::Unfocused) => Some(Message::WindowFocusChanged(false)),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            ..
        }) => match_shortcut(&key, &modified_key, modifiers).map(Message::Shortcut),
        _ => None,
    }
}

fn listen_palette_events(
    event: Event,
    status: event::Status,
    _window: window::Id,
) -> Option<Message> {
    match event {
        Event::Window(window::Event::Focused) => Some(Message::WindowFocusChanged(true)),
        Event::Window(window::Event::Unfocused) => Some(Message::WindowFocusChanged(false)),
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            ..
        }) => {
            if match_shortcut(&key, &modified_key, modifiers)
                == Some(AppShortcut::ToggleCommandPalette)
            {
                return Some(Message::PaletteClose);
            }
            match key {
                Key::Named(Named::Escape) => Some(Message::PaletteClose),
                Key::Named(Named::ArrowUp) => Some(Message::PaletteMoveSelection(-1)),
                Key::Named(Named::ArrowDown) => Some(Message::PaletteMoveSelection(1)),
                Key::Named(Named::Enter) if status == event::Status::Ignored => {
                    Some(Message::PaletteExecuteSelected)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn apply_osc133_to_session(session: &mut Session, event: Osc133Event) {
    match event {
        Osc133Event::Text(chunk) => {
            session.append_output(&chunk);
        }
        Osc133Event::PromptStart => {
            if let Some(block) = session.active_block_mut() {
                if !block.output.is_empty() && !block.status.is_terminal() {
                    block.finish(None);
                }
            }
        }
        Osc133Event::CommandStart | Osc133Event::CommandLine(_) => {}
        Osc133Event::CommandExecuted { command } => {
            if let Some(cmd) = command {
                session.start_block(cmd);
            }
        }
        Osc133Event::CommandFinished { exit_code } => {
            session.finish_active_block(exit_code);
        }
        Osc133Event::CwdChanged(cwd) => {
            session.cwd = PathBuf::from(cwd);
        }
    }
}

fn truncate_single_line(raw: &str, max_chars: usize) -> String {
    let single: String = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ; ");
    let count = single.chars().count();
    if count <= max_chars {
        single
    } else {
        let mut out: String = single.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

fn shorten_cwd(cwd: &str) -> String {
    let trimmed = cwd.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return cwd.trim().to_string();
    }
    let parts: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() <= 2 {
        trimmed.to_string()
    } else {
        format!(".../{}/{}", parts[parts.len() - 2], parts[parts.len() - 1])
    }
}

fn pty_wakeup_stream() -> impl Stream<Item = Message> {
    iced::stream::channel(32, |mut output| async move {
        let (tx, mut rx) = mpsc::unbounded::<()>();
        let _ = output.send(Message::PtyWakeupReady(tx)).await;
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            let _ = output.send(Message::PollPty).await;
        }
    })
}

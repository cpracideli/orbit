use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, row, scrollable, text,
    text_input, vertical_rule,
};
use iced::{Alignment, Element, Font, Length, Subscription, Task, Theme};
use orbit_core::{
    BlockStatus, CommandBlock, Session, SessionId, SessionKind, Workspace, WorkspaceId,
};
use orbit_pty::{LocalPtySession, Osc133Event, PtyEvent, ShellConfig};

use crate::theme;

#[derive(Debug, Clone)]
pub enum Message {
    SelectWorkspace(WorkspaceId),
    AddWorkspace,
    SelectSession(SessionId),
    NewSession(SessionKind),
    CommandChanged(String),
    RunCommand,
    SendInterrupt,
    ClearBlocks,
    PollPty,
}

pub struct OrbitApp {
    workspaces: Vec<Workspace>,
    active_workspace: WorkspaceId,
    active_session: SessionId,
    ptys: HashMap<SessionId, LocalPtySession>,
    session_status: HashMap<SessionId, String>,
    command_input: String,
    workspace_counter: usize,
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

        let mut app = Self {
            workspaces: vec![workspace],
            active_workspace: workspace_id,
            active_session: session_id,
            ptys: HashMap::new(),
            session_status: HashMap::new(),
            command_input: String::new(),
            workspace_counter: 1,
        };

        app.spawn_pty_for_session(session_id, cwd);
        (app, Task::none())
    }

    pub fn theme(&self) -> Theme {
        theme::orbit_theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        iced::time::every(Duration::from_millis(40)).map(|_| Message::PollPty)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectWorkspace(workspace_id) => {
                if let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) {
                    self.active_workspace = workspace_id;
                    if let Some(first) = ws.sessions.first() {
                        self.active_session = first.id;
                    }
                }
            }
            Message::AddWorkspace => {
                self.workspace_counter += 1;
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                let mut ws =
                    Workspace::new(format!("Workspace {}", self.workspace_counter), cwd.clone());
                let session_id = ws.add_session("Shell 1", SessionKind::Shell);
                let ws_id = ws.id;
                self.workspaces.push(ws);
                self.active_workspace = ws_id;
                self.active_session = session_id;
                self.spawn_pty_for_session(session_id, cwd);
            }
            Message::SelectSession(session_id) => {
                self.active_session = session_id;
            }
            Message::NewSession(kind) => {
                if let Some(ws) = self.active_workspace_mut() {
                    let index = ws.sessions.len() + 1;
                    let title = match kind {
                        SessionKind::Shell => format!("Shell {index}"),
                        SessionKind::Agent => format!("Agent {index}"),
                    };
                    let cwd = ws.cwd.clone();
                    let session_id = ws.add_session(title, kind);
                    self.active_session = session_id;
                    self.spawn_pty_for_session(session_id, cwd);
                }
            }
            Message::CommandChanged(value) => {
                self.command_input = value;
            }
            Message::RunCommand => {
                let cmd = self.command_input.trim().to_string();
                if cmd.is_empty() {
                    return Task::none();
                }
                self.command_input.clear();

                let session_id = self.active_session;
                if let Some(session) = self.session_mut(session_id) {
                    session.start_block(cmd.clone());
                }

                if let Some(pty) = self.ptys.get(&session_id) {
                    if let Err(err) = pty.send_command(&cmd) {
                        if let Some(session) = self.session_mut(session_id) {
                            session.append_output(&format!("[pty write error] {err}\n"));
                            session.finish_active_block(Some(1));
                        }
                    }
                } else if let Some(session) = self.session_mut(session_id) {
                    session.append_output("[offline] PTY session is not running.\n");
                    session.finish_active_block(Some(1));
                }
            }
            Message::SendInterrupt => {
                let session_id = self.active_session;
                if let Some(pty) = self.ptys.get(&session_id) {
                    let _ = pty.send_interrupt();
                }
            }
            Message::ClearBlocks => {
                let session_id = self.active_session;
                if let Some(session) = self.session_mut(session_id) {
                    session.clear_blocks();
                }
            }
            Message::PollPty => {
                self.drain_all_ptys();
            }
        }

        Task::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let sidebar = self.view_sidebar();
        let main_pane = self.view_main_pane();

        row![sidebar, vertical_rule(1), main_pane]
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    }

    fn view_sidebar(&self) -> Element<'_, Message> {
        let header = column![
            text("ORBIT").size(18).color(theme::TEXT_PRIMARY),
            text("LOCAL TERMINAL").size(11).color(theme::TEXT_MUTED),
        ]
        .spacing(2);

        let mut ws_list = column![].spacing(4);
        for ws in &self.workspaces {
            let active = ws.id == self.active_workspace;
            let label = format!("> {} ({})", ws.name, ws.sessions.len());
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
                let active = session.id == self.active_session;
                let label = format!("[{}] {}", session.kind.badge(), session.title);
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
        let ws = self.active_workspace();
        let session = self.active_session_ref();

        let ws_name = ws.map(|w| w.name.as_str()).unwrap_or("Local");
        let cwd_text = session
            .map(|s| s.cwd.display().to_string())
            .unwrap_or_else(|| ".".to_string());
        let session_title = session
            .map(|s| format!("[{}] {}", s.kind.badge(), s.title))
            .unwrap_or_else(|| "No session".to_string());

        let status_text = self
            .session_status
            .get(&self.active_session)
            .cloned()
            .unwrap_or_else(|| "Offline".to_string());
        let is_online = self.ptys.contains_key(&self.active_session);
        let status_color = if is_online {
            theme::SUCCESS
        } else {
            theme::DANGER
        };

        let topbar = container(
            row![
                column![
                    text(format!("{ws_name} / {session_title}"))
                        .size(14)
                        .color(theme::TEXT_PRIMARY),
                    text(cwd_text).size(11).color(theme::TEXT_MUTED),
                ]
                .spacing(2),
                horizontal_space(),
                container(text(status_text).size(11))
                    .padding([4, 8])
                    .style(theme::status_badge(status_color)),
                button(text("Clear").size(12))
                    .padding([5, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::ClearBlocks),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([10, 16])
        .width(Length::Fill)
        .style(theme::topbar_container);

        let blocks_view: Element<'_, Message> = if let Some(sess) = session {
            if sess.blocks.is_empty() {
                container(
                    column![
                        text("Ready for local commands")
                            .size(15)
                            .color(theme::TEXT_PRIMARY),
                        text("Type a command below and press Enter to execute in the local PTY.")
                            .size(12)
                            .color(theme::TEXT_MUTED),
                    ]
                    .spacing(6),
                )
                .padding(24)
                .width(Length::Fill)
                .into()
            } else {
                let mut list = column![].spacing(12).padding(16);
                for block in &sess.blocks {
                    list = list.push(view_block(block));
                }
                scrollable(list)
                    .height(Length::Fill)
                    .width(Length::Fill)
                    .into()
            }
        } else {
            container(text("No active session").color(theme::TEXT_MUTED))
                .padding(24)
                .into()
        };

        let composer = container(
            row![
                text("$")
                    .size(14)
                    .font(Font::MONOSPACE)
                    .color(theme::ACCENT),
                text_input("Run a command in local shell...", &self.command_input)
                    .font(Font::MONOSPACE)
                    .size(13)
                    .padding([8, 10])
                    .style(theme::command_input_style)
                    .on_input(Message::CommandChanged)
                    .on_submit(Message::RunCommand)
                    .width(Length::Fill),
                button(text("Run").size(12))
                    .padding([8, 14])
                    .style(theme::primary_button)
                    .on_press(Message::RunCommand),
                button(text("Ctrl+C").size(12))
                    .padding([8, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::SendInterrupt),
                button(text("+ Session").size(12))
                    .padding([8, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::NewSession(SessionKind::Shell)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([10, 14])
        .width(Length::Fill)
        .style(theme::composer_container);

        column![
            topbar,
            horizontal_rule(1),
            container(blocks_view)
                .height(Length::Fill)
                .width(Length::Fill),
            container(composer).padding(12).width(Length::Fill),
        ]
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
    }

    fn spawn_pty_for_session(&mut self, session_id: SessionId, cwd: PathBuf) {
        let config = ShellConfig::for_cwd(cwd);
        match LocalPtySession::spawn(config) {
            Ok(pty) => {
                let shell = pty.shell_name().to_string();
                self.session_status
                    .insert(session_id, format!("Connected ({shell})"));
                self.ptys.insert(session_id, pty);
            }
            Err(err) => {
                self.session_status
                    .insert(session_id, "PTY error".to_string());
                if let Some(session) = self.session_mut(session_id) {
                    session.append_output(&format!("[spawn error] {err}\n"));
                    session.finish_active_block(Some(1));
                }
            }
        }
    }

    fn drain_all_ptys(&mut self) {
        let ids: Vec<SessionId> = self.ptys.keys().copied().collect();
        let mut exited_sessions = Vec::new();

        for session_id in ids {
            let events = if let Some(pty) = self.ptys.get(&session_id) {
                pty.drain_events()
            } else {
                Vec::new()
            };

            if events.is_empty() {
                continue;
            }

            if let Some(session) = self.session_mut(session_id) {
                for ev in events {
                    match ev {
                        PtyEvent::Osc133(Osc133Event::Text(chunk)) => {
                            session.append_output(&chunk);
                        }
                        PtyEvent::Osc133(Osc133Event::PromptStart) => {
                            if let Some(block) = session.active_block_mut() {
                                if !block.output.is_empty() && !block.status.is_terminal() {
                                    block.finish(None);
                                }
                            }
                        }
                        PtyEvent::Osc133(Osc133Event::CommandStart)
                        | PtyEvent::Osc133(Osc133Event::CommandExecuted) => {}
                        PtyEvent::Osc133(Osc133Event::CommandFinished { exit_code }) => {
                            session.finish_active_block(exit_code);
                        }
                        PtyEvent::Error(msg) => {
                            session.append_output(&format!("\n[pty error] {msg}\n"));
                            session.finish_active_block(Some(1));
                        }
                        PtyEvent::Exited => {
                            session.finish_active_block(None);
                            exited_sessions.push(session_id);
                        }
                    }
                }
            }
        }

        for id in exited_sessions {
            self.ptys.remove(&id);
            self.session_status.insert(id, "Exited".to_string());
        }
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

    fn active_session_ref(&self) -> Option<&Session> {
        self.workspaces
            .iter()
            .find_map(|w| w.session(self.active_session))
    }

    fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.workspaces.iter_mut().find_map(|w| w.session_mut(id))
    }
}

fn view_block(block: &CommandBlock) -> Element<'_, Message> {
    let badge_color = match block.status {
        BlockStatus::Pending => theme::TEXT_MUTED,
        BlockStatus::Running => theme::WARNING,
        BlockStatus::Succeeded => theme::SUCCESS,
        BlockStatus::Failed(_) => theme::DANGER,
    };

    let header = row![
        text(format!("$ {}", block.command))
            .size(13)
            .font(Font::MONOSPACE)
            .color(theme::TEXT_PRIMARY),
        horizontal_space(),
        container(text(block.status.label()).size(10))
            .padding([3, 7])
            .style(theme::status_badge(badge_color)),
    ]
    .align_y(Alignment::Center)
    .spacing(8);

    let output_text = if block.output.is_empty() {
        "..."
    } else {
        block.output.trim_end_matches('\n')
    };

    let body = text(output_text)
        .size(12)
        .font(Font::MONOSPACE)
        .color(theme::TEXT_MUTED);

    container(column![header, horizontal_rule(1), body].spacing(8))
        .padding(12)
        .width(Length::Fill)
        .style(theme::block_card)
        .into()
}

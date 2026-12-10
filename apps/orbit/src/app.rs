use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, row, scrollable, text,
    vertical_rule,
};
use iced::{Alignment, Element, Length, Subscription, Task, Theme};
use orbit_core::{Session, SessionId, SessionKind, Workspace, WorkspaceId};
use orbit_pty::{LocalPtySession, Osc133Event, PtyEvent, PtyWaker, ShellConfig};
use orbit_term::{encode_paste, GridSize, TermEvent};

use crate::terminal::{TerminalEvent, TerminalSession, TerminalWidget};
use crate::theme;

#[derive(Debug, Clone)]
pub enum Message {
    SelectWorkspace(WorkspaceId),
    AddWorkspace,
    SelectSession(SessionId),
    NewSession(SessionKind),
    Terminal(TerminalEvent),
    ClipboardPaste(Option<String>),
    SendInterrupt,
    ClearTerminal,
    PtyWakeupReady(mpsc::UnboundedSender<()>),
    PollPty,
}

pub struct OrbitApp {
    workspaces: Vec<Workspace>,
    active_workspace: WorkspaceId,
    active_session: SessionId,
    ptys: HashMap<SessionId, LocalPtySession>,
    terminals: HashMap<SessionId, TerminalSession>,
    session_status: HashMap<SessionId, String>,
    session_titles: HashMap<SessionId, String>,
    last_grid_size: GridSize,
    window_focused: bool,
    workspace_counter: usize,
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

        let mut app = Self {
            workspaces: vec![workspace],
            active_workspace: workspace_id,
            active_session: session_id,
            ptys: HashMap::new(),
            terminals: HashMap::new(),
            session_status: HashMap::new(),
            session_titles: HashMap::new(),
            last_grid_size: GridSize::new(115, 36),
            window_focused: true,
            workspace_counter: 1,
            pty_wakeup_tx: Arc::new(Mutex::new(None)),
        };

        app.init_session_runtime(session_id, cwd);
        (app, Task::none())
    }

    pub fn theme(&self) -> Theme {
        theme::orbit_theme()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run(pty_wakeup_stream)
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SelectWorkspace(workspace_id) => {
                if let Some(ws) = self.workspaces.iter().find(|w| w.id == workspace_id) {
                    self.active_workspace = workspace_id;
                    if let Some(first) = ws.sessions.first() {
                        self.activate_session(first.id);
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
                self.init_session_runtime(session_id, cwd);
                self.activate_session(session_id);
            }
            Message::SelectSession(session_id) => {
                self.activate_session(session_id);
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
                    self.init_session_runtime(session_id, cwd);
                    self.activate_session(session_id);
                }
            }
            Message::Terminal(term_event) => {
                return self.handle_terminal_event(term_event);
            }
            Message::ClipboardPaste(Some(text)) => {
                if !text.is_empty() {
                    let session_id = self.active_session;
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
            Message::ClipboardPaste(None) => {}
            Message::SendInterrupt => {
                let session_id = self.active_session;
                if let Some(pty) = self.ptys.get(&session_id) {
                    let _ = pty.send_interrupt();
                }
            }
            Message::ClearTerminal => {
                let session_id = self.active_session;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.clear();
                }
                if let Some(session) = self.session_mut(session_id) {
                    session.clear_blocks();
                }
                // Ask the active shell to redraw its prompt cleanly.
                self.write_to_pty(session_id, &[0x0c]);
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
        let active_term = self.terminals.get(&self.active_session);

        let ws_name = ws.map(|w| w.name.as_str()).unwrap_or("Local");
        let cwd_text = session
            .map(|s| s.cwd.display().to_string())
            .unwrap_or_else(|| ".".to_string());
        let session_title = session
            .map(|s| format!("[{}] {}", s.kind.badge(), s.title))
            .unwrap_or_else(|| "No session".to_string());
        let header_title = match self.session_titles.get(&self.active_session) {
            Some(osc_title) if !osc_title.trim().is_empty() => {
                format!("{ws_name} / {session_title} -- {osc_title}")
            }
            _ => format!("{ws_name} / {session_title}"),
        };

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

        let mut topbar_row = row![
            column![
                text(header_title).size(14).color(theme::TEXT_PRIMARY),
                text(cwd_text).size(11).color(theme::TEXT_MUTED),
            ]
            .spacing(2),
            horizontal_space(),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if let Some(term) = active_term {
            let offset = term.emulator().display_offset();
            if offset > 0 {
                topbar_row = topbar_row.push(
                    container(text(format!("SCROLL -{offset}")).size(11))
                        .padding([4, 8])
                        .style(theme::status_badge(theme::WARNING)),
                );
            }
            let size = term.size();
            topbar_row = topbar_row.push(
                container(text(format!("{}x{}", size.cols, size.rows)).size(11))
                    .padding([4, 8])
                    .style(theme::status_badge(theme::TEXT_MUTED)),
            );
        }

        topbar_row = topbar_row
            .push(
                container(text(status_text).size(11))
                    .padding([4, 8])
                    .style(theme::status_badge(status_color)),
            )
            .push(
                button(text("Ctrl+C").size(12))
                    .padding([5, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::SendInterrupt),
            )
            .push(
                button(text("Clear").size(12))
                    .padding([5, 10])
                    .style(theme::secondary_button)
                    .on_press(Message::ClearTerminal),
            );

        let topbar = container(topbar_row)
            .padding([10, 16])
            .width(Length::Fill)
            .style(theme::topbar_container);

        let terminal_pane: Element<'_, Message> = if let Some(term) = active_term {
            TerminalWidget::new(term, Message::Terminal).into()
        } else {
            container(text("No active terminal session").color(theme::TEXT_MUTED))
                .padding(24)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        };

        column![
            topbar,
            horizontal_rule(1),
            container(terminal_pane)
                .height(Length::Fill)
                .width(Length::Fill),
        ]
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
    }

    fn handle_terminal_event(&mut self, event: TerminalEvent) -> Task<Message> {
        let session_id = self.active_session;
        match event {
            TerminalEvent::Input(bytes) => {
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
                return iced::clipboard::read().map(Message::ClipboardPaste);
            }
            TerminalEvent::Resize { cols, rows } => {
                self.last_grid_size = GridSize::new(cols, rows);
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
            TerminalEvent::FocusChanged(focused) => {
                self.window_focused = focused;
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    term.set_focused(focused);
                }
            }
        }
        Task::none()
    }

    fn activate_session(&mut self, session_id: SessionId) {
        self.active_session = session_id;
        let size = self.last_grid_size;
        self.resize_session(session_id, size.cols, size.rows);
        if let Some(term) = self.terminals.get_mut(&session_id) {
            term.set_focused(self.window_focused);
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
        let mut term = TerminalSession::new(session_id, size.cols, size.rows);
        term.set_focused(self.window_focused);
        self.terminals.insert(session_id, term);

        let config = ShellConfig::for_cwd(cwd).with_size(size.cols, size.rows);
        let waker = self.make_pty_waker();

        match LocalPtySession::spawn_with_waker(config, Some(waker)) {
            Ok(pty) => {
                let shell = pty.shell_name().to_string();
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
                        raw_bytes.extend_from_slice(b"\r\n[process exited]\r\n");
                        if let Some(session) = self.session_mut(session_id) {
                            session.finish_active_block(None);
                        }
                        exited_sessions.push(session_id);
                    }
                }
            }

            if !raw_bytes.is_empty() {
                if let Some(term) = self.terminals.get_mut(&session_id) {
                    for term_ev in term.feed(&raw_bytes) {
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
            }

            for reply in term_writebacks {
                self.write_to_pty(session_id, &reply);
            }
        }

        for id in exited_sessions {
            self.ptys.remove(&id);
            self.session_status.insert(id, "Exited".to_string());
        }

        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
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
        Osc133Event::CommandStart | Osc133Event::CommandExecuted => {}
        Osc133Event::CommandFinished { exit_code } => {
            session.finish_active_block(exit_code);
        }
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

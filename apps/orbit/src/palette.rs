use iced::widget::text_input;
use orbit_core::{AgentKind, DetectedAgent};

/// Extensible command catalog for Orbit's Command Palette (`Ctrl+K`) and shortcuts.
///
/// Future milestones (blocks, agent sessions, settings, etc.) can register new actions
/// by adding a variant here and a [`CommandDescriptor`] entry in [`COMMANDS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    NewTab,
    OpenAgentPicker,
    LaunchAgent(AgentKind),
    RescanAgents,
    ClosePane,
    SplitVertical,
    SplitHorizontal,
    NextTab,
    PrevTab,
    FocusNextPane,
    ToggleBlocksMode,
    SelectPrevBlock,
    SelectNextBlock,
    CopyBlockCmd,
    CopyBlockOutput,
    RerunBlock,
    ClearTerminal,
    SendInterrupt,
    NewWorkspace,
    OpenSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub command: Command,
    pub title: &'static str,
    pub category: &'static str,
    pub shortcut: Option<&'static str>,
    pub keywords: &'static str,
}

pub const COMMANDS: &[CommandDescriptor] = &[
    CommandDescriptor {
        command: Command::NewTab,
        title: "New Tab",
        category: "Tabs",
        shortcut: Some("Ctrl+T"),
        keywords: "nova aba open shell terminal create",
    },
    CommandDescriptor {
        command: Command::OpenAgentPicker,
        title: "Novo agente...",
        category: "Agents",
        shortcut: Some("Ctrl+Shift+A"),
        keywords: "new agent novo agente launch ai cli claude codex gemini agy",
    },
    CommandDescriptor {
        command: Command::RescanAgents,
        title: "Reescanear agentes no PATH",
        category: "Agents",
        shortcut: None,
        keywords: "rescan refresh path detectar agentes claude codex gemini agy",
    },
    CommandDescriptor {
        command: Command::ClosePane,
        title: "Close Pane / Tab",
        category: "Tabs",
        shortcut: Some("Ctrl+W"),
        keywords: "fechar painel aba close kill exit",
    },
    CommandDescriptor {
        command: Command::SplitVertical,
        title: "Split Vertical (Side by Side)",
        category: "Splits",
        shortcut: Some("Ctrl+Shift+D"),
        keywords: "split vertical lado a lado right pane dividir",
    },
    CommandDescriptor {
        command: Command::SplitHorizontal,
        title: "Split Horizontal (Stacked)",
        category: "Splits",
        shortcut: Some("Ctrl+Shift+E"),
        keywords: "split horizontal empilhado bottom down pane dividir",
    },
    CommandDescriptor {
        command: Command::NextTab,
        title: "Next Tab",
        category: "Tabs",
        shortcut: Some("Ctrl+Tab"),
        keywords: "proxima aba switch cycle forward",
    },
    CommandDescriptor {
        command: Command::PrevTab,
        title: "Previous Tab",
        category: "Tabs",
        shortcut: Some("Ctrl+Shift+Tab"),
        keywords: "aba anterior switch cycle backward",
    },
    CommandDescriptor {
        command: Command::FocusNextPane,
        title: "Focus Next Pane",
        category: "Splits",
        shortcut: None,
        keywords: "focar proximo painel switch pane focus cycle",
    },
    CommandDescriptor {
        command: Command::ToggleBlocksMode,
        title: "Alternar modo blocos",
        category: "Blocks",
        shortcut: Some("Ctrl+Shift+B"),
        keywords: "toggle blocks mode raw warp modo cru blocos",
    },
    CommandDescriptor {
        command: Command::SelectPrevBlock,
        title: "Previous Block",
        category: "Blocks",
        shortcut: Some("Ctrl+Up"),
        keywords: "bloco anterior navegar prev block up",
    },
    CommandDescriptor {
        command: Command::SelectNextBlock,
        title: "Next Block",
        category: "Blocks",
        shortcut: Some("Ctrl+Down"),
        keywords: "proximo bloco navegar next block down",
    },
    CommandDescriptor {
        command: Command::CopyBlockCmd,
        title: "Copy Selected Block Command",
        category: "Blocks",
        shortcut: None,
        keywords: "copiar comando bloco copy cmd",
    },
    CommandDescriptor {
        command: Command::CopyBlockOutput,
        title: "Copy Selected Block Output",
        category: "Blocks",
        shortcut: None,
        keywords: "copiar saida bloco copy output",
    },
    CommandDescriptor {
        command: Command::RerunBlock,
        title: "Rerun Selected Block",
        category: "Blocks",
        shortcut: None,
        keywords: "reexecutar rodar novamente bloco rerun",
    },
    CommandDescriptor {
        command: Command::ClearTerminal,
        title: "Clear Terminal",
        category: "Terminal",
        shortcut: None,
        keywords: "limpar terminal reset scrollback cls",
    },
    CommandDescriptor {
        command: Command::SendInterrupt,
        title: "Send Interrupt (SIGINT)",
        category: "Terminal",
        shortcut: Some("Ctrl+C"),
        keywords: "interromper cancelar stop sigint",
    },
    CommandDescriptor {
        command: Command::NewWorkspace,
        title: "New Workspace",
        category: "Workspace",
        shortcut: None,
        keywords: "novo workspace projeto folder",
    },
    CommandDescriptor {
        command: Command::OpenSettings,
        title: "Configurações",
        category: "Settings",
        shortcut: Some("Ctrl+,"),
        keywords: "settings configuracoes preferences preferencias theme tema font fonte shell",
    },
];

/// Build the command descriptor for launching a specific detected local agent.
pub fn agent_launch_descriptor(kind: AgentKind) -> CommandDescriptor {
    match kind {
        AgentKind::Claude => CommandDescriptor {
            command: Command::LaunchAgent(AgentKind::Claude),
            title: "Abrir agente: claude",
            category: "Agents",
            shortcut: None,
            keywords: "open launch agent claude code anthropic ai iniciar",
        },
        AgentKind::Codex => CommandDescriptor {
            command: Command::LaunchAgent(AgentKind::Codex),
            title: "Abrir agente: codex",
            category: "Agents",
            shortcut: None,
            keywords: "open launch agent codex openai ai iniciar",
        },
        AgentKind::Gemini => CommandDescriptor {
            command: Command::LaunchAgent(AgentKind::Gemini),
            title: "Abrir agente: gemini",
            category: "Agents",
            shortcut: None,
            keywords: "open launch agent gemini google ai iniciar",
        },
        AgentKind::Agy => CommandDescriptor {
            command: Command::LaunchAgent(AgentKind::Agy),
            title: "Abrir agente: agy",
            category: "Agents",
            shortcut: None,
            keywords: "open launch agent agy antigravity ai iniciar",
        },
    }
}

/// Build the full command list combining built-in commands with direct launchers
/// for every local agent currently detected on `PATH`.
pub fn build_commands(detected_agents: &[DetectedAgent]) -> Vec<CommandDescriptor> {
    let mut commands = Vec::with_capacity(COMMANDS.len() + detected_agents.len());
    for desc in COMMANDS {
        commands.push(*desc);
        if desc.command == Command::OpenAgentPicker {
            for agent in detected_agents.iter().filter(|a| a.is_available()) {
                commands.push(agent_launch_descriptor(agent.kind));
            }
        }
    }
    commands
}

/// Score a fuzzy query against a candidate string.
///
/// Supports multi-token queries (whitespace-separated terms must all match as
/// case-insensitive subsequences). Higher scores indicate tighter, earlier,
/// consecutive, and word-boundary matches.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }

    let cand_chars: Vec<char> = candidate.chars().collect();
    let cand_lower: Vec<char> = cand_chars.iter().flat_map(|c| c.to_lowercase()).collect();

    if cand_lower.is_empty() {
        return None;
    }

    let mut total_score: i32 = 0;

    for token in trimmed.split_whitespace() {
        let token_lower: Vec<char> = token.chars().flat_map(|c| c.to_lowercase()).collect();
        let token_score = score_token(&token_lower, &cand_chars, &cand_lower)?;
        total_score += token_score;
    }

    // Mild preference for shorter candidates on tie-breaks.
    total_score -= (cand_lower.len() as i32) / 4;
    Some(total_score)
}

fn score_token(token: &[char], cand_orig: &[char], cand_lower: &[char]) -> Option<i32> {
    if token.is_empty() {
        return Some(0);
    }

    // Exact prefix match gets a strong bonus on top of the greedy/best-boundary pass.
    let prefix_bonus = if cand_lower.starts_with(token) { 40 } else { 0 };

    // Use dynamic programming over (token_idx, cand_idx) when small, or greedy with
    // boundary lookahead. Our command palette strings are short (<128 chars), so an
    // exact best-score subsequence search is microseconds and guarantees optimal
    // word-boundary alignment (e.g., "sv" aligns to "Split Vertical" boundaries).
    let t_len = token.len();
    let c_len = cand_lower.len();
    if t_len > c_len {
        return None;
    }

    // Quick feasibility check before allocating DP tables.
    let mut scan = 0usize;
    for &tc in token {
        while scan < c_len && cand_lower[scan] != tc {
            scan += 1;
        }
        if scan == c_len {
            return None;
        }
        scan += 1;
    }

    const NEG_INF: i32 = i32::MIN / 4;
    // prev[j] = best score matching token[0..=i-1] ending at cand_lower[j]
    let mut prev = vec![NEG_INF; c_len];
    let mut curr = vec![NEG_INF; c_len];

    // Base row: match token[0] at cand_lower[j]
    for j in 0..c_len {
        if cand_lower[j] == token[0] {
            let mut s = 10;
            if j == 0 {
                s += 28;
            } else if is_word_boundary(cand_orig, j) {
                s += 20;
            }
            // Prefer earlier start positions.
            s -= (j as i32).min(24);
            prev[j] = s;
        }
    }

    for &tc in &token[1..] {
        curr.fill(NEG_INF);
        // Track best prefix score for non-consecutive transitions with gap penalty.
        let mut best_non_consec = NEG_INF;

        for j in 0..c_len {
            if j >= 2 {
                // Any previous match at k <= j - 2 can transition to j with a gap.
                let decayed = if best_non_consec > NEG_INF {
                    best_non_consec - 1
                } else {
                    NEG_INF
                };
                let candidate_prev = if prev[j - 2] > NEG_INF {
                    prev[j - 2] - 2
                } else {
                    NEG_INF
                };
                best_non_consec = decayed.max(candidate_prev);
            }

            if cand_lower[j] == tc {
                let mut char_bonus = 10;
                if is_word_boundary(cand_orig, j) {
                    char_bonus += 20;
                }

                let consec = if j > 0 && prev[j - 1] > NEG_INF {
                    prev[j - 1] + char_bonus + 18
                } else {
                    NEG_INF
                };

                let gapped = if best_non_consec > NEG_INF {
                    best_non_consec + char_bonus
                } else {
                    NEG_INF
                };

                curr[j] = consec.max(gapped);
            }
        }

        std::mem::swap(&mut prev, &mut curr);
    }

    let best = prev.into_iter().max().unwrap_or(NEG_INF);
    if best <= NEG_INF / 2 {
        None
    } else {
        Some(best + prefix_bonus)
    }
}

fn is_word_boundary(chars: &[char], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let Some(&prev) = chars.get(idx - 1) else {
        return false;
    };
    let Some(&curr) = chars.get(idx) else {
        return false;
    };
    matches!(prev, ' ' | '-' | '_' | '/' | ':' | '(' | '[' | '.')
        || (prev.is_lowercase() && curr.is_uppercase())
}

/// Score a [`CommandDescriptor`] against a user query, prioritizing matches in the title.
pub fn score_command(query: &str, desc: &CommandDescriptor) -> Option<i32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }

    if let Some(title_score) = fuzzy_score(trimmed, desc.title) {
        return Some(title_score + 120);
    }

    let combined = format!(
        "{} {} {} {}",
        desc.title,
        desc.category,
        desc.shortcut.unwrap_or_default(),
        desc.keywords
    );
    fuzzy_score(trimmed, &combined)
}

/// Filter and rank commands from a registry slice for the given query.
pub fn filter_commands<'a>(
    commands: &'a [CommandDescriptor],
    query: &str,
) -> Vec<&'a CommandDescriptor> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return commands.iter().collect();
    }

    let mut scored: Vec<(i32, usize, &'a CommandDescriptor)> = commands
        .iter()
        .enumerate()
        .filter_map(|(idx, desc)| score_command(trimmed, desc).map(|score| (score, idx, desc)))
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, desc)| desc).collect()
}

/// Interactive state for Orbit's Command Palette overlay.
pub struct CommandPalette {
    open: bool,
    query: String,
    selected_index: usize,
    input_id: text_input::Id,
    commands: Vec<CommandDescriptor>,
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandPalette {
    pub fn new() -> Self {
        Self {
            open: false,
            query: String::new(),
            selected_index: 0,
            input_id: text_input::Id::unique(),
            commands: COMMANDS.to_vec(),
        }
    }

    pub fn set_detected_agents(&mut self, detected_agents: &[DetectedAgent]) {
        self.commands = build_commands(detected_agents);
        let len = self.filtered_commands().len();
        if len == 0 {
            self.selected_index = 0;
        } else if self.selected_index >= len {
            self.selected_index = len - 1;
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn selected_index(&self) -> usize {
        self.selected_index
    }

    pub fn input_id(&self) -> text_input::Id {
        self.input_id.clone()
    }

    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected_index = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected_index = 0;
    }

    /// Toggle palette visibility and return `true` if it is now open.
    pub fn toggle(&mut self) -> bool {
        if self.open {
            self.close();
            false
        } else {
            self.open();
            true
        }
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected_index = 0;
    }

    pub fn filtered_commands(&self) -> Vec<&CommandDescriptor> {
        filter_commands(&self.commands, &self.query)
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.filtered_commands().len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let current = self.selected_index.min(len - 1) as isize;
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.selected_index = next;
    }

    pub fn selected_command(&self) -> Option<Command> {
        let items = self.filtered_commands();
        items
            .get(self.selected_index)
            .or_else(|| items.first())
            .map(|d| d.command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_score_matches_exact_prefix_subsequence_and_word_boundaries() {
        assert_eq!(fuzzy_score("", "Split Vertical"), Some(0));
        assert!(fuzzy_score("split", "Split Vertical").is_some());
        assert!(fuzzy_score("sv", "Split Vertical").is_some());
        assert!(fuzzy_score("sp vert", "Split Vertical").is_some());
        assert!(fuzzy_score("xyz", "Split Vertical").is_none());

        // Exact prefix should outrank a scattered subsequence ("n...e...w" in "Panel View")
        let prefix = fuzzy_score("new", "New Tab").unwrap();
        let scattered = fuzzy_score("new", "Panel View").unwrap();
        assert!(
            prefix > scattered,
            "expected prefix ({prefix}) > scattered ({scattered})"
        );

        // Word-boundary initials ("sv" -> Split Vertical) should beat mid-word match
        let boundary = fuzzy_score("sv", "Split Vertical").unwrap();
        let non_boundary = fuzzy_score("sv", "Resolving").unwrap();
        assert!(
            boundary > non_boundary,
            "expected boundary ({boundary}) > non_boundary ({non_boundary})"
        );
    }

    #[test]
    fn filters_and_ranks_command_registry_by_title_and_keywords() {
        let all = filter_commands(COMMANDS, "");
        assert_eq!(all.len(), COMMANDS.len());

        let splits = filter_commands(COMMANDS, "split v");
        assert!(!splits.is_empty());
        assert_eq!(splits[0].command, Command::SplitVertical);

        let horiz = filter_commands(COMMANDS, "horizontal");
        assert!(!horiz.is_empty());
        assert_eq!(horiz[0].command, Command::SplitHorizontal);

        // Portuguese keyword support via command keywords
        let nova = filter_commands(COMMANDS, "nova aba");
        assert!(!nova.is_empty());
        assert_eq!(nova[0].command, Command::NewTab);

        // Blocks mode toggle matches both Portuguese title and English keywords
        let blocks_pt = filter_commands(COMMANDS, "alternar modo blocos");
        assert!(!blocks_pt.is_empty());
        assert_eq!(blocks_pt[0].command, Command::ToggleBlocksMode);

        let blocks_en = filter_commands(COMMANDS, "toggle blocks");
        assert!(!blocks_en.is_empty());
        assert_eq!(blocks_en[0].command, Command::ToggleBlocksMode);

        // Settings matches both Portuguese and English queries
        let settings_pt = filter_commands(COMMANDS, "configuracoes");
        assert!(!settings_pt.is_empty());
        assert_eq!(settings_pt[0].command, Command::OpenSettings);

        let settings_en = filter_commands(COMMANDS, "settings");
        assert!(!settings_en.is_empty());
        assert_eq!(settings_en[0].command, Command::OpenSettings);

        assert!(filter_commands(COMMANDS, "zzzz_nonexistent").is_empty());
    }

    #[test]
    fn palette_navigation_wraps_and_resets_on_query_change() {
        let mut palette = CommandPalette::new();
        assert!(!palette.is_open());

        assert!(palette.toggle());
        assert!(palette.is_open());
        assert_eq!(palette.selected_index(), 0);

        // Moving up from 0 wraps to last command
        palette.move_selection(-1);
        assert_eq!(palette.selected_index(), COMMANDS.len() - 1);

        // Moving down wraps back to 0
        palette.move_selection(1);
        assert_eq!(palette.selected_index(), 0);

        // Filtering resets selection to 0 and selects top match
        palette.move_selection(2);
        palette.set_query("split h".to_string());
        assert_eq!(palette.selected_index(), 0);
        assert_eq!(palette.selected_command(), Some(Command::SplitHorizontal));

        palette.close();
        assert!(!palette.is_open());
        assert!(palette.query().is_empty());
    }

    #[test]
    fn palette_includes_agent_picker_and_direct_detected_agent_launchers() {
        use std::path::PathBuf;

        let detected = vec![
            DetectedAgent::new(AgentKind::Claude, Some(PathBuf::from("/usr/bin/claude"))),
            DetectedAgent::new(AgentKind::Codex, None),
            DetectedAgent::new(AgentKind::Gemini, Some(PathBuf::from("/usr/bin/gemini"))),
            DetectedAgent::new(AgentKind::Agy, None),
        ];

        let mut palette = CommandPalette::new();
        palette.set_detected_agents(&detected);

        // "Novo agente..." is always present
        palette.set_query("novo agente".to_string());
        assert_eq!(palette.selected_command(), Some(Command::OpenAgentPicker));

        // Detected agents have direct actions
        palette.set_query("abrir agente claude".to_string());
        assert_eq!(
            palette.selected_command(),
            Some(Command::LaunchAgent(AgentKind::Claude))
        );

        palette.set_query("abrir agente gemini".to_string());
        assert_eq!(
            palette.selected_command(),
            Some(Command::LaunchAgent(AgentKind::Gemini))
        );

        // Missing agents should NOT appear as direct LaunchAgent actions
        palette.set_query(String::new());
        let cmds: Vec<Command> = palette
            .filtered_commands()
            .into_iter()
            .map(|d| d.command)
            .collect();
        assert!(cmds.contains(&Command::LaunchAgent(AgentKind::Claude)));
        assert!(cmds.contains(&Command::LaunchAgent(AgentKind::Gemini)));
        assert!(!cmds.contains(&Command::LaunchAgent(AgentKind::Codex)));
        assert!(!cmds.contains(&Command::LaunchAgent(AgentKind::Agy)));
    }

    #[test]
    fn fuzzy_score_handles_empty_candidates_case_insensitivity_and_multi_token_failure() {
        assert_eq!(fuzzy_score("   ", "New Tab"), Some(0));
        assert_eq!(fuzzy_score("a", ""), None);
        assert!(fuzzy_score("SPLIT HORIZONTAL", "split horizontal").is_some());
        assert_eq!(fuzzy_score("split missing", "Split Vertical"), None);
        assert!(fuzzy_score("longerquerythancand", "short").is_none());
    }

    #[test]
    fn palette_handles_empty_filter_navigation_and_clamps_selection_on_rescan() {
        use std::path::PathBuf;

        let mut palette = CommandPalette::new();
        palette.open();
        palette.set_query("zzzz_unmatched_query".to_string());
        assert!(palette.filtered_commands().is_empty());
        assert_eq!(palette.selected_command(), None);

        // Moving selection while empty stays safely at 0
        palette.move_selection(1);
        palette.move_selection(-1);
        assert_eq!(palette.selected_index(), 0);

        // Populate with 2 detected agents, select last item, then remove them on rescan
        palette.set_query(String::new());
        let with_agents = vec![
            DetectedAgent::new(AgentKind::Claude, Some(PathBuf::from("/usr/bin/claude"))),
            DetectedAgent::new(AgentKind::Codex, Some(PathBuf::from("/usr/bin/codex"))),
        ];
        palette.set_detected_agents(&with_agents);
        let max_idx = palette.filtered_commands().len() - 1;
        for _ in 0..max_idx {
            palette.move_selection(1);
        }
        assert_eq!(palette.selected_index(), max_idx);

        // Removing agents must clamp selected_index within the smaller command list
        palette.set_detected_agents(&[]);
        assert_eq!(palette.selected_index(), COMMANDS.len() - 1);
        assert!(palette.selected_command().is_some());
    }
}

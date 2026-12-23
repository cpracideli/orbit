# Past agent conversations

Orbit finds the conversations that Claude Code, Codex, Gemini and Antigravity keep on this computer and resumes the one you pick. Tabs also come back to the conversation they had when Orbit, or the tab, reopens.

## Finding one

Open it from the palette (`Ctrl+K`, "Past agent conversations") or with **Past conversations** in the New agent window.

- The list starts with the conversations of the current project (its folder and the ones inside it), newest first. `Tab` switches to all folders.
- Typing filters by title, prompts, folder and branch, ignoring accents and case. From three letters on, when you stop typing, Orbit also reads the text of the conversations and shows the passage it found. That reading stops after 10 seconds.
- `Enter` resumes. If the conversation is already open, Orbit goes to its tab. Otherwise a new tab opens in the folder of the conversation, inside the project that holds that folder, or in the current project when none does.
- A conversation whose folder was deleted is listed, but does not resume: the CLI would have nowhere to run.

Everything is read from local files and only when you open the search. Nothing is sent anywhere, and Orbit never changes or deletes a conversation.

## Where they come from

| Agent | Files | Title | Resumed with |
| --- | --- | --- | --- |
| Claude Code | `~/.claude/projects/*/<id>.jsonl` (or `CLAUDE_CONFIG_DIR`) | The name you gave, then the generated one, then the first prompt | `claude --resume <id>` |
| Codex | `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`, also the compressed `.jsonl.zst` (or `CODEX_HOME`) | The name in `session_index.jsonl`, then the first prompt | `codex resume <id>` |
| Gemini | `~/.gemini/tmp/<project>/chats/session-*` (`.jsonl`, or `.json` in older versions) | The first prompt | `gemini --resume <id>` |
| Antigravity | The status line of a tab in Orbit, kept in `agent-conversations.json` in the configuration folder | The title in the status line | `agy --conversation <id>` |

Conversations started by scripts (`claude -p`, `codex exec`, the SDKs) and by subagents are left out.

## Reopening a tab

Claude Code accepts an id chosen by the caller, so a Claude tab and its conversation share one. The other CLIs choose their own: while the tab runs, Orbit finds which conversation is in it and saves the id in `state.json` (`conversation`). When Claude Code moves to another conversation (`/clear`, `/resume`), Orbit follows it the same way.

On the next start, or with `Ctrl+Shift+T`, Orbit resumes that conversation if it still exists, and starts a new one if not.

## Limits

- Antigravity does not document the format of its conversations, so only the ones that passed through a tab in Orbit are listed, and their text is not searched.
- Codex and Gemini do not say which conversation is on screen. Orbit takes the one created in that folder after the tab started, so a new conversation started inside the same tab (`/new` in Codex) may not be the one that comes back.
- The file formats belong to each CLI and may change between versions. What Orbit does not recognize is left out of the list.
- Tabs of an Orbit Server resume Claude Code only, and the search lists this computer's conversations, not the server's.

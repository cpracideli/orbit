// Pure helpers for the mobile UI (no DOM access, covered by tests/ui.test.mjs).

const STATUS = {
  idle: { label: "Ocioso", tone: "muted", attention: false },
  running: { label: "Rodando", tone: "accent", attention: false },
  awaiting_input: { label: "Precisa de você", tone: "warn", attention: true },
  awaiting_approval: { label: "Aguardando", tone: "warn", attention: true },
  done: { label: "Concluído", tone: "ok", attention: false },
  error: { label: "Erro", tone: "err", attention: false },
};

export function statusInfo(status) {
  return STATUS[status] ?? STATUS.idle;
}

export function folderName(path = "") {
  const parts = String(path).split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "";
}

export function relativeTime(then, now = Date.now()) {
  if (!Number.isFinite(then)) return "";
  const seconds = Math.max(0, Math.round((now - then) / 1000));
  if (seconds < 45) return "agora";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h`;
  const days = Math.round(hours / 24);
  return days === 1 ? "ontem" : `${days} d`;
}

// Flattens workspaces into one row per session, attention first (stable).
export function flattenSessions(workspaces = [], statuses = new Map(), activity = new Map()) {
  const rows = [];
  for (const workspace of workspaces) {
    for (const session of workspace.sessions ?? []) {
      const status = statuses.get(session.id) ?? session.status;
      const info = statusInfo(status);
      rows.push({
        id: session.id,
        title: session.title,
        kind: session.kind,
        status,
        info,
        folder: folderName(workspace.path) || workspace.name || "",
        at: activity.get(session.id) ?? null,
      });
    }
  }
  return rows
    .map((row, index) => ({ row, index }))
    .sort((a, b) => Number(b.row.info.attention) - Number(a.row.info.attention) || a.index - b.index)
    .map(({ row }) => row);
}

// Pulls a pairing URL out of whatever a QR code or the clipboard produced.
export function extractPairingUrl(text = "") {
  const match = String(text).match(/https?:\/\/[^\s"'<>]+/);
  if (!match) return null;
  const url = match[0];
  const hash = url.split("#")[1] ?? "";
  const params = new URLSearchParams(hash);
  return params.get("code") && params.get("dpk") ? url : null;
}

export const KEY_SEQUENCES = {
  Esc: "\x1b",
  Tab: "\t",
  "Ctrl C": "\x03",
  "↑": "\x1b[A",
  "↓": "\x1b[B",
};

const PROMPT = /^(\S{0,40}?[$#%>❯])\s+(\S.*)$/;
const EXIT = /\bexit(?:\s+code)?[:\s]+(\d+)\b/i;

// Splits terminal text into command blocks like the desktop does: a prompt
// line starts a block, the rest is output; a non-zero exit marks the block.
export function parseBlocks(text = "", limit = 300) {
  const blocks = [];
  let current = null;
  const flush = () => { if (current) blocks.push(current); current = null; };
  const lines = String(text).replace(/\r\n?/g, "\n").split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  for (const line of lines) {
    const prompt = PROMPT.exec(line);
    if (prompt) {
      flush();
      current = { command: line, output: [], exit: null };
      continue;
    }
    if (!current) current = { command: "", output: [], exit: null };
    current.output.push(line);
    const exit = EXIT.exec(line);
    if (exit) current.exit = Number(exit[1]);
  }
  flush();
  return blocks.slice(-limit).map((block) => ({
    ...block,
    failed: block.exit !== null && block.exit !== 0,
  }));
}

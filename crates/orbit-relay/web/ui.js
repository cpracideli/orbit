// Pure helpers for the mobile UI (no DOM access, covered by tests/ui.test.mjs).

import { t } from "./i18n.js";

const STATUS = {
  idle: { label: t("Ocioso"), tone: "muted", attention: false },
  running: { label: t("Rodando"), tone: "accent", attention: false },
  awaiting_input: { label: t("Precisa de você"), tone: "warn", attention: true },
  awaiting_approval: { label: t("Pede permissão"), tone: "warn", attention: true },
  // The agent finished and is free: it tells, but nothing waits for an answer.
  finished: { label: t("Terminou"), tone: "ok", attention: false },
  done: { label: t("Concluído"), tone: "ok", attention: false },
  error: { label: t("Erro"), tone: "err", attention: false },
};

export function statusInfo(status) {
  return STATUS[status] ?? STATUS.idle;
}

// Status of a session or of an `agent_status` message. The computer says "finished" beside
// `awaiting_input`, so that older phones keep working.
export function statusOf(source) {
  return source?.finished ? "finished" : source?.status;
}

export function folderName(path = "") {
  const parts = String(path).split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "";
}

export function relativeTime(then, now = Date.now()) {
  if (!Number.isFinite(then)) return "";
  const seconds = Math.max(0, Math.round((now - then) / 1000));
  if (seconds < 45) return t("agora");
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h`;
  const days = Math.round(hours / 24);
  return days === 1 ? t("ontem") : `${days} d`;
}

// How long until a moment ahead, such as a quota reset ("em 3 h").
export function timeUntil(then, now = Date.now()) {
  if (!Number.isFinite(then)) return "";
  const minutes = Math.ceil((then - now) / 60_000);
  if (minutes <= 0) return t("agora");
  if (minutes < 60) return t("em {0} min", minutes);
  const hours = Math.round(minutes / 60);
  if (hours < 48) return t("em {0} h", hours);
  return t("em {0} dias", Math.round(hours / 24));
}

// Who needs you first, then who finished, then the computer's order.
function urgency(row) {
  return row.info.attention ? 2 : row.status === "finished" ? 1 : 0;
}

// Flattens workspaces into one row per session, attention first (stable).
export function flattenSessions(workspaces = [], statuses = new Map(), activity = new Map()) {
  const rows = [];
  for (const workspace of workspaces) {
    for (const session of workspace.sessions ?? []) {
      const status = statuses.get(session.id) ?? statusOf(session);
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
    .sort((a, b) => urgency(b.row) - urgency(a.row) || a.index - b.index)
    .map(({ row }) => row);
}

// Groups sessions by project (desktop workspace) for the project-first list.
// Projects that need you come first, then the desktop's order; projects with no
// open terminal go last (they still show, to start one there). Rows inside a
// project keep flattenSessions' order.
export function groupByProject(workspaces = [], statuses = new Map(), activity = new Map()) {
  const projects = workspaces.map((workspace, index) => {
    const rows = flattenSessions([workspace], statuses, activity);
    const attention = rows.filter((row) => row.info.attention).length;
    const running = rows.filter((row) => row.status === "running").length;
    const finished = rows.filter((row) => row.status === "finished").length;
    const failed = rows.filter((row) => row.status === "error").length;
    const times = rows.map((row) => row.at).filter(Number.isFinite);
    return {
      id: String(workspace.id ?? index),
      name: workspace.name || folderName(workspace.path) || t("Projeto"),
      path: workspace.path ?? "",
      rows,
      attention,
      running,
      finished,
      tone: attention ? "warn" : running ? "accent" : failed ? "err" : finished ? "ok" : "",
      at: times.length ? Math.max(...times) : null,
      index,
    };
  });
  const rank = (project) => (project.attention ? 0 : project.rows.length ? 1 : 2);
  return projects
    .sort((a, b) => rank(a) - rank(b) || a.index - b.index)
    .map(({ index, ...project }) => project);
}

// One-line summary under a project's name: "3 terminais · 1 precisa de você".
export function projectSummary(project = {}) {
  const total = project.rows?.length ?? 0;
  if (!total) return t("Nenhum terminal aberto");
  const parts = [total === 1 ? t("1 terminal") : t("{0} terminais", total)];
  if (project.attention) {
    parts.push(project.attention === 1 ? t("1 precisa de você") : t("{0} precisam de você", project.attention));
  } else if (project.running) {
    parts.push(t("{0} rodando", project.running));
  } else if (project.finished) {
    parts.push(project.finished === 1 ? t("1 terminou") : t("{0} terminaram", project.finished));
  }
  return parts.join(" · ");
}

// "projects" (default) or "all", as saved by the toggle on Início.
export function sessionViewMode(value) {
  return value === "all" ? "all" : "projects";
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
  "Ctrl L": "\x0c",
  "Ctrl D": "\x04",
  Enter: "\r",
  Sim: "y\r",
  "Não": "n\r",
  "↑": "\x1b[A",
  "↓": "\x1b[B",
  PgUp: "\x1b[5~",
  PgDn: "\x1b[6~",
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

// Orchestrator graph ------------------------------------------------------

const RUN_STATUS = {
  ok: { label: t("Concluída"), tone: "ok" },
  failed: { label: t("Falhou"), tone: "err" },
  stopped: { label: t("Parada"), tone: "muted" },
};

const SUBTASK_STATE = {
  pending: { label: t("Pendente"), tone: "muted" },
  running: { label: t("Rodando"), tone: "accent" },
  done: { label: t("Concluída"), tone: "ok" },
  failed: { label: t("Falhou"), tone: "err" },
  skipped: { label: t("Pulada"), tone: "muted" },
};

const TIER_LABEL = { light: t("Leve"), standard: t("Padrão"), heavy: t("Pesado") };

export function subtaskStateInfo(state) {
  return SUBTASK_STATE[state] ?? SUBTASK_STATE.pending;
}

export function tierLabel(tier) {
  return TIER_LABEL[tier] ?? String(tier ?? "");
}

// A run still running has no finished_at and no failed/stopped marker; the
// desktop reports "failed" for any non-all-done run, so check subtasks too.
export function runStatusInfo(run = {}) {
  const subtasks = run.subtasks ?? [];
  if (!run.stopped && !run.finished_at && subtasks.some((task) => task.state === "running" || task.state === "pending")) {
    return { label: t("Rodando"), tone: "accent", running: true };
  }
  return { ...(RUN_STATUS[run.status] ?? RUN_STATUS.failed), running: false };
}

export function runProgress(run = {}) {
  const subtasks = run.subtasks ?? [];
  return { done: subtasks.filter((task) => task.state === "done").length, total: subtasks.length };
}

export function truncate(text = "", max = 24) {
  const chars = Array.from(String(text));
  return chars.length <= max ? chars.join("") : `${chars.slice(0, Math.max(0, max - 1)).join("")}…`;
}

export const GRAPH = { column: 168, nodeWidth: 152, nodeHeight: 44, gap: 16, titleChars: 18 };

// Lays subtasks out in columns by dependency depth (depth = 1 + deepest
// dependency, like dependency_levels on the desktop). Unknown dependencies are
// ignored and cycles are cut defensively, so it always terminates.
export function layoutGraph(subtasks = [], options = {}) {
  const { column, nodeWidth, nodeHeight, gap, titleChars } = { ...GRAPH, ...options };
  const list = (Array.isArray(subtasks) ? subtasks : []).filter((task) => task && task.id != null);
  const byId = new Map();
  for (const task of list) if (!byId.has(String(task.id))) byId.set(String(task.id), task);
  const depth = new Map();
  const visiting = new Set();
  const depthOf = (id) => {
    if (depth.has(id)) return depth.get(id);
    if (visiting.has(id)) return 0;
    visiting.add(id);
    const deps = (byId.get(id).depends_on ?? []).map(String).filter((dep) => dep !== id && byId.has(dep));
    const value = deps.length ? 1 + Math.max(...deps.map(depthOf)) : 0;
    visiting.delete(id);
    depth.set(id, value);
    return value;
  };
  const rows = new Map();
  const nodes = [];
  for (const [id, task] of byId) {
    const level = depthOf(id);
    const row = rows.get(level) ?? 0;
    rows.set(level, row + 1);
    const label = String(task.title ?? "").trim() || id;
    nodes.push({
      id,
      title: truncate(label, titleChars),
      fullTitle: label,
      state: task.state ?? "pending",
      tier: task.tier ?? "",
      dependsOn: (task.depends_on ?? []).map(String).filter((dep) => byId.has(dep) && dep !== id),
      depth: level,
      x: level * column,
      y: row * (nodeHeight + gap),
    });
  }
  const edges = [];
  for (const node of nodes) {
    for (const dep of node.dependsOn) edges.push({ from: dep, to: node.id });
  }
  const columns = nodes.length ? Math.max(...nodes.map((node) => node.depth)) + 1 : 0;
  const maxRows = nodes.length ? Math.max(...rows.values()) : 0;
  return {
    nodes,
    edges,
    width: columns ? (columns - 1) * column + nodeWidth : 0,
    height: maxRows ? maxRows * nodeHeight + (maxRows - 1) * gap : 0,
  };
}

/** Longest wait between automatic reconnection attempts (same cap as the desktop). */
export const RECONNECT_MAX_MS = 30000;

/** Wait before reconnection attempt `attempt` (0-based): 1s, 2s, 4s ... up to 30s. */
export function reconnectDelay(attempt = 0) {
  const step = Math.max(0, Math.min(Number(attempt) || 0, 16));
  return Math.min(1000 * 2 ** step, RECONNECT_MAX_MS);
}

/**
 * Saved computer to reconnect to when the app opens: the one used last, or
 * the only one saved. With several and no record of the last, the user picks.
 */
export function pickAutoDesktop(desktops = [], lastId = null) {
  if (!desktops.length) return null;
  return desktops.find((desktop) => desktop.id === lastId) ?? (desktops.length === 1 ? desktops[0] : null);
}

/** Status line under the computer name: connected, reconnecting or offline. */
export function connectionLabel({ connected = false, reconnecting = false, revoked = false } = {}) {
  if (connected) return t("Conectado");
  if (revoked) return t("Acesso revogado no desktop");
  if (reconnecting) return t("Reconectando…");
  return t("Sem conexão");
}

// A drop shorter than this (the phone waking up) shows nothing.
const OFFLINE_GRACE_MS = 1500;

// The strip that says the screen is no longer live: what is lost and from when the data is.
// `null` while connected. `delay` is how long the strip still waits before it shows.
export function offlineNotice({ connected = false, revoked = false, name = "", lastHeard = 0, offlineAt = 0, now = Date.now() } = {}) {
  if (connected || !name) return null;
  const at = lastHeard ? new Date(lastHeard).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : "";
  return {
    title: revoked ? t("Este celular não tem mais acesso a {0}", name) : t("Sem conexão com {0}", name),
    detail: at ? t("A tela mostra o que havia às {0}.", at) : "",
    retry: !revoked,
    delay: Math.max(0, OFFLINE_GRACE_MS - (now - offlineAt)),
  };
}

// Line shown under a saved computer: the safety number and whether the user
// already compared it with the desktop. A stored number that no longer matches
// (new keys after pairing again) counts as not checked.
export function safetyLine(number, verifiedNumber) {
  if (!number) return { text: "", verified: false };
  const verified = Boolean(verifiedNumber) && verifiedNumber === number;
  return { text: verified ? t("{0} · conferido", number) : number, verified };
}

export const MAX_DESKTOP_NAME = 40;

// Name typed for a saved computer: spaces collapsed, at most 40 characters,
// null when nothing is left (the old name stays).
export function cleanDesktopName(value) {
  const name = String(value ?? "").replace(/\s+/g, " ").trim();
  if (!name) return null;
  return Array.from(name).slice(0, MAX_DESKTOP_NAME).join("").trim();
}

export const TERM_FONT_MIN = 10;
export const TERM_FONT_MAX = 18;
export const TERM_FONT_DEFAULT = 13;

export function clampTermFontSize(value) {
  const n = Math.round(Number(value));
  if (!Number.isFinite(n)) return TERM_FONT_DEFAULT;
  return Math.max(TERM_FONT_MIN, Math.min(TERM_FONT_MAX, n));
}

export function themeMode(value) {
  return value === "dark" || value === "light" ? value : "system";
}

export function terminalViewMode(value) {
  return value === "screen" ? "screen" : "blocks";
}

export const DEFAULT_SNIPPETS = [
  { label: "Git status", command: "git status -sb" },
  { label: "Git diff", command: "git diff --stat" },
  { label: t("Status do agente"), command: "/status" },
  { label: t("Compactar contexto"), command: "/compact" },
  { label: t("Limpar terminal"), command: "clear" },
];

export const MAX_SNIPPETS = 24;

export function normalizeSnippets(list) {
  if (!Array.isArray(list)) return DEFAULT_SNIPPETS.map((item) => ({ ...item }));
  const cleaned = [];
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const command = String(item.command ?? "").trim();
    if (!command) continue;
    const label = String(item.label ?? "").replace(/\s+/g, " ").trim() || truncate(command, 28);
    cleaned.push({ label: truncate(label, 40), command: command.slice(0, 500) });
    if (cleaned.length >= MAX_SNIPPETS) break;
  }
  return cleaned;
}

export function addSnippet(list, label, command) {
  const cmd = String(command ?? "").trim();
  if (!cmd) return normalizeSnippets(list);
  const name = String(label ?? "").replace(/\s+/g, " ").trim() || truncate(cmd, 28);
  const base = normalizeSnippets(list);
  return [{ label: truncate(name, 40), command: cmd.slice(0, 500) }, ...base].slice(0, MAX_SNIPPETS);
}

export function removeSnippet(list, index) {
  const base = normalizeSnippets(list);
  if (!Number.isInteger(index) || index < 0 || index >= base.length) return base;
  return [...base.slice(0, index), ...base.slice(index + 1)];
}

// Finds the workspace that owns a given session id (for the terminal tab switcher).
export function sessionProject(workspaces = [], sessionId = null) {
  if (!sessionId) return null;
  for (const workspace of workspaces) {
    const sessions = workspace.sessions ?? [];
    if (sessions.some((item) => item.id === sessionId)) {
      return {
        id: String(workspace.id ?? ""),
        name: workspace.name || folderName(workspace.path) || t("Projeto"),
        path: workspace.path ?? "",
        sessions,
      };
    }
  }
  return null;
}

// Official Orbit desktop accents (DESIGN-MINIMAL.md §2.3).
export const ORBIT_ACCENTS = [
  "#7B93FF",
  "#5EB1A6",
  "#C58AF9",
  "#E9965A",
  "#E5717F",
  "#9A9DA4",
];

export function normalizeAccent(value) {
  const upper = String(value ?? "").trim().toUpperCase();
  return ORBIT_ACCENTS.find((hex) => hex.toUpperCase() === upper) ?? ORBIT_ACCENTS[0];
}

export function formatBytes(bytes = 0) {
  const n = Number(bytes) || 0;
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10 * 1024 ? 1 : 0)} KB`;
  return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

export function pathCrumbs(relPath = "") {
  const parts = String(relPath).split("/").filter(Boolean);
  const out = [{ label: "", path: "" }];
  let acc = "";
  for (const part of parts) {
    acc = acc ? `${acc}/${part}` : part;
    out.push({ label: part, path: acc });
  }
  return out;
}

const CODE_KEYWORDS = new Set([
  "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "for", "while", "loop",
  "if", "else", "match", "return", "use", "mod", "const", "static", "async", "await",
  "move", "ref", "type", "where", "true", "false", "self", "Self", "super", "crate",
  "function", "var", "class", "import", "export", "from", "default", "new", "try",
  "catch", "finally", "throw", "null", "undefined", "def", "None", "True", "False",
  "in", "not", "and", "or", "with", "as", "pass", "break", "continue", "switch", "case",
]);

function escHtml(text) {
  return String(text).replace(/[&<>"']/g, (ch) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[ch]);
}

// Lightweight syntax highlighter matching DESIGN-MINIMAL.md palette (no external deps).
export function highlightCodeLine(line = "", filePath = "") {
  const raw = String(line);
  const ext = (filePath.split(".").pop() || "").toLowerCase();
  const hashComment = ["py", "sh", "bash", "zsh", "toml", "yaml", "yml", "rb", "ini"].includes(ext);
  let out = "";
  let i = 0;
  while (i < raw.length) {
    if (raw[i] === "/" && raw[i + 1] === "/") {
      out += `<span class="syn-com">${escHtml(raw.slice(i))}</span>`;
      break;
    }
    if (hashComment && raw[i] === "#") {
      out += `<span class="syn-com">${escHtml(raw.slice(i))}</span>`;
      break;
    }
    if (raw[i] === '"' || raw[i] === "'" || raw[i] === "`") {
      const q = raw[i];
      let j = i + 1;
      while (j < raw.length && raw[j] !== q) {
        if (raw[j] === "\\") j += 1;
        j += 1;
      }
      j = Math.min(raw.length, j + 1);
      out += `<span class="syn-str">${escHtml(raw.slice(i, j))}</span>`;
      i = j;
      continue;
    }
    if (/[0-9]/.test(raw[i]) && (i === 0 || !/[A-Za-z0-9_]/.test(raw[i - 1]))) {
      let j = i + 1;
      while (j < raw.length && /[0-9a-fA-FxX._]/.test(raw[j])) j += 1;
      out += `<span class="syn-num">${escHtml(raw.slice(i, j))}</span>`;
      i = j;
      continue;
    }
    if (/[A-Za-z_]/.test(raw[i])) {
      let j = i + 1;
      while (j < raw.length && /[A-Za-z0-9_]/.test(raw[j])) j += 1;
      const word = raw.slice(i, j);
      if (CODE_KEYWORDS.has(word)) {
        out += `<span class="syn-kw">${escHtml(word)}</span>`;
      } else {
        out += escHtml(word);
      }
      i = j;
      continue;
    }
    out += escHtml(raw[i]);
    i += 1;
  }
  return out;
}

export const GIT_LANE_COLORS = ORBIT_ACCENTS;

export function gitLaneColor(index = 0) {
  const n = Math.abs(Math.trunc(Number(index) || 0));
  return GIT_LANE_COLORS[n % GIT_LANE_COLORS.length];
}

export function gitStatusTone(code = "M") {
  const c = String(code).trim().toUpperCase();
  if (c === "A" || c === "?") return "ok";
  if (c === "D" || c === "U") return "err";
  return "warn";
}

// Builds the inline SVG for one commit row's branch graph (matches Orbit desktop graph.rs).
export function gitGraphRowSvg(commit = {}, { rowHeight = 46, laneStep = 14, pad = 9, maxLanes = 1 } = {}) {
  const cols = Math.max(1, Number(maxLanes) || Number(commit.width) || 1);
  const w = pad * 2 + Math.max(0, cols - 1) * laneStep;
  const h = rowHeight;
  const mid = h / 2;
  const cx = (lane) => pad + lane * laneStep;
  const edges = Array.isArray(commit.edges) ? commit.edges : [];
  const paths = edges.map((edge) => {
    const color = gitLaneColor(edge.color);
    const x1 = cx(edge.from);
    const x2 = cx(edge.to);
    if (edge.half === "top") {
      const d = x1 === x2
        ? `M${x1} 0 L${x2} ${mid}`
        : `M${x1} 0 C${x1} ${mid * 0.55} ${x2} ${mid * 0.45} ${x2} ${mid}`;
      return `<path d="${d}" fill="none" stroke="${color}" stroke-width="1.6" stroke-linecap="round"/>`;
    }
    const d = x1 === x2
      ? `M${x1} ${mid} L${x2} ${h}`
      : `M${x1} ${mid} C${x1} ${mid + mid * 0.55} ${x2} ${mid + mid * 0.45} ${x2} ${h}`;
    return `<path d="${d}" fill="none" stroke="${color}" stroke-width="1.6" stroke-linecap="round"/>`;
  }).join("");
  const nx = cx(Number(commit.lane) || 0);
  const nodeColor = gitLaneColor(commit.color);
  const isMerge = Array.isArray(commit.parents) && commit.parents.length > 1;
  const node = isMerge
    ? `<circle cx="${nx}" cy="${mid}" r="4.2" fill="var(--surface)" stroke="${nodeColor}" stroke-width="2"/>`
    : `<circle cx="${nx}" cy="${mid}" r="3.6" fill="${nodeColor}"/>`;
  return `<svg class="git-graph-svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" aria-hidden="true">${paths}${node}</svg>`;
}

export function formatUsdCents(cents = 0) {
  const n = Math.max(0, Number(cents) || 0) / 100;
  return `$${n.toFixed(2).replace(".", ",")}`;
}

export function formatCompactCount(value = 0) {
  const n = Math.max(0, Number(value) || 0);
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(".", ",")}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n < 10_000 ? 1 : 0).replace(".", ",")}k`;
  return String(Math.round(n));
}

function inlineMd(escaped) {
  return escaped
    .replace(/`([^`]+)`/g, '<code class="note-code">$1</code>')
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/\[\[([^\]|]+)(?:\|([^\]]+))?\]\]/g, (_m, target, alias) => `<span class="note-wiki">${alias || target}</span>`);
}

// Minimal, XSS-safe Markdown renderer for vault notes on mobile.
export function renderNoteMarkdown(markdown = "") {
  const lines = String(markdown).replace(/\r\n?/g, "\n").split("\n");
  const out = [];
  let inCode = false;
  let codeBuf = [];
  let inList = false;
  const closeList = () => {
    if (inList) {
      out.push("</ul>");
      inList = false;
    }
  };
  for (const raw of lines) {
    if (raw.trim().startsWith("```")) {
      closeList();
      if (inCode) {
        out.push(`<pre class="note-pre">${escHtml(codeBuf.join("\n"))}</pre>`);
        codeBuf = [];
        inCode = false;
      } else {
        inCode = true;
      }
      continue;
    }
    if (inCode) {
      codeBuf.push(raw);
      continue;
    }
    const trimmed = raw.trim();
    if (!trimmed) {
      closeList();
      continue;
    }
    const heading = trimmed.match(/^(#{1,3})\s+(.+)$/);
    if (heading) {
      closeList();
      const lvl = heading[1].length;
      out.push(`<h${lvl + 1} class="note-h${lvl}">${inlineMd(escHtml(heading[2]))}</h${lvl + 1}>`);
      continue;
    }
    const task = trimmed.match(/^[-*]\s+\[([ xX])\]\s+(.+)$/);
    if (task) {
      if (!inList) { out.push('<ul class="note-list">'); inList = true; }
      const checked = task[1].toLowerCase() === "x";
      out.push(`<li class="note-task${checked ? " done" : ""}"><span class="note-chk">${checked ? "✓" : "○"}</span><span>${inlineMd(escHtml(task[2]))}</span></li>`);
      continue;
    }
    const bullet = trimmed.match(/^[-*]\s+(.+)$/);
    if (bullet) {
      if (!inList) { out.push('<ul class="note-list">'); inList = true; }
      out.push(`<li>${inlineMd(escHtml(bullet[1]))}</li>`);
      continue;
    }
    closeList();
    out.push(`<p class="note-p">${inlineMd(escHtml(trimmed))}</p>`);
  }
  closeList();
  if (inCode && codeBuf.length) {
    out.push(`<pre class="note-pre">${escHtml(codeBuf.join("\n"))}</pre>`);
  }
  return out.join("");
}

// Wide-screen desktop PWA layout (Orbit Server Phase 1c).
export const WIDE_BREAKPOINT = 900;
export const REMOTE_COLS_MIN = 20;
export const REMOTE_COLS_MAX = 500;
export const REMOTE_ROWS_MIN = 5;
export const REMOTE_ROWS_MAX = 200;

export function isWideViewport(width = 0) {
  return Number(width) >= WIDE_BREAKPOINT;
}

export function hasCapability(capabilities = [], name = "") {
  return Array.isArray(capabilities) && capabilities.includes(name);
}

/** Áreas que só o app do computador tem: o Orquestrador e a tela de uso não existem no
 *  orbit-server, e as telas delas ficariam vazias para sempre. */
export function desktopOnlyAreas(capabilities = []) {
  return !hasCapability(capabilities, "server");
}

export function clampRemoteSize(cols = 80, rows = 24) {
  const c = Math.round(Number(cols) || 80);
  const r = Math.round(Number(rows) || 24);
  return {
    cols: Math.max(REMOTE_COLS_MIN, Math.min(REMOTE_COLS_MAX, c)),
    rows: Math.max(REMOTE_ROWS_MIN, Math.min(REMOTE_ROWS_MAX, r)),
  };
}

export function computeTerminalSize(widthPx = 0, heightPx = 0, { cellWidth = 8.4, cellHeight = 19 } = {}) {
  const w = Math.max(0, Number(widthPx) || 0);
  const h = Math.max(0, Number(heightPx) || 0);
  const cols = Math.floor(w / Math.max(4, cellWidth));
  const rows = Math.floor(h / Math.max(10, cellHeight));
  return clampRemoteSize(cols, rows);
}

export function orbitXtermTheme(accent = ORBIT_ACCENTS[0], light = false) {
  if (light) {
    return {
      background: "#F9F9F8",
      foreground: "#1C1D20",
      cursor: accent,
      selectionBackground: "rgba(91, 108, 224, 0.22)",
      black: "#1C1D20",
      red: "#D1434B",
      green: "#2E8B57",
      yellow: "#B7791F",
      blue: "#4F67E8",
      magenta: "#8E4EC6",
      cyan: "#2D8A80",
      white: "#6E717A",
      brightBlack: "#8E929B",
      brightRed: "#E0525A",
      brightGreen: "#3AA368",
      brightYellow: "#D69E2E",
      brightBlue: "#7B93FF",
      brightMagenta: "#A970D8",
      brightCyan: "#43A89C",
      brightWhite: "#1C1D20",
    };
  }
  return {
    background: "#111214",
    foreground: "#F0F1F4",
    cursor: accent,
    selectionBackground: "rgba(123, 147, 255, 0.25)",
    black: "#18191C",
    red: "#EB6C78",
    green: "#72C686",
    yellow: "#E6AD55",
    blue: "#7B93FF",
    magenta: "#C58AF9",
    cyan: "#5EB1A6",
    white: "#D4D7DE",
    brightBlack: "#636773",
    brightRed: "#F28B94",
    brightGreen: "#8ED8A0",
    brightYellow: "#F0C37A",
    brightBlue: "#9BB0FF",
    brightMagenta: "#D7A9FF",
    brightCyan: "#7DC9BF",
    brightWhite: "#F8F9FB",
  };
}

// Same limit as `MAX_REMOTE_MESSAGE_BYTES` in orbit-core: encrypted and in base64 the message
// still has to fit the relay's 256 KiB frame.
export const MAX_REMOTE_MESSAGE_BYTES = 180 * 1024;

export function fitsRelayFrame(message) {
  const json = JSON.stringify(message);
  return json.length <= MAX_REMOTE_MESSAGE_BYTES
    && new TextEncoder().encode(json).length <= MAX_REMOTE_MESSAGE_BYTES;
}

/** Splits terminal input in parts of up to `max` UTF-16 units, never in the middle of a character. */
export function inputChunks(text, max = 16000) {
  const chunks = [];
  let start = 0;
  while (start < text.length) {
    let end = Math.min(start + max, text.length);
    const last = text.charCodeAt(end - 1);
    if (end < text.length && end - start > 1 && last >= 0xd800 && last <= 0xdbff) end -= 1;
    chunks.push(text.slice(start, end));
    start = end;
  }
  return chunks;
}

// Marca de cada agente. A da OpenAI e a do Gemini CLI são as oficiais, com as regras em
// `assets/brands/README.md` (sem tingir nem cortar); as do Claude e do Antigravity são desenhos
// genéricos, porque os donos pedem autorização.
const AGENT_MARKS = {
  codex: '<svg class="agent-mark official" viewBox="0 0 24 24" aria-hidden="true"><path d="M9.81648 9.47276V7.7074C9.81648 7.55872 9.87226 7.44716 10.0023 7.37291L13.5517 5.32883C14.0348 5.05012 14.6109 4.92009 15.2055 4.92009C17.4354 4.92009 18.8478 6.64833 18.8478 8.48794C18.8478 8.61797 18.8478 8.76665 18.8291 8.91534L15.1497 6.7597C14.9268 6.62967 14.7036 6.62967 14.4807 6.7597L9.81648 9.47276ZM18.1043 16.3484V12.13C18.1043 11.8698 17.9928 11.684 17.7698 11.554L13.1056 8.84091L14.6294 7.96746C14.7594 7.89321 14.871 7.89321 15.001 7.96746L18.5504 10.0115C19.5725 10.6063 20.26 11.8698 20.26 13.0962C20.26 14.5084 19.4238 15.8093 18.1043 16.3482V16.3484ZM8.7201 12.6319L7.19632 11.74C7.06629 11.6657 7.01052 11.5541 7.01052 11.4055V7.31731C7.01052 5.32901 8.53429 3.82371 10.597 3.82371C11.3776 3.82371 12.1021 4.08395 12.7155 4.54847L9.05477 6.66698C8.83183 6.79701 8.72028 6.98282 8.72028 7.24306V12.632L8.7201 12.6319ZM12 14.5273L9.81648 13.3009V10.6993L12 9.47294L14.1833 10.6993V13.3009L12 14.5273ZM13.403 20.1765C12.6224 20.1765 11.8979 19.9163 11.2845 19.4517L14.9452 17.3332C15.1682 17.2032 15.2797 17.0174 15.2797 16.7571V11.3682L16.8221 12.2601C16.9522 12.3343 17.008 12.4459 17.008 12.5946V16.6827C17.008 18.671 15.4655 20.1763 13.403 20.1763V20.1765ZM8.99881 16.0326L5.44944 13.9885C4.42731 13.3938 3.73985 12.1302 3.73985 10.9038C3.73985 9.47294 4.59465 8.19075 5.91396 7.6518V11.8886C5.91396 12.1489 6.02552 12.3347 6.24845 12.4647L10.8942 15.1591L9.37043 16.0326C9.2404 16.1068 9.12884 16.1068 8.99881 16.0326ZM8.79453 19.0801C6.69468 19.0801 5.15225 17.5006 5.15225 15.5494C5.15225 15.4007 5.1709 15.252 5.18938 15.1033L8.85013 17.2218C9.07307 17.3519 9.29618 17.3519 9.51911 17.2218L14.1833 14.5274V16.2928C14.1833 16.4415 14.1276 16.553 13.9975 16.6273L10.4482 18.6714C9.96498 18.9501 9.38891 19.0801 8.79435 19.0801H8.79453ZM13.403 21.2913C15.6515 21.2913 17.5283 19.6933 17.9558 17.5748C20.037 17.0359 21.375 15.0847 21.375 13.0964C21.375 11.7956 20.8176 10.532 19.8141 9.62144C19.907 9.23117 19.9628 8.84091 19.9628 8.45081C19.9628 5.79353 17.8071 3.80506 15.317 3.80506C14.8154 3.80506 14.3322 3.87931 13.849 4.04665C13.0127 3.22898 11.8606 2.70868 10.597 2.70868C8.34848 2.70868 6.47174 4.30671 6.04417 6.42521C3.96297 6.96416 2.625 8.91534 2.625 10.9036C2.625 12.2045 3.18243 13.468 4.1859 14.3786C4.093 14.7688 4.03722 15.1591 4.03722 15.5492C4.03722 18.2065 6.19285 20.195 8.68297 20.195C9.18462 20.195 9.6678 20.1207 10.151 19.9534C10.9871 20.771 12.1393 21.2913 13.403 21.2913Z"/></svg>',
  gemini: '<img class="agent-mark" alt="" src="data:image/png;base64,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">',
  claude: '<svg class="agent-mark" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 3v10M12.33 5.5 3.67 10.5M3.67 5.5l8.66 5"/></svg>',
  agy: '<svg class="agent-mark" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 11V2.6M4.8 5.8 8 2.6l3.2 3.2M3 13.6h10"/></svg>',
};

/** Marca do agente pelo id ou pelo nome que o computador manda ("Codex CLI"); vazio se não há. */
export function agentMark(name = "") {
  const text = String(name).toLowerCase();
  if (text.includes("codex")) return AGENT_MARKS.codex;
  if (text.includes("gemini")) return AGENT_MARKS.gemini;
  if (text.includes("claude")) return AGENT_MARKS.claude;
  if (text.includes("antigravity") || text === "agy") return AGENT_MARKS.agy;
  return "";
}

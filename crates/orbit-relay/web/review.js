// Comments on the lines of a diff, to send to an agent in one message. They stay on the phone, by
// project, until they are sent; the message goes through the agents' queue (queue.js), so it never
// answers a question the agent has open.

import { t } from "./i18n.js";

/** Part of the commented line that goes in the message. */
const MAX_QUOTED = 240;

/** Side and number of a line, or null when it can't be commented. */
function sideAndNumber(line) {
  if (line?.kind === "removed") return line.old_no == null ? null : ["old", line.old_no];
  if (line?.kind === "added" || line?.kind === "context") return line.new_no == null ? null : ["new", line.new_no];
  return null;
}

/** `src/main.rs:12`, with whatever it takes to find the line. */
export function placeOf({ path, commit, side, line }) {
  const at = `${path}:${line}`;
  if (commit) {
    const rev = commit.slice(0, 8);
    return side === "old" ? t("{0} (linha removida no commit {1})", at, rev) : t("{0} (commit {1})", at, rev);
  }
  return side === "old" ? t("{0} (linha removida)", at) : at;
}

function quoted(code) {
  const text = code.trim();
  const chars = [...text];
  return chars.length > MAX_QUOTED ? `${chars.slice(0, MAX_QUOTED).join("")}…` : text;
}

/** Where a commented line is now: same number and text, else the nearest one with the same text. */
function position(lines, comment) {
  let best = null;
  lines.forEach((line, index) => {
    const at = sideAndNumber(line);
    if (!at || at[0] !== comment.side || line.text !== comment.code) return;
    const distance = Math.abs(at[1] - comment.line);
    // A blank line or a lone `}` repeats: far away, it is not the same one.
    if (distance > 0 && comment.code.trim().length <= 2) return;
    if (!best || distance < best.distance) best = { distance, index };
  });
  return best?.index ?? null;
}

export class DiffReview {
  constructor() {
    this.clear();
  }

  /** Another computer: nothing here is about it. */
  clear() {
    this.byProject = new Map();
    this.nextId = 1;
    /** Comment being written: `{ workspace, id, path, commit, side, line, code, text }`. */
    this.draft = null;
  }

  /** In the order of the files and lines. */
  of(workspace) {
    return [...(this.byProject.get(String(workspace)) ?? [])]
      .sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : a.line - b.line || a.id - b.id));
  }

  /** Starts a comment on a line; false when the line takes none. */
  open(workspace, diff, index) {
    const line = diff.lines[index];
    const at = sideAndNumber(line);
    if (!at) return false;
    this.draft = {
      workspace: String(workspace), id: null, path: diff.path, commit: diff.commitOid ?? null, side: at[0], line: at[1], code: line.text, text: "",
    };
    return true;
  }

  edit(workspace, id) {
    const comment = this.of(workspace).find((item) => item.id === id);
    if (comment) this.draft = { ...comment, workspace: String(workspace) };
    return Boolean(comment);
  }

  /** Keeps what was written. Empty, a new comment is dropped and an old one stays as it was. */
  save() {
    const { draft } = this;
    this.draft = null;
    const text = draft?.text.trim();
    if (!text) return;
    const { workspace, ...comment } = { ...draft, text };
    const list = this.byProject.get(workspace) ?? [];
    if (comment.id == null) list.push({ ...comment, id: this.nextId++ });
    else this.byProject.set(workspace, list.map((item) => (item.id === comment.id ? comment : item)));
    if (!this.byProject.has(workspace)) this.byProject.set(workspace, list);
  }

  remove(workspace, id) {
    const id_ = String(workspace);
    this.byProject.set(id_, this.of(id_).filter((item) => item.id !== id));
  }

  /** Takes every comment of a project: a second tap finds none. */
  take(workspace) {
    const list = this.of(workspace);
    this.byProject.delete(String(workspace));
    return list;
  }

  /** The computer did not accept the message: the comments come back. */
  giveBack(workspace, comments) {
    const id = String(workspace);
    this.byProject.set(id, [...comments, ...(this.byProject.get(id) ?? [])]);
  }

  /** The message the agent gets, with every comment; "" without comments. */
  message(workspace, root) {
    const list = this.of(workspace);
    if (!list.length) return "";
    const head = list.length === 1
      ? t("Revisei o código e deixei um comentário. Faça o ajuste pedido:")
      : t("Revisei o código e deixei comentários. Faça os ajustes pedidos em cada ponto:");
    const items = list.map((comment, index) => {
      const code = quoted(comment.code);
      return `\n\n${index + 1}. ${placeOf(comment)}${code ? `\n> ${code}` : ""}\n${comment.text}`;
    });
    return [head, root ? `\n${t("Os caminhos partem de {0}.", root)}` : "", ...items].join("")
      .replace(/[\u0000-\u0009\u000b-\u001f\u007f-\u009f]/g, " ");
  }

  /** Comments of a diff, by the index of the line each one is under. */
  onDiff(workspace, diff) {
    const found = new Map();
    for (const comment of this.of(workspace)) {
      if (comment.path !== diff.path || comment.commit !== (diff.commitOid ?? null)) continue;
      const index = position(diff.lines, comment);
      if (index != null) found.set(index, [...(found.get(index) ?? []), comment]);
    }
    return found;
  }
}

/** Lines of a diff. With `comments`, a tap on a line opens a comment on it. */
export function renderDiffLines(lines, comments, { escapeHtml }) {
  return lines.map((line, index) => {
    const sign = line.kind === "added" ? "+" : line.kind === "removed" ? "-" : line.kind === "context" ? " " : "";
    const number = (line.kind === "added" ? line.new_no : line.kind === "removed" ? line.old_no : line.new_no ?? line.old_no) ?? "";
    const can = comments && sideAndNumber(line);
    const gutter = can
      ? `<button type="button" class="diff-ln" aria-label="${t("Comentar a linha {0}", number)}">${number}</button>`
      : `<span class="diff-ln">${number}</span>`;
    const notes = (comments?.get(index) ?? []).map((comment) => `<button type="button" class="diff-note" data-review-edit="${comment.id}">${escapeHtml(comment.text)}</button>`).join("");
    return `<div class="diff-line ${escapeHtml(line.kind)}${can ? " can-comment" : ""}"${can ? ` data-review-line="${index}"` : ""}>${gutter}<span class="diff-sign">${sign}</span><span class="diff-txt">${escapeHtml(line.text)}</span></div>${notes}`;
  }).join("");
}

/** Bar with the total, where the comments are read whole and sent. */
export function renderReviewBar(review, workspace) {
  const count = review.of(workspace).length;
  if (!count) return "";
  return `<div class="review-bar"><span>${count === 1 ? t("1 comentário") : t("{0} comentários", count)}</span><button class="button compact primary" data-open-sheet="review-send">${t("Ver e enviar")}</button></div>`;
}

export function renderCommentSheet({ draft }, { escapeHtml }) {
  return `<div class="sheet-grabber"></div>
    <div class="sheet-head"><h3>${t("Comentar a linha")}</h3></div>
    <form class="sheet-stack" id="review-form">
      <div class="review-line"><small class="mono">${escapeHtml(placeOf(draft))}</small><code>${escapeHtml(draft.code.trim() || " ")}</code></div>
      <textarea class="field prompt-field" id="review-text" rows="4" aria-label="${t("Comentário")}" placeholder="${t("O que mudar aqui?")}">${escapeHtml(draft.text)}</textarea>
      <div class="decision-actions">
        ${draft.id == null
    ? `<button type="button" class="button subtle" data-action="sheet-close">${t("Cancelar")}</button>`
    : `<button type="button" class="button danger-soft" data-review-remove="${draft.id}">${t("Apagar")}</button>`}
        <button type="submit" class="button primary">${t("Guardar")}</button>
      </div>
    </form>`;
}

/**
 * The whole message, who gets it and the button that sends it. `reason` says why it may wait.
 * With `to`, the name of an agent, there is no one else to pick.
 */
export function renderSendSheet({ message, to = "", agents = [], target, reason }, { escapeHtml }) {
  const options = [`<option value="">${t("Primeiro agente livre")}</option>`,
    ...agents.map((agent) => `<option value="${escapeHtml(agent.session_id)}"${agent.session_id === target ? " selected" : ""}>${escapeHtml(agent.title)}</option>`)];
  return `<div class="sheet-grabber"></div>
    <div class="sheet-head"><h3>${t("Enviar ao agente")}</h3></div>
    <div class="sheet-stack">
      <pre class="review-message" tabindex="0">${escapeHtml(message)}</pre>
      ${to ? `<p class="review-to">${escapeHtml(t("Para {0}", to))}</p>` : `<select class="field" id="review-target" aria-label="${t("Para")}">${options.join("")}</select>`}
      <p class="push-hint">${escapeHtml(reason || t("Entra na fila do projeto e sai quando o agente estiver livre."))}</p>
      <div class="decision-actions">
        <button type="button" class="button subtle" data-action="sheet-close">${t("Voltar")}</button>
        <button type="button" class="button primary" ${to ? "data-work-send" : "data-review-send"}>${t("Enviar")}</button>
      </div>
    </div>`;
}

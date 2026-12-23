// Past conversations of the agents, on the phone: find one and continue it. The phone never names a
// file or a folder: it sends back the id the computer gave, and the computer looks for it again.

import { t } from "./i18n.js";
import { agentNames } from "./library.js";
import { agentMark, folderName, relativeTime } from "./ui.js";

const REFUSALS = {
  gone: t("Esta conversa não está mais lá. A lista foi atualizada."),
  folder: t("A pasta desta conversa foi apagada, então o agente não tem onde continuar."),
  agent: t("O agente desta conversa não está instalado no computador."),
  workspace: t("Este projeto foi fechado. Abra um projeto para continuar a conversa."),
  limit: t("O servidor já tem o máximo de sessões abertas. Feche uma e tente de novo."),
  start: t("O agente não abriu. Tente pelo computador para ver o erro."),
  timeout: t("Sem resposta ainda. Veja se a aba abriu antes de tentar de novo."),
  offline: t("Sem conexão. Tente de novo quando ela voltar."),
};

/** What the person reads when the conversation did not continue. */
export function refusalText(code) {
  return Object.hasOwn(REFUSALS, code) ? REFUSALS[code] : t("O computador não conseguiu fazer isso.");
}

/** Without accents and in lower case, as the computer compares. */
const fold = (text) => String(text ?? "").normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/**
 * What the list shows and what waits for the computer. `send` returns whether the message went out.
 */
export class PhoneConversations {
  constructor({ send }) {
    this.send = send;
    this.clear();
  }

  /** Another project or computer. */
  clear() {
    this.workspace = null;
    this.everywhere = false;
    this.query = "";
    /** Answer without a search: `{ items, truncated }`. The search starts from it. */
    this.recent = null;
    /** Answer to a search: `{ query, items, truncated, partial }`. */
    this.found = null;
    this.loading = false;
    this.failed = null;
    /** The project may have none: the first answer decides where to look. */
    this.fresh = true;
    /** Conversation on the screen, as it was in the list. */
    this.picked = null;
    this.skipPermissions = false;
    this.refused = null;
    this.scroll = 0;
  }

  /** Opens the list of a project; what was read before stays on the screen while it is read again. */
  open(workspace) {
    const id = String(workspace);
    if (this.workspace !== id) this.clear();
    Object.assign(this, { workspace: id, query: "", found: null, picked: null, refused: null, scroll: 0 });
    return this.load();
  }

  load() {
    const query = this.query.trim();
    this.failed = null;
    this.loading = this.send({
      type: "list_conversations",
      workspace_id: this.workspace,
      ...(query ? { query } : {}),
      ...(this.everywhere ? { everywhere: true } : {}),
    });
    if (!this.loading) this.failed = REFUSALS.offline;
    return this.loading;
  }

  /** What was typed. Returns whether the computer has to be asked. */
  search(query) {
    const before = this.query.trim();
    this.query = query;
    this.scroll = 0;
    const now = query.trim();
    if (now === before) return false;
    this.loading = Boolean(now) || !this.recent;
    return this.loading;
  }

  look(everywhere) {
    if (this.everywhere === everywhere) return;
    Object.assign(this, { everywhere, recent: null, found: null, fresh: false, scroll: 0 });
    this.load();
  }

  /** A new connection: what was waiting for an answer will not get one. */
  reconnected() {
    if (this.workspace !== null) this.load();
  }

  onList(message) {
    if (String(message.workspace_id) !== this.workspace || Boolean(message.everywhere) !== this.everywhere) return;
    const query = String(message.query ?? "");
    const answer = {
      query,
      items: Array.isArray(message.items) ? message.items : [],
      truncated: Boolean(message.truncated),
      partial: Boolean(message.partial),
    };
    if (query) this.found = answer;
    else this.recent = answer;
    if (query === this.query.trim()) this.loading = false;
    if (!query && this.fresh) {
      this.fresh = false;
      if (!answer.items.length) this.look(true);
    }
  }

  fail(text) {
    this.loading = false;
    this.failed = text;
  }

  /** What the list shows now. While the computer reads the texts, the names already here answer. */
  shown() {
    const query = this.query.trim();
    if (!query) return this.recent;
    if (this.found?.query === query) return this.found;
    if (!this.recent) return null;
    const words = fold(query).split(/\s+/);
    const items = this.recent.items.filter((item) => {
      const text = fold([item.title, item.last_prompt, item.branch, item.path].filter(Boolean).join("\n"));
      return words.every((word) => text.includes(word));
    });
    return { query, items, truncated: false, partial: false };
  }

  pick(id) {
    const item = this.shown()?.items.find((one) => one.id === id);
    if (!item) return;
    this.picked = item;
    this.refused = null;
    this.skipPermissions = false;
  }

  back() {
    this.picked = null;
    this.refused = null;
  }

  /** The message that continues the conversation on the screen. */
  request({ permissions = false } = {}) {
    const { picked } = this;
    if (!picked || picked.missing) return null;
    this.refused = null;
    return {
      type: "resume_conversation",
      workspace_id: this.workspace,
      id: picked.id,
      ...(permissions && this.skipPermissions && !picked.open ? { skip_permissions: true } : {}),
    };
  }

  /** Returns whether it was about the conversation on the screen. */
  onRefused({ id, code }) {
    if (!this.picked || (id !== undefined && this.picked.id !== id)) return false;
    this.refused = code;
    if (code === "gone") this.load();
    return true;
  }
}

function renderRow(item, { escapeHtml }) {
  const below = item.snippet || item.last_prompt;
  const about = [folderName(item.path), item.branch, relativeTime(item.updated * 1000)].filter(Boolean).join(" · ");
  return `<button class="conv-row" data-conv="pick" data-id="${escapeHtml(item.id)}">
    ${agentMark(item.agent)}
    <span class="conv-main">
      <strong>${escapeHtml(item.title)}</strong>
      ${below ? `<span class="conv-below">${escapeHtml(below)}</span>` : ""}
      <small>${escapeHtml(about)}${item.open ? ` · <em>${t("aberta")}</em>` : ""}${item.missing ? ` · ${t("pasta apagada")}` : ""}</small>
    </span>
  </button>`;
}

/** The list: what the search changes on the screen. */
export function renderConversationResults(conversations, tools) {
  const { escapeHtml } = tools;
  const list = conversations.shown();
  const notes = [];
  if (conversations.failed) notes.push(`<p class="notice" role="alert">${escapeHtml(conversations.failed)}</p>`);
  if (!list) return notes.join("") || `<p class="empty-note" role="status">${t("Lendo as conversas…")}</p>`;
  const searching = conversations.loading && conversations.query.trim();
  if (searching) notes.push(`<p class="conv-note" role="status">${t("Procurando no texto das conversas…")}</p>`);
  if (list.items.length) {
    notes.push(`<div class="list-group">${list.items.map((item) => renderRow(item, tools)).join("")}</div>`);
  } else if (!searching && !conversations.loading) {
    notes.push(`<p class="empty-note">${conversations.query.trim() ? t("Nenhuma conversa com essas palavras.") : t("Nenhuma conversa aqui ainda.")}</p>`);
    if (!conversations.everywhere) notes.push(`<button class="button subtle wide" data-conv="everywhere">${t("Procurar em todas as pastas")}</button>`);
  }
  if (list.partial) notes.push(`<p class="conv-note">${t("São muitas conversas, e a leitura parou antes do fim. Busque por uma palavra do título.")}</p>`);
  if (list.truncated) notes.push(`<p class="conv-note">${t("Há mais conversas. Use a busca para achar as outras.")}</p>`);
  return notes.join("");
}

function renderPicked(conversations, tools) {
  const { escapeHtml, online, starting, permissions, server } = tools;
  const { picked, refused, skipPermissions } = conversations;
  const facts = [
    [t("Agente"), agentNames([picked.agent])],
    [t("Pasta"), picked.path],
    ...(picked.branch ? [["Branch", picked.branch]] : []),
    [t("Última atividade"), relativeTime(picked.updated * 1000)],
  ];
  const quote = (label, text) => (text ? `<div><p class="label">${label}</p><p class="conv-quote">${escapeHtml(text)}</p></div>` : "");
  const option = (skip, label) => `<button type="button" class="seg-option${skipPermissions === skip ? " active" : ""}" data-conv="permissions" data-skip="${skip ? "1" : ""}" aria-pressed="${skipPermissions === skip}">${label}</button>`;
  let note = "";
  if (picked.missing) note = REFUSALS.folder;
  else if (picked.open) note = server ? t("Esta conversa já está aberta no servidor. Você vai para a aba dela.") : t("Esta conversa já está aberta no computador. Você vai para a aba dela.");
  const label = picked.open ? t("Ir para a aba") : t("Continuar conversa");
  return `<div class="conv-picked sheet-stack">
    <button class="crumb-btn lib-back" data-conv="back">← ${t("Conversas")}</button>
    <h3 class="conv-title">${escapeHtml(picked.title)}</h3>
    ${refused ? `<p class="notice" role="alert">${escapeHtml(refusalText(refused))}</p>` : ""}
    ${quote(t("Achado no texto"), picked.snippet)}
    ${quote(t("Último pedido"), picked.last_prompt)}
    <dl class="lib-facts">${facts.map(([name, value]) => `<dt>${name}</dt><dd>${escapeHtml(value)}</dd>`).join("")}</dl>
    ${note ? `<p class="conv-note">${note}</p>` : ""}
    ${permissions && !picked.open && !picked.missing ? `<div class="seg full" role="group" aria-label="${t("Modo de permissões")}">${option(false, t("Pedir permissão"))}${option(true, t("Pular permissões"))}</div>` : ""}
    ${picked.missing ? "" : `<button class="button primary large wide" data-conv="resume" ${starting || !online ? "disabled" : ""}>${starting ? t("Abrindo…") : label}</button>`}
  </div>`;
}

/** The whole sheet. `tools`: `escapeHtml`, `online`, `starting`, `server` and `permissions`. */
export function renderConversations(conversations, tools) {
  const { escapeHtml } = tools;
  const grabber = '<div class="sheet-grabber"></div>';
  if (conversations.picked) return `${grabber}${renderPicked(conversations, tools)}`;
  const option = (everywhere, label) => `<button type="button" class="seg-option${conversations.everywhere === everywhere ? " active" : ""}" data-conv="${everywhere ? "everywhere" : "project"}" aria-pressed="${conversations.everywhere === everywhere}">${label}</button>`;
  return `${grabber}
    <div class="sheet-head"><h3>${t("Conversas antigas")}</h3><button class="text-button accent" data-action="sheet-close" style="min-height:36px">${t("Fechar")}</button></div>
    <div class="conv-tools">
      <input id="conversation-search" class="field" type="search" enterkeyhint="search" maxlength="200" placeholder="${t("Buscar no título ou no texto…")}" aria-label="${t("Buscar conversas")}" value="${escapeHtml(conversations.query)}" autocomplete="off" autocapitalize="off" autocorrect="off" spellcheck="false">
      <div class="seg full" role="group" aria-label="${t("Onde procurar")}">${option(false, t("Este projeto"))}${option(true, t("Todas as pastas"))}</div>
    </div>
    <div class="conv-list" id="conversation-list">${renderConversationResults(conversations, tools)}</div>`;
}

// The conversation of an agent tab as messages, read by the computer from the agent's own history.
// State and markup only; app.js draws it and talks to the computer. Tests in tests/chat.test.mjs.

import { t } from "./i18n.js";
import { renderNoteMarkdown } from "./ui.js";

/** An answer that does not come in this time was lost with the connection. */
const LOST_MS = 8000;
/** A message the history does not show by then was not one (`/model`, an answer to a menu). */
const PENDING_MS = 20000;

const flat = (text) => String(text ?? "").replace(/\s+/g, " ").trim();

const isUser = (item) => item.kind === "user";

/** A message and what came before it, to find its place again after the oldest ones leave. */
const anchor = (items, at) => (at < 0 ? null : JSON.stringify([items[at - 1] ?? null, items[at]]));

/** `send` returns whether the message went out. */
export class PhoneChat {
  constructor({ send }) {
    this.send = send;
    this.clear();
  }

  /** Another computer. */
  clear() {
    /** View picked by the person in each tab. */
    this.picked = new Map();
    this.open(null);
  }

  /** Another tab. */
  open(session) {
    Object.assign(this, {
      session,
      revision: null,
      items: [],
      earlier: false,
      /** Whether the computer knows the conversation; `null` until it says. */
      known: null,
      /** Sent from here and not in the history yet: `{ text, shown, after, at }`. */
      pending: [],
      expanded: new Set(),
      askedAt: 0,
      again: false,
    });
  }

  /** Asks for what changed. One question at a time: what changes meanwhile is asked after it. */
  ask(now = Date.now()) {
    if (!this.session) return false;
    if (this.askedAt && now - this.askedAt < LOST_MS) {
      this.again = true;
      return false;
    }
    const sent = this.send({
      type: "read_chat",
      session_id: this.session,
      ...(this.revision ? { revision: this.revision } : {}),
    });
    this.askedAt = sent ? now : 0;
    this.again = false;
    return sent;
  }

  /** The connection is another one: the answer to the last question will not come. */
  reconnected() {
    this.askedAt = 0;
  }

  /** Returns whether there is something new to draw. */
  onChat(message) {
    if (message.session_id !== this.session) return false;
    this.askedAt = 0;
    const before = this.known;
    if (!message.revision) {
      // `/clear` starts one with nothing in it yet: the view stays, empty.
      const had = this.items.length > 0;
      Object.assign(this, { revision: null, items: [], earlier: false, known: Boolean(before) });
      return had || before === null;
    }
    this.known = true;
    this.revision = message.revision;
    if (!Array.isArray(message.items)) return !before;
    this.items = message.items;
    this.earlier = Boolean(message.earlier);
    this.settle();
    return true;
  }

  /** The computer did not answer: the terminal is what there is. Returns whether that is new. */
  giveUp() {
    if (this.known !== null) return false;
    this.known = false;
    return true;
  }

  /** `"chat"` or `"terminal"`. While the computer does not say, the conversation is awaited. */
  view() {
    if (!this.session || this.known === false) return "terminal";
    return this.picked.get(this.session) ?? "chat";
  }

  pick(view) {
    this.picked.set(this.session, view);
  }

  /** A message sent from here shows at once, until the history has it. */
  sent(message, now = Date.now()) {
    const text = flat(message);
    if (!text || !this.known) return;
    this.pending.push({ text, shown: message.trim(), after: anchor(this.items, this.items.findLastIndex(isUser)), at: now });
  }

  /** Takes out of the pending ones those the history has now, and the ones sent before them: they
   *  arrive in order. Attached files add text to them. */
  settle() {
    const taken = new Set();
    let arrived = -1;
    this.pending.forEach(({ text, after }, index) => {
      const start = this.items.findLastIndex((item, at) => isUser(item) && anchor(this.items, at) === after);
      const found = this.items.findIndex((item, at) => at > start && !taken.has(at) && isUser(item) && flat(item.text).includes(text));
      if (found < 0) return;
      taken.add(found);
      arrived = index;
    });
    this.pending = this.pending.slice(arrived + 1);
  }

  /** The agent is free and these never came to the history. Returns whether any is gone. */
  dropStale(running, now = Date.now()) {
    const kept = running ? this.pending : this.pending.filter(({ at }) => now - at < PENDING_MS);
    const gone = kept.length < this.pending.length;
    this.pending = kept;
    return gone;
  }

  toggle(key) {
    if (!this.expanded.delete(key)) this.expanded.add(key);
  }
}

const VERBS = {
  read: [t("leu"), (n) => t("leu {0} arquivos", n)],
  edit: [t("editou"), (n) => t("editou {0} arquivos", n)],
  run: [t("rodou"), (n) => t("rodou {0} comandos", n)],
  search: [t("buscou"), (n) => t("fez {0} buscas", n)],
  web: [t("consultou"), (n) => t("consultou {0} páginas", n)],
  agent: [t("chamou um agente"), (n) => t("chamou {0} agentes", n)],
  tool: [t("usou"), (n) => t("usou {0} ferramentas", n)],
};

const verbOf = (action) => (Object.hasOwn(VERBS, action.what) ? action.what : "tool");

/** One action, such as "rodou cargo test (falhou)". */
export function actionText(action) {
  const [verb] = VERBS[verbOf(action)];
  const text = action.subject ? `${verb} ${action.subject}` : verb;
  return action.failed ? t("{0} (falhou)", text) : text;
}

const capital = (text) => text.charAt(0).toUpperCase() + text.slice(1);

/** What a group of actions did, in one line. The same file read twice counts once. */
export function actionsLine(actions, more = 0) {
  const groups = new Map();
  for (const action of actions) {
    const verb = verbOf(action);
    if (!groups.has(verb)) groups.set(verb, new Map());
    const group = groups.get(verb);
    const key = action.subject || group.size;
    // Tried again and worked: the last one tells.
    group.set(key, action);
  }
  const parts = [...groups].map(([verb, group]) => {
    const list = [...group.values()];
    if (list.length === 1) return actionText(list[0]);
    const text = VERBS[verb][1](list.length);
    const failed = list.filter((action) => action.failed).length;
    return failed ? t("{0} ({1} com falha)", text, failed) : text;
  });
  if (more) parts.push(t("mais {0}", more));
  return capital(parts.join(" · "));
}

/** Items have no id, and the oldest leave as others come: a group is known by how it starts. */
const groupKey = (item) => JSON.stringify(item.actions?.[0] ?? null);

function renderItem(item, chat, seen, { escapeHtml, icon }) {
  const cut = item.cut ? `<p class="chat-note">${t("Mensagem cortada. O resto está no terminal.")}</p>` : "";
  if (item.kind === "user") return `<div class="chat-me">${escapeHtml(item.text)}${cut}</div>`;
  if (item.kind === "agent") return `<div class="chat-agent">${renderNoteMarkdown(item.text)}${cut}</div>`;
  if (item.kind !== "actions" || !item.actions?.length) return "";
  const start = groupKey(item);
  const nth = seen.get(start) ?? 0;
  seen.set(start, nth + 1);
  const key = `${nth}${start}`;
  const line = escapeHtml(actionsLine(item.actions, item.more));
  const failed = item.actions.some((action) => action.failed) ? " failed" : "";
  if (item.actions.length === 1 && !item.more) return `<p class="chat-did${failed}"><span>${line}</span></p>`;
  const open = chat.expanded.has(key);
  const list = open
    ? `<ul class="chat-steps">${item.actions.map((action) => `<li${action.failed ? ' class="failed"' : ""}>${escapeHtml(capital(actionText(action)))}</li>`).join("")}</ul>`
    : "";
  return `<button class="chat-did${failed}" data-chat-more="${escapeHtml(key)}" aria-expanded="${open}"><span>${line}</span>${icon("chev-down", "icon-xs")}</button>${list}`;
}

/** The messages. `running`: the agent is at work. */
export function renderChat(chat, { running }, helpers) {
  const { escapeHtml } = helpers;
  if (chat.known === null) return `<p class="chat-empty">${t("Lendo a conversa…")}</p>`;
  const seen = new Map();
  const items = chat.items.map((item) => renderItem(item, chat, seen, helpers)).join("");
  const pending = chat.pending.map(({ shown }) => `<div class="chat-me pending">${escapeHtml(shown)}</div>`).join("");
  const earlier = chat.earlier ? `<p class="chat-note first">${t("As mensagens mais antigas ficam no computador.")}</p>` : "";
  const working = running ? `<p class="chat-working" role="status">${t("Trabalhando…")}</p>` : "";
  return `${earlier}${items}${pending}${working}` || `<p class="chat-empty">${t("Nenhuma mensagem ainda.")}</p>`;
}

/** "Conversa | Terminal". */
export function renderViewTabs(view) {
  const tab = (name, label) => `<button role="tab" data-chat-view="${name}" aria-selected="${view === name}">${label}</button>`;
  return `<div class="view-tabs" role="tablist" aria-label="${t("Modo de exibição")}">${tab("chat", t("Conversa"))}${tab("terminal", t("Terminal"))}</div>`;
}

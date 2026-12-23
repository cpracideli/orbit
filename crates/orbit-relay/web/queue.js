// The agents' queue on the phone: what the computer says it has, the requests on their way to it
// and the screen. The computer decides when each one goes out.

import { t } from "./i18n.js";

const ERRORS = {
  workspace: t("Este projeto foi fechado no computador."),
  target: t("Essa aba fechou. Escolha outro agente."),
};

export class PhoneQueue {
  /**
   * `send(message)` returns false when there is no connection; `refused(entry, reason)` is called
   * when the computer does not take a request.
   */
  constructor({ send, refused = () => {}, newId = () => crypto.randomUUID() }) {
    this.send = send;
    this.refused = refused;
    this.newId = newId;
    this.clear();
  }

  /** Another computer: nothing here is about it. */
  clear() {
    this.tasks = [];
    this.agents = [];
    this.pause = null;
    this.loaded = false;
    /** Requests the computer has not confirmed, by `request_id`. */
    this.sending = new Map();
    /** Text not sent yet and chosen tab, by project. */
    this.drafts = new Map();
    this.targets = new Map();
    /** Request whose removal waits for a second tap. */
    this.removing = null;
  }

  onState({ tasks, agents, pause }) {
    this.tasks = Array.isArray(tasks) ? tasks : [];
    this.agents = Array.isArray(agents) ? agents : [];
    this.pause = pause ?? null;
    this.loaded = true;
  }

  of(workspace) {
    const id = String(workspace);
    const mine = (item) => String(item.workspace_id) === id;
    const tasks = this.tasks.filter(mine);
    return {
      running: tasks.filter((task) => task.state === "running"),
      waiting: tasks.filter((task) => task.state === "waiting"),
      done: tasks.filter((task) => task.state === "done").reverse(),
      // Only an Orbit Server keeps these: the agent stopped halfway with nobody watching.
      stopped: tasks.filter((task) => task.state === "stopped"),
      sending: [...this.sending.values()].filter(mine),
      agents: this.agents.filter(mine),
    };
  }

  /** The chosen tab, if it is still there. */
  targetOf(workspace) {
    const target = this.targets.get(String(workspace)) ?? "";
    return this.of(workspace).agents.some((agent) => agent.session_id === target) ? target : "";
  }

  message(entry) {
    return {
      type: "queue_add",
      request_id: entry.request_id,
      workspace_id: entry.workspace_id,
      text: entry.text,
      ...(entry.target ? { target: entry.target } : {}),
    };
  }

  /** Takes the draft of a project. The field empties at once, so a second tap has nothing to send. */
  add(workspace) {
    const id = String(workspace);
    const text = (this.drafts.get(id) ?? "").trim();
    if (!text) return null;
    this.drafts.delete(id);
    return this.put(id, text);
  }

  /**
   * `target` is the chosen tab unless one is given; `giveBack` gets the request back when the
   * computer refuses it, by default the field does.
   */
  put(workspace, text, { target = this.targetOf(workspace), giveBack = null } = {}) {
    const id = String(workspace);
    const entry = { request_id: this.newId(), workspace_id: id, text, target, giveBack };
    this.sending.set(entry.request_id, entry);
    this.send(this.message(entry));
    return entry;
  }

  /** New connection: what was not confirmed goes again, with the same id. */
  resume() {
    this.send({ type: "watch_queue" });
    for (const entry of this.sending.values()) this.send(this.message(entry));
  }

  onAdded({ request_id: id, error }) {
    const entry = this.sending.get(id);
    if (!entry) return;
    this.sending.delete(id);
    if (!error) return;
    if (entry.giveBack) {
      entry.giveBack();
    } else {
      // The text goes back to the field, before whatever was typed meanwhile.
      const typed = this.drafts.get(entry.workspace_id);
      this.drafts.set(entry.workspace_id, typed ? `${entry.text}\n${typed}` : entry.text);
    }
    this.refused(entry, ERRORS[error] ?? t("O computador não aceitou o pedido."));
  }

  /** Copies a request that stopped halfway to the field, for the person to change and send. */
  reuse(id) {
    const task = this.tasks.find((item) => item.id === id);
    if (!task || task.truncated) return;
    const workspace = String(task.workspace_id);
    const typed = this.drafts.get(workspace);
    this.drafts.set(workspace, typed ? `${task.text}\n${typed}` : task.text);
  }

  remove(id) {
    this.removing = null;
    this.send({ type: "queue_remove", id });
  }

  /** `paused` says what to do, not "switch": two taps in a row do not undo each other. */
  setPaused(paused) {
    this.send({ type: "queue_pause", paused });
  }
}

/** A time of day; with the date when it is not within a day, as a weekly limit can be. */
function clock(seconds) {
  const at = new Date(seconds * 1000);
  const time = { hour: "2-digit", minute: "2-digit" };
  const far = at - Date.now() > 86_400_000;
  return at.toLocaleString([], far ? { day: "2-digit", month: "2-digit", ...time } : time);
}

/** Why nothing goes out, or "" when there is nothing to explain. */
export function queueReason({ waiting, agents }, pause, server = false) {
  if (pause === "asked") return t("Fila pausada.");
  if (!waiting.length) return "";
  if (pause === "restored") {
    return server
      ? t("A fila voltou pausada porque o servidor reiniciou.")
      : t("A fila voltou pausada porque o Orbit foi reaberto.");
  }
  if (pause) return t("A fila pausou porque um agente parou no meio de um pedido. Veja a aba dele antes de retomar.");
  if (!agents.length) return t("Abra um agente neste projeto para a fila começar.");
  if (agents.some((agent) => !agent.hold)) return "";
  if (agents.every((agent) => agent.hold === "limit")) {
    const resets = agents.map((agent) => agent.hold_until).filter(Number.isFinite);
    return resets.length
      ? t("Limite de uso atingido. A fila continua sozinha a partir de {0}.", clock(Math.min(...resets)))
      : t("Limite de uso atingido. A fila continua sozinha quando ele voltar.");
  }
  const asking = agents.find((agent) => agent.hold === "asking");
  if (asking) return t("{0} espera uma resposta sua.", asking.title);
  const draft = agents.find((agent) => agent.hold === "draft");
  if (draft) return t("{0} tem um texto digitado e não enviado. Envie ou apague para a fila seguir.", draft.title);
  return "";
}

/**
 * Queue of a project. `titleOf` gives the title of a tab; `since` tells how long ago, in words;
 * `server` is true when the queue is on an Orbit Server and not on a computer.
 */
export function renderQueue(queue, workspace, { escapeHtml, icon, titleOf, since, server = false }) {
  const mine = queue.of(workspace);
  const { running, waiting, done, stopped, sending, agents } = mine;
  const name = (session) => agents.find((agent) => agent.session_id === session)?.title ?? titleOf(session) ?? t("aba fechada");
  const row = (task, meta, action = "") => `<div class="queue-item ${task.state ?? "sending"}">
      <div class="queue-copy"><p class="queue-text">${escapeHtml(task.text)}</p>${task.truncated ? `<small>${server ? t("O texto continua no servidor.") : t("O texto continua no computador.")}</small>` : ""}<small>${escapeHtml(meta)}</small></div>${action}
    </div>`;
  const waitingRow = (task) => {
    const halfway = task.state === "stopped";
    const goes = task.target ? t("Para {0}", name(task.target)) : t("Para o primeiro agente livre");
    const meta = halfway ? t("Parou no meio em {0} e não sai de novo sozinho.", name(task.session_id)) : goes;
    if (queue.removing === task.id) {
      return `${row(task, meta)}<div class="queue-confirm"><button class="text-button" data-queue-keep>${t("Cancelar")}</button><button class="text-button danger" data-queue-drop="${task.id}">${t("Tirar da fila")}</button></div>`;
    }
    const again = halfway && !task.truncated ? `<div class="queue-confirm"><button class="text-button accent" data-queue-reuse="${task.id}">${t("Copiar para o campo")}</button></div>` : "";
    return row(task, meta, `${halfway ? jump(task) : ""}<button class="icon-button" data-queue-remove="${task.id}" aria-label="${t("Tirar da fila")}">${icon("x", "icon-sm")}</button>`) + again;
  };
  const doing = (task) => {
    const agent = agents.find((agent) => agent.session_id === task.session_id);
    if (agent?.hold !== "limit") return t("{0} está fazendo · {1}", name(task.session_id), since(task.started_at));
    return Number.isFinite(agent.hold_until)
      ? t("{0} está no limite de uso até {1}", agent.title, clock(agent.hold_until))
      : t("{0} está no limite de uso", agent.title);
  };
  const jump = (task) => (titleOf(task.session_id)
    ? `<button class="icon-button" data-session="${escapeHtml(task.session_id)}" aria-label="${t("Abrir a aba")}">${icon("terminal", "icon-sm")}</button>` : "");
  const rows = [
    ...stopped.map(waitingRow),
    ...running.map((task) => row(task, doing(task), jump(task))),
    ...waiting.map(waitingRow),
    ...sending.map((entry) => row(entry, server ? t("Enviando ao servidor…") : t("Enviando ao computador…"))),
  ];
  const reason = queueReason(mine, queue.pause, server);
  const target = queue.targetOf(workspace);
  const options = [`<option value="">${t("Primeiro agente livre")}</option>`,
    ...agents.map((agent) => `<option value="${escapeHtml(agent.session_id)}"${agent.session_id === target ? " selected" : ""}>${escapeHtml(agent.title)}</option>`)];
  const draft = queue.drafts.get(String(workspace)) ?? "";
  return `<section class="section queue" aria-label="${t("Fila de pedidos")}">
    <div class="queue-head"><p class="label">${waiting.length ? t("Fila de pedidos ({0})", waiting.length) : t("Fila de pedidos")}</p>${rows.length || queue.pause ? `<button class="text-button accent" data-queue-pause="${queue.pause ? "0" : "1"}">${queue.pause ? t("Retomar") : t("Pausar")}</button>` : ""}</div>
    ${reason ? `<p class="queue-reason" role="status">${escapeHtml(reason)}</p>` : ""}
    <div class="list-group">${rows.join("") || `<p class="empty-note">${t("Escreva o que vem depois. Cada pedido sai quando um agente do projeto termina o que está fazendo.")}</p>`}</div>
    <form class="queue-form" id="queue-form" data-workspace="${escapeHtml(workspace)}">
      <textarea class="field" id="queue-text" rows="3" placeholder="${t("O que vem depois?")}" aria-label="${t("Pedido")}">${escapeHtml(draft)}</textarea>
      <div class="queue-send">
        <select class="field" id="queue-target" aria-label="${t("Para")}">${options.join("")}</select>
        <button class="button primary" type="submit"${draft.trim() ? "" : " disabled"}>${t("Pôr na fila")}</button>
      </div>
    </form>
    ${done.length ? `<details class="queue-done"${queue.showDone ? " open" : ""}><summary>${t("Prontos ({0})", done.length)}</summary><div class="list-group">${done.map((task) => row(task, `${name(task.session_id)} · ${since(task.finished_at)}`, jump(task))).join("")}</div></details>` : ""}
  </section>`;
}

// Pedidos dos agentes (permissão, pergunta, plano) que a pessoa responde pelo celular.
// Só texto e regra: quem desenha a tela e fala com o computador é o app.js.

import { t } from "./i18n.js";

/** Tempo parado da folha antes de aceitar um toque. */
const SETTLE_MS = 600;

/**
 * Um pedido novo, ou o seguinte quando um sai, pode tomar o lugar do botão no meio de um toque
 * duplo: logo depois de a lista mudar, o toque não conta.
 */
export function approvalsSettled(changedAt, now) {
  return now - changedAt >= SETTLE_MS;
}

/** Uma resposta por pergunta; as escolhas múltiplas vão juntas, como no terminal. */
export function answersFrom(questions, picks = []) {
  return questions.map((_, index) => (picks[index] ?? []).join(", "));
}

export function allAnswered(questions, picks = []) {
  return questions.length > 0 && answersFrom(questions, picks).every(Boolean);
}

/** Uma escolha só, numa pergunta só, já responde sem precisar de um botão a mais. */
export function answersInOneTap(questions) {
  return questions.length === 1 && !questions[0].multi_select;
}

/** Marca ou desmarca uma opção e devolve as escolhas novas, sem mexer nas antigas. */
export function togglePick(questions, picks, index, label) {
  const next = questions.map((_, i) => [...(picks?.[i] ?? [])]);
  const question = questions[index];
  if (!question) return next;
  if (!question.multi_select) {
    next[index] = [label];
  } else if (next[index].includes(label)) {
    next[index] = next[index].filter((picked) => picked !== label);
  } else {
    // Na ordem em que a pergunta mostra, não na ordem dos toques.
    const chosen = new Set([...next[index], label]);
    next[index] = (question.options ?? []).map((o) => o.label).filter((l) => chosen.has(l));
  }
  return next;
}

export function questionsOf(approval) {
  const questions = approval?.ask?.kind === "question" ? approval.ask.questions : null;
  return Array.isArray(questions) ? questions : [];
}

function renderQuestions(approval, picks, helpers) {
  const { escapeHtml, icon } = helpers;
  const id = escapeHtml(approval.id);
  const questions = questionsOf(approval);
  const oneTap = answersInOneTap(questions);
  const list = questions.map((question, index) => {
    const options = (question.options ?? []).map((option, at) => {
      const picked = (picks[index] ?? []).includes(option.label);
      const description = option.description ? `<small>${escapeHtml(option.description)}</small>` : "";
      return `<button class="ask-option${picked ? " picked" : ""}" data-ask-pick="${id}" data-question="${index}" data-option="${at}"${oneTap ? "" : ` aria-pressed="${picked}"`}><strong>${escapeHtml(option.label)}</strong>${description}</button>`;
    }).join("");
    const hint = question.multi_select ? `<small class="ask-hint">${t("Pode marcar mais de uma")}</small>` : "";
    return `<div class="ask-question"><p>${escapeHtml(question.question)}</p>${hint}${options}</div>`;
  }).join("");
  const send = oneTap ? "" : `<button class="button approve" data-ask-answer="${id}"${allAnswered(questions, picks) ? "" : " disabled"}>${icon("check", "icon-sm")} ${t("Responder")}</button>`;
  return `${list}<div class="decision-actions${send ? "" : " single"}">${openTab(approval, "button subtle", helpers)}${send}</div>`;
}

/**
 * Leva à aba do pedido; na conversa dela (`here`), ao terminal. Lá os botões do pedido bastam, e
 * este só aparece quando a resposta não pode ser dada ali.
 */
function openTab(approval, kind, { escapeHtml, here }) {
  return here
    ? `<button class="${kind}" data-chat-view="terminal">${t("Ver no terminal")}</button>`
    : `<button class="${kind}" data-session="${escapeHtml(approval.session_id)}">${t("Abrir a aba")}</button>`;
}

/** Um pedido. `picks` são as escolhas já marcadas, uma lista por pergunta. */
export function renderApproval(approval, picks, helpers) {
  const { escapeHtml, icon } = helpers;
  const id = escapeHtml(approval.id);
  const ask = approval.ask;
  // Computador com uma versão antiga: só o resumo.
  const head = ask
    ? `<p class="ask-head"><strong>${escapeHtml(helpers.here ? t("O agente") : ask.tab)}</strong> ${escapeHtml(ask.wants)}</p>`
    : `<p>${escapeHtml(approval.summary)}</p>`;
  if (questionsOf(approval).length) {
    return `<article class="approval-item" data-approval="${id}">${head}${renderQuestions(approval, picks ?? [], helpers)}</article>`;
  }
  let detail = "";
  if (ask) {
    const subject = ask.kind === "tool" && ask.detail && ask.detail !== ask.subject && !ask.detail.startsWith(ask.subject)
      ? `<p class="ask-subject">${escapeHtml(ask.subject)}</p>`
      : "";
    const body = ask.detail || ask.subject;
    detail = `${subject}<pre class="ask-detail${ask.kind === "plan" ? " prose" : ""}">${escapeHtml(body)}</pre>`;
  }
  if (ask?.cut) {
    // Ninguém permite o que não viu.
    return `<article class="approval-item" data-approval="${id}">${head}${detail}
      <p class="ask-hint">${t("O pedido é maior do que cabe aqui. Veja inteiro na aba.")}</p>
      <div class="decision-actions">
        <button class="button subtle" data-reject="${id}">${icon("x", "icon-sm")} ${t("Negar")}</button>
        ${openTab(approval, "button", helpers)}
      </div>
    </article>`;
  }
  return `<article class="approval-item" data-approval="${id}">${head}${detail}
      <div class="decision-actions">
        <button class="button subtle" data-reject="${id}">${icon("x", "icon-sm")} ${t("Negar")}</button>
        <button class="button approve" data-approve="${id}">${icon("check", "icon-sm")} ${ask?.kind === "plan" ? t("Aprovar") : t("Permitir")}</button>
      </div>
      ${ask && !helpers.here ? openTab(approval, "ask-open", helpers) : ""}
    </article>`;
}

export function waitingLabel(count) {
  return count === 1 ? t("1 pedido esperando você") : t("{0} pedidos esperando você", count);
}

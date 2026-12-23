// Worktrees of a project on the phone: the pull request and the tests of each one, and the request
// for a fix, which goes to the agent of that worktree through its queue (queue.js).

import { t } from "./i18n.js";

/** Failed tests named in the request, as on the computer. */
const MAX_NAMES = 5;

const count = (value) => Math.max(0, Number(value) || 0);

/** "failed", "running", "passed" or "" (no tests). */
export function testsOf(pr) {
  if (!pr || pr.state !== "open") return "";
  if (count(pr.failed)) return "failed";
  if (count(pr.running)) return "running";
  return count(pr.passed) ? "passed" : "";
}

/**
 * What the agent gets. The names come from GitHub: they go in short, in one line and without
 * quotes, so none gets out of its place in the request.
 */
export function fixRequest(pr) {
  const names = (pr.failed_names ?? []).slice(0, MAX_NAMES).map((name) => `"${String(name).replace(/[\u0000-\u001f\u007f-\u009f]/g, " ").replace(/["`]/g, "'").slice(0, 80)}"`).join(", ");
  return t("Os testes do PR #{0} falharam: {1}. Veja o motivo com `gh pr checks {0}`, corrija, faça commit e push.", count(pr.number), names);
}

export class PhoneWorktrees {
  constructor() {
    this.clear();
  }

  /** Another project or computer. */
  clear() {
    this.workspace = null;
    this.list = null;
    this.noPrs = null;
    this.error = null;
    /** Path of the worktree whose request is open on the screen. */
    this.fixing = null;
    /** Fixes already asked for, by pull request and commit. */
    this.asked = this.asked ?? new Set();
  }

  onResult({ workspace_id: workspace, worktrees, no_prs: noPrs, error }) {
    this.workspace = String(workspace);
    this.list = Array.isArray(worktrees) ? worktrees : [];
    this.noPrs = noPrs ?? null;
    this.error = error ?? null;
    // The tests moved on while the request was open: there is nothing to ask any more.
    if (this.fixing && !this.canFix(this.find(this.fixing))) this.fixing = null;
  }

  find(path) {
    return (this.list ?? []).find((work) => work.path === path) ?? null;
  }

  key({ pr }) {
    return `${pr.url}@${pr.head}`;
  }

  canFix(work) {
    return Boolean(work && work.agent && testsOf(work.pr) === "failed" && !this.asked.has(this.key(work)));
  }

  /** The request for the worktree on the screen, once: a second tap gets null. */
  takeFix() {
    const work = this.find(this.fixing);
    this.fixing = null;
    if (!this.canFix(work)) return null;
    const key = this.key(work);
    this.asked.add(key);
    return { agent: work.agent, text: fixRequest(work.pr), giveBack: () => this.asked.delete(key) };
  }

  /** What needs the person first. */
  sorted() {
    const rank = { failed: 0, running: 1 };
    return [...(this.list ?? [])].map((work, index) => ({ work, index, rank: rank[testsOf(work.pr)] ?? 2 }))
      .sort((a, b) => a.rank - b.rank || a.index - b.index).map(({ work }) => work);
  }
}

function testsLabel(pr) {
  const tests = testsOf(pr);
  if (tests === "failed") return count(pr.failed) === 1 ? t("1 teste falhou") : t("{0} testes falharam", count(pr.failed));
  if (tests === "running") return t("Testes rodando ({0} de {1})", count(pr.passed), count(pr.passed) + count(pr.running));
  if (tests === "passed") return t("Testes passaram");
  if (pr.state === "merged") return t("PR mesclado");
  if (pr.state === "closed") return t("PR fechado");
  return t("Sem testes");
}

export function renderWorktrees(worktrees, { escapeHtml }) {
  if (!worktrees.list) return `<div class="list-group"><p class="empty-note">${t("Lendo as worktrees e os PRs…")}</p></div>`;
  if (worktrees.error) return `<div class="list-group"><p class="empty-note">${escapeHtml(worktrees.error)}</p></div>`;
  const hint = worktrees.noPrs === "cli"
    ? `<p class="push-hint" style="margin:0 2px 10px">${t("Para ver os PRs e os testes, instale e conecte o GitHub CLI (gh) no computador.")}</p>` : "";
  if (!worktrees.list.length) {
    return `${hint}<div class="list-group"><p class="empty-note">${t("Nenhuma worktree neste projeto. Ligue Isolar em worktree ao abrir um agente no computador.")}</p></div>`;
  }
  const row = (work) => {
    const { pr, agent } = work;
    const tests = testsOf(pr);
    const facts = [
      work.main ? t("Pasta principal") : "",
      work.unreadable ? t("O git não conseguiu ler esta pasta.") : "",
      !work.unreadable && count(work.ahead) ? (count(work.ahead) === 1 ? t("1 commit novo") : t("{0} commits novos", count(work.ahead))) : "",
      !work.unreadable && count(work.dirty) ? (count(work.dirty) === 1 ? t("1 arquivo sem commit") : t("{0} arquivos sem commit", count(work.dirty))) : "",
      agent?.title ?? "",
    ].filter(Boolean);
    const link = pr && /^https:\/\//.test(pr.url);
    const name = pr ? `PR #${count(pr.number)}${pr.draft ? ` (${t("rascunho")})` : ""}: ${pr.title}` : "";
    const names = (pr?.failed_names ?? []).join(", ");
    const more = count(pr?.failed) - (pr?.failed_names ?? []).length;
    let action = "";
    if (tests === "failed") {
      if (worktrees.asked.has(worktrees.key(work))) action = `<p class="work-note" role="status">${t("Correção pedida ao agente.")}</p>`;
      else if (agent) action = `<button class="button compact subtle" data-work-fix="${escapeHtml(work.path)}">${t("Pedir correção")}</button>`;
      else action = `<p class="work-note">${t("Abra um agente nesta pasta para pedir a correção.")}</p>`;
    }
    return `<div class="work-item">
      <strong class="mono">${escapeHtml(work.branch ?? t("sem branch"))}</strong>
      ${pr ? (link ? `<a class="work-pr" href="${escapeHtml(pr.url)}" target="_blank" rel="noopener noreferrer">${escapeHtml(name)}</a>` : `<span class="work-pr">${escapeHtml(name)}</span>`) : ""}
      ${pr ? `<span class="work-tests ${tests}">${testsLabel(pr)}</span>` : ""}
      ${tests === "failed" && names ? `<small>${escapeHtml(more > 0 ? t("{0} e mais {1}", names, more) : names)}</small>` : ""}
      ${facts.length ? `<small>${escapeHtml(facts.join(" · "))}</small>` : ""}
      ${action}
    </div>`;
  };
  return `${hint}<div class="list-group">${worktrees.sorted().map(row).join("")}</div>`;
}

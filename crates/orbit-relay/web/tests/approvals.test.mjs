import assert from "node:assert/strict";
import test from "node:test";

import {
  allAnswered,
  answersFrom,
  answersInOneTap,
  approvalsSettled,
  questionsOf,
  renderApproval,
  togglePick,
  waitingLabel,
} from "../approvals.js";

const helpers = {
  escapeHtml: (value) => String(value).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`),
  icon: () => "",
};
const banco = { question: "Qual banco?", options: [{ label: "SQLite", description: "simples" }, { label: "Postgres" }] };
const telas = { question: "Quais telas?", multi_select: true, options: [{ label: "A" }, { label: "B" }, { label: "C" }] };

function request(ask) {
  return { id: "p1", session_id: "s1", summary: "resumo", ask };
}

test("one tap answers a single choice and only that", () => {
  assert.equal(answersInOneTap([banco]), true);
  assert.equal(answersInOneTap([telas]), false);
  assert.equal(answersInOneTap([banco, telas]), false);
});

test("picks keep the order of the question and answer every question", () => {
  const questions = [banco, telas];
  let picks = togglePick(questions, undefined, 1, "C");
  picks = togglePick(questions, picks, 1, "A");
  assert.equal(allAnswered(questions, picks), false);
  picks = togglePick(questions, picks, 0, "SQLite");
  picks = togglePick(questions, picks, 0, "Postgres");
  assert.deepEqual(answersFrom(questions, picks), ["Postgres", "A, C"]);
  assert.equal(allAnswered(questions, picks), true);
  const before = JSON.stringify(picks);
  assert.deepEqual(togglePick(questions, picks, 1, "A")[1], ["C"]);
  assert.equal(JSON.stringify(picks), before, "as escolhas antigas ficam como estavam");
  assert.equal(allAnswered([], []), false);
});

test("a permission shows the whole command, escaped, with both answers", () => {
  const html = renderApproval(request({ kind: "tool", tab: "loja", wants: "quer rodar um comando", subject: "echo '<b>'", detail: "echo '<b>'\nls" }), undefined, helpers);
  assert.match(html, /<strong>loja<\/strong> quer rodar um comando/);
  assert.ok(!html.includes("<b>"));
  assert.match(html, /data-approve="p1"/);
  assert.match(html, /data-reject="p1"/);
  assert.equal(html.match(/echo/g).length, 1, "o comando não aparece duas vezes");
});

test("a request that does not fit cannot be allowed from the phone", () => {
  const html = renderApproval(request({ kind: "tool", tab: "loja", wants: "quer rodar um comando", subject: "ls", detail: "ls…", cut: true }), undefined, helpers);
  assert.ok(!html.includes("data-approve"));
  assert.match(html, /data-reject="p1"/);
  assert.match(html, /data-session="s1"/);
});

test("a tap right after the list changed does not count", () => {
  assert.equal(approvalsSettled(1000, 1200), false);
  assert.equal(approvalsSettled(1000, 1700), true);
  assert.equal(approvalsSettled(0, Date.now()), true);
});

test("an edit shows which file and what changes", () => {
  const html = renderApproval(request({ kind: "tool", tab: "loja", wants: "quer editar um arquivo", subject: "/src/a.rs", detail: "- a\n+ b" }), undefined, helpers);
  assert.match(html, /\/src\/a\.rs/);
  assert.match(html, /- a\n\+ b/);
});

test("a question shows options instead of yes and no", () => {
  const single = renderApproval(request({ kind: "question", tab: "loja", wants: "fez uma pergunta", questions: [banco] }), undefined, helpers);
  assert.match(single, /SQLite/);
  assert.ok(!single.includes("data-approve"));
  assert.ok(!single.includes("data-ask-answer"));
  const several = renderApproval(request({ kind: "question", tab: "loja", wants: "fez uma pergunta", questions: [banco, telas] }), [["SQLite"], []], helpers);
  assert.match(several, /data-ask-answer="p1" disabled/);
  assert.match(several, /aria-pressed="true"/);
});

test("an older computer only sends the summary", () => {
  const html = renderApproval({ id: "p1", session_id: "s1", summary: "Rodar npm test" }, undefined, helpers);
  assert.match(html, /Rodar npm test/);
  assert.match(html, /data-approve/);
  assert.deepEqual(questionsOf({ id: "p1" }), []);
});

test("the reminder counts what is waiting", () => {
  assert.equal(waitingLabel(1), "1 pedido esperando você");
  assert.equal(waitingLabel(3), "3 pedidos esperando você");
});

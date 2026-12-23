import assert from "node:assert/strict";
import test from "node:test";

import { PhoneQueue, queueReason, renderQueue } from "../queue.js";

const task = (id, state, more = {}) => ({ id, workspace_id: "w1", text: `pedido ${id}`, state, ...more });
const agent = (session, title, hold) => ({ session_id: session, workspace_id: "w1", title, hold });

function setup() {
  const sent = [];
  const refused = [];
  let online = true;
  let next = 0;
  const queue = new PhoneQueue({
    send: (message) => { if (online) sent.push(message); return online; },
    refused: (_, reason) => refused.push(reason),
    newId: () => `r${(next += 1)}`,
  });
  return { queue, sent, refused, setOnline: (value) => { online = value; } };
}

const helpers = {
  escapeHtml: (text) => String(text).replaceAll("&", "&amp;").replaceAll("<", "&lt;"),
  icon: (name) => `[${name}]`,
  titleOf: (id) => ({ s1: "Claude", s9: "Antiga" })[id],
  since: (at) => `há ${at}`,
};

test("a second tap has nothing to send", () => {
  const { queue, sent } = setup();
  queue.onState({ tasks: [], agents: [agent("s1", "Claude")], pause: null });
  queue.drafts.set("w1", "  rode os testes\n");
  queue.targets.set("w1", "s1");
  assert.ok(queue.add("w1"));
  assert.equal(queue.add("w1"), null);
  assert.deepEqual(sent, [{ type: "queue_add", request_id: "r1", workspace_id: "w1", text: "rode os testes", target: "s1" }]);
});

test("a request not confirmed goes again with the same id after a drop", () => {
  const { queue, sent, setOnline } = setup();
  setOnline(false);
  queue.drafts.set("w1", "um");
  queue.add("w1");
  assert.match(renderQueue(queue, "w1", helpers), /um[\s\S]*Enviando ao computador/);
  setOnline(true);
  queue.resume();
  queue.resume();
  assert.deepEqual(sent.map((message) => message.request_id ?? message.type), ["watch_queue", "r1", "watch_queue", "r1"]);
  queue.onAdded({ request_id: "r1" });
  queue.onAdded({ request_id: "r1" });
  sent.length = 0;
  queue.resume();
  assert.deepEqual(sent, [{ type: "watch_queue" }]);
});

test("a refused request gives the text back", () => {
  const { queue, refused } = setup();
  queue.drafts.set("w1", "um");
  queue.add("w1");
  queue.drafts.set("w1", "dois");
  queue.onAdded({ request_id: "r1", error: "target" });
  assert.equal(queue.drafts.get("w1"), "um\ndois");
  assert.deepEqual(refused, ["Essa aba fechou. Escolha outro agente."]);
});

test("a chosen tab that closed goes back to the first free agent", () => {
  const { queue } = setup();
  queue.onState({ agents: [agent("s1", "Claude")] });
  queue.targets.set("w1", "s1");
  assert.equal(queue.targetOf("w1"), "s1");
  queue.onState({ agents: [] });
  assert.equal(queue.targetOf("w1"), "");
});

test("the reason follows the pause and what holds the agents", () => {
  const waiting = [task(1, "waiting")];
  const reason = (agents, pause = null, list = waiting) => queueReason({ waiting: list, agents }, pause);
  assert.equal(reason([], "asked", []), "Fila pausada.");
  assert.equal(reason([], "restored", []), "");
  assert.match(reason([], "restored"), /reaberto/);
  assert.match(reason([], "interrupted"), /parou no meio/);
  assert.match(reason([], "motivo novo"), /parou no meio/);
  assert.match(reason([]), /Abra um agente/);
  assert.equal(reason([agent("s1", "Claude", "asking"), agent("s2", "Codex")]), "");
  assert.equal(reason([agent("s1", "Claude", "working"), agent("s2", "Codex", "asking")]), "Codex espera uma resposta sua.");
  assert.match(reason([agent("s1", "Claude", "draft")]), /digitado/);
  assert.equal(reason([agent("s1", "Claude", "limite novo")]), "");
});

test("the screen shows the whole text of its project, escaped, and asks before removing", () => {
  const { queue } = setup();
  const long = `<b>${"linha\n".repeat(400)}fim`;
  queue.onState({
    pause: null,
    agents: [agent("s1", "Claude", "working")],
    tasks: [
      task(1, "done", { session_id: "s9", finished_at: 5 }),
      task(2, "running", { session_id: "s1", started_at: 3 }),
      task(3, "waiting", { text: long, target: "s1" }),
      task(4, "waiting", { truncated: true }),
      { ...task(5, "waiting"), workspace_id: "w2" },
    ],
  });
  let html = renderQueue(queue, "w1", helpers);
  assert.ok(html.includes(helpers.escapeHtml(long)));
  assert.ok(!html.includes("<b>"));
  assert.match(html, /Fila de pedidos \(2\)/);
  assert.match(html, /Claude está fazendo · há 3/);
  assert.match(html, /Para Claude/);
  assert.match(html, /O texto continua no computador/);
  assert.match(html, /Antiga · há 5/);
  assert.ok(!html.includes("pedido 5"));
  assert.ok(!html.includes("data-queue-drop"));
  queue.removing = 3;
  html = renderQueue(queue, "w1", helpers);
  assert.match(html, /data-queue-drop="3"/);
  assert.ok(!html.includes('data-queue-remove="3"'));
});

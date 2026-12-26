import assert from "node:assert/strict";
import test from "node:test";

import { PhoneQueue } from "../queue.js";
import { DiffReview, renderDiffLines, renderSendSheet } from "../review.js";

const LINES = [
  { kind: "hunk", text: "@@ -1,3 +1,3 @@" },
  { kind: "context", old_no: 1, new_no: 1, text: "fn main() {" },
  { kind: "removed", old_no: 2, text: "    velho();" },
  { kind: "added", new_no: 2, text: "    novo();" },
  { kind: "context", old_no: 3, new_no: 3, text: "}" },
];
const diff = (path, more = {}) => ({ path, commitOid: null, lines: LINES, ...more });
const escapeHtml = (text) => String(text).replaceAll("&", "&amp;").replaceAll("<", "&lt;");

function add(review, where, index, text) {
  assert.ok(review.open("w1", where, index));
  review.draft.text = text;
  review.save();
}

test("the message lists every comment in file and line order", () => {
  const review = new DiffReview();
  add(review, diff("src/b.rs"), 3, "use o nome antigo");
  add(review, diff("src/a.rs"), 2, " por que saiu? ");
  assert.equal(review.message("w1", "/repo"), `Revisei o código e deixei comentários. Faça os ajustes pedidos em cada ponto:
Os caminhos partem de /repo.

1. src/a.rs:2 (linha removida)
> velho();
por que saiu?

2. src/b.rs:2
> novo();
use o nome antigo`);
  assert.equal(review.message("w2", "/repo"), "");
});

test("a line of a commit says which one, and control characters stay out", () => {
  const review = new DiffReview();
  add(review, diff("a.rs", { commitOid: "0123456789abcdef" }), 3, "x\u001b[31m\ny");
  assert.match(review.message("w1"), /a\.rs:2 \(commit 01234567\)\n> novo\(\);\nx \[31m\ny$/);
  assert.equal(review.onDiff("w1", diff("a.rs")).size, 0);
  assert.deepEqual([...review.onDiff("w1", diff("a.rs", { commitOid: "0123456789abcdef" })).keys()], [3]);
});

test("only code lines take comments, and empty ones are dropped", () => {
  const review = new DiffReview();
  assert.equal(review.open("w1", diff("a.rs"), 0), false);
  add(review, diff("a.rs"), 1, "   ");
  assert.equal(review.of("w1").length, 0);
  const html = renderDiffLines(LINES, review.onDiff("w1", diff("a.rs")), { escapeHtml });
  assert.equal(html.match(/data-review-line/g).length, 4);
  assert.doesNotMatch(renderDiffLines(LINES, null, { escapeHtml }), /data-review-line|<button/);
});

test("a comment follows its line by the text", () => {
  const review = new DiffReview();
  add(review, diff("a.rs"), 3, "um");
  add(review, diff("a.rs"), 4, "chave");
  const moved = { path: "a.rs", commitOid: null, lines: [{ kind: "context", old_no: 8, new_no: 9, text: "    novo();" }, { kind: "context", old_no: 9, new_no: 10, text: "}" }] };
  assert.deepEqual([...review.onDiff("w1", moved).keys()], [0]);
  assert.equal(review.of("w1").length, 2);
});

test("editing keeps the place; an empty edit changes nothing", () => {
  const review = new DiffReview();
  add(review, diff("a.rs"), 3, "um");
  const [{ id }] = review.of("w1");
  assert.ok(review.edit("w1", id));
  review.draft.text = "dois";
  review.save();
  review.edit("w1", id);
  review.draft.text = " ";
  review.save();
  assert.deepEqual(review.of("w1").map((comment) => [comment.id, comment.text]), [[id, "dois"]]);
  review.remove("w1", id);
  assert.equal(review.message("w1"), "");
});

test("comments refused by the computer come back, without touching the queue's field", () => {
  const review = new DiffReview();
  add(review, diff("a.rs"), 3, "um");
  const sent = [];
  const queue = new PhoneQueue({ send: (message) => sent.push(message), newId: () => "r1" });
  const text = review.message("w1");
  const comments = review.take("w1");
  assert.equal(review.message("w1"), "");
  queue.put("w1", text, { giveBack: () => review.giveBack("w1", comments) });
  assert.deepEqual(sent, [{ type: "queue_add", request_id: "r1", workspace_id: "w1", text }]);
  queue.onAdded({ request_id: "r1", error: "target" });
  assert.equal(review.message("w1"), text);
  assert.equal(queue.drafts.size, 0);
});

test("the send sheet shows the whole message, escaped", () => {
  const message = `${"a".repeat(5000)}<b>`;
  const html = renderSendSheet({ message, agents: [{ session_id: "s1", title: "<Claude>" }], target: "s1", reason: "" }, { escapeHtml });
  assert.ok(html.includes(`${"a".repeat(5000)}&lt;b>`));
  assert.match(html, /value="s1" selected>&lt;Claude>/);
});

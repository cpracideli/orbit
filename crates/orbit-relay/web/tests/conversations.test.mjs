import assert from "node:assert/strict";
import test from "node:test";

import { PhoneConversations, refusalText, renderConversationResults, renderConversations } from "../conversations.js";

const escapeHtml = (text) => String(text ?? "").replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const tools = { escapeHtml, online: true, starting: false, server: false, permissions: false };

const talk = (extra = {}) => ({
  id: "c1", agent: "claude", title: "Arrume o botão de pagar", last_prompt: "Rode os testes", path: "/home/ana/loja", branch: "main", updated: 1766500000, ...extra,
});

function phone(items = [talk(), talk({ id: "c2", agent: "codex", title: "Suba o deploy", last_prompt: undefined, open: true })]) {
  const sent = [];
  const link = { online: true };
  const conversations = new PhoneConversations({ send: (message) => link.online && Boolean(sent.push(message)) });
  conversations.open(7);
  if (items) conversations.onList({ workspace_id: "7", items });
  return { conversations, sent, link };
}
const ids = (conversations) => conversations.shown()?.items.map(({ id }) => id);

test("starts with the project and goes to every folder when it has none", () => {
  const { conversations, sent } = phone([]);
  assert.deepEqual(sent, [
    { type: "list_conversations", workspace_id: "7" },
    { type: "list_conversations", workspace_id: "7", everywhere: true },
  ]);
  assert.equal(conversations.shown(), null);
  conversations.onList({ workspace_id: "7", everywhere: true, items: [talk()] });
  assert.deepEqual(ids(conversations), ["c1"]);
  // Asked for by the person, an empty project stays empty and offers the other folders.
  conversations.look(false);
  conversations.onList({ workspace_id: "7", items: [] });
  assert.equal(sent.length, 3);
  assert.match(renderConversationResults(conversations, tools), /data-conv="everywhere"/);
});

test("the names answer at once and the texts when the computer replies", () => {
  const { conversations, sent } = phone();
  assert.equal(conversations.search("BOTAO main"), true);
  assert.deepEqual(ids(conversations), ["c1"]);
  assert.match(renderConversationResults(conversations, tools), /Procurando no texto/);
  conversations.load();
  assert.deepEqual(sent.at(-1), { type: "list_conversations", workspace_id: "7", query: "BOTAO main" });
  // The answer to what was typed before does not replace what is on the screen.
  conversations.onList({ workspace_id: "7", query: "BOT", items: [] });
  assert.deepEqual([ids(conversations), conversations.loading], [["c1"], true]);
  conversations.onList({ workspace_id: "7", query: "BOTAO main", items: [talk(), talk({ id: "c9", snippet: "o botão da main" })] });
  assert.deepEqual([ids(conversations), conversations.loading], [["c1", "c9"], false]);
  assert.equal(conversations.search("BOTAO main "), false);
  assert.equal(conversations.search(""), false);
  assert.deepEqual(ids(conversations), ["c1", "c2"]);
});

test("answers for another project or place are ignored", () => {
  const { conversations } = phone();
  conversations.onList({ workspace_id: "8", items: [] });
  conversations.onList({ workspace_id: "7", everywhere: true, items: [] });
  assert.deepEqual(ids(conversations), ["c1", "c2"]);
  conversations.open(8);
  assert.equal(conversations.shown(), null);
});

test("continues the one on the screen, skipping permissions only where that is a choice", () => {
  const { conversations } = phone();
  assert.equal(conversations.request(), null);
  conversations.pick("c1");
  assert.deepEqual(conversations.request(), { type: "resume_conversation", workspace_id: "7", id: "c1" });
  assert.doesNotMatch(renderConversations(conversations, tools), /data-conv="permissions"/);
  assert.match(renderConversations(conversations, { ...tools, permissions: true }), /data-conv="permissions"/);
  conversations.skipPermissions = true;
  assert.equal(conversations.request().skip_permissions, undefined);
  assert.equal(conversations.request({ permissions: true }).skip_permissions, true);
  // The choice does not follow to another conversation, nor to one that is already running.
  conversations.pick("c2");
  assert.equal(conversations.skipPermissions, false);
  assert.match(renderConversations(conversations, { ...tools, permissions: true }), /Ir para a aba/);
});

test("a conversation without its folder can be read about, not continued", () => {
  const { conversations } = phone([talk({ missing: true })]);
  assert.match(renderConversationResults(conversations, tools), /pasta apagada/);
  conversations.pick("c1");
  assert.equal(conversations.request(), null);
  const page = renderConversations(conversations, tools);
  assert.match(page, /pasta desta conversa foi apagada/);
  assert.doesNotMatch(page, /data-conv="resume"/);
});

test("says why it did not continue", () => {
  const { conversations, sent } = phone();
  conversations.pick("c1");
  assert.equal(conversations.onRefused({ id: "other", code: "agent" }), false);
  assert.equal(conversations.onRefused({ id: "c1", code: "agent" }), true);
  assert.match(renderConversations(conversations, tools), /não está instalado/);
  const before = sent.length;
  conversations.onRefused({ id: "c1", code: "gone" });
  assert.equal(sent.length, before + 1);
  assert.match(refusalText("toString"), /não conseguiu fazer isso/);
});

test("without a connection nothing waits for an answer that will not come", () => {
  const { conversations, link } = phone(null);
  link.online = false;
  conversations.reconnected();
  assert.equal(conversations.loading, false);
  assert.match(renderConversationResults(conversations, tools), /Sem conexão/);
  link.online = true;
  conversations.reconnected();
  assert.deepEqual([conversations.loading, conversations.failed], [true, null]);
});

test("what comes from the conversations is escaped", () => {
  const evil = "<img src=x onerror=alert(1)>";
  const { conversations } = phone([talk({ id: evil, agent: evil, title: evil, last_prompt: evil, snippet: evil, path: evil, branch: evil })]);
  conversations.query = evil;
  conversations.found = { query: evil, ...conversations.recent };
  const pages = [renderConversations(conversations, tools)];
  conversations.pick(evil);
  conversations.refused = evil;
  pages.push(renderConversations(conversations, tools));
  for (const page of pages) {
    assert.doesNotMatch(page, /<img/);
    assert.match(page, /&#60;img/);
  }
});

import assert from "node:assert/strict";
import test from "node:test";

import { PhoneLibrary, errorText, renderDeleteSheet, renderLibrary } from "../library.js";

const escapeHtml = (text) => String(text ?? "").replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const tools = { escapeHtml, icon: () => "", online: true };

const item = (extra = {}) => ({
  id: "s1", kind: "skill", scope: "project", agents: ["claude"], name: "revisar-pr", description: "Revisa um PR",
  path: ".claude/skills/revisar-pr", files: [], shadowed: false, off: false, opens: true, deletes: true, outside: false, ...extra,
});
const place = (extra = {}) => ({ id: "p1", kind: "skill", scope: "project", agents: ["claude"], path: ".claude/skills", single: false, ...extra });

function phone({ online = true, ...rest } = {}) {
  const sent = [];
  const link = { online };
  const library = new PhoneLibrary({ send: (message) => link.online && Boolean(sent.push(message)), ...rest });
  library.load(7);
  return { library, sent, link };
}
function withItems(items = [item()], places = [place(), place({ id: "p2", scope: "user", path: "~/.claude/skills" })]) {
  const all = phone();
  all.library.onList({ items, places });
  return all;
}
/** The item is open and its text arrived. */
function opened(content = "um\n", items) {
  const all = withItems(items);
  all.library.read("s1");
  all.library.onText({ id: "s1", content, revision: "r1" });
  return all;
}

test("lists by kind, level and search", () => {
  const { library, sent } = withItems([
    item(),
    item({ id: "s2", name: "deploy", scope: "user", agents: ["codex"], description: "" }),
    item({ id: "a1", kind: "agent", name: "revisor" }),
  ]);
  assert.deepEqual(sent, [{ type: "list_library", workspace_id: "7" }]);
  const ids = (scope) => library.shown(scope).map(({ id }) => id);
  assert.deepEqual([ids("project"), ids("user")], [["s1"], ["s2"]]);
  library.query = "CODEX";
  assert.deepEqual([ids("project"), ids("user")], [[], ["s2"]]);
  library.query = "revisa claude";
  assert.deepEqual(ids("project"), ["s1"]);
  library.kind = "agent";
  assert.equal(library.count("agent"), 1);
});

test("what comes from the files is escaped", () => {
  const evil = "<img src=x onerror=alert(1)>";
  const { library } = opened(evil, [item({ name: evil, description: evil, path: evil, link: evil, files: [evil], id: "s1" })]);
  const pages = [renderLibrary(library, tools)];
  library.edit();
  pages.push(renderLibrary(library, tools));
  library.close();
  library.query = evil;
  library.unreadable = [evil];
  pages.push(renderLibrary(library, tools));
  library.askDelete("s1");
  pages.push(renderDeleteSheet(library, tools));
  library.query = "";
  library.places = [place({ path: evil, id: evil })];
  library.startCreate();
  library.create({ name: evil, description: evil });
  library.onDone({ op: "create", error: "disk", detail: evil });
  pages.push(renderLibrary(library, tools));
  for (const page of pages) {
    assert.doesNotMatch(page, /<img/);
    assert.match(page, /&#60;img/);
  }
});

test("edits, saves with the revision it read and takes the new one", () => {
  const { library, sent } = opened();
  library.edit();
  library.save("dois\n");
  assert.deepEqual(sent.at(-1), { type: "save_library_item", workspace_id: "7", id: "s1", content: "dois\n", revision: "r1" });
  assert.match(renderLibrary(library, tools), /readonly/);
  assert.equal(library.onDone({ op: "save", id: "s1" }), "saved");
  assert.equal(library.draft, null);
  assert.equal(library.canEdit(), false, "waits for the new revision");
  library.onText({ id: "s1", content: "dois\n", revision: "r2" });
  library.edit();
  library.save("três\n");
  assert.equal(sent.at(-1).revision, "r2");
});

test("a file changed on the computer is not overwritten and the text is not lost", () => {
  const { library, sent } = opened();
  library.edit();
  library.save("meu texto");
  assert.equal(library.onDone({ op: "save", id: "s1", error: "changed" }), null);
  library.onList({ items: [item()], places: [] });
  const page = renderLibrary(library, tools);
  assert.match(page, /meu texto/);
  assert.match(page, /data-lib="copy"/);
  assert.match(page, /type="submit"[^>]*disabled/);
  library.read("s1");
  assert.equal(library.draft, null);
  assert.equal(sent.at(-1).type, "read_library_item");
});

test("an item deleted on the computer closes, but not over a text being edited", () => {
  const editing = opened().library;
  editing.edit();
  editing.onList({ items: [], places: [] });
  assert.ok(editing.draft);
  assert.match(renderLibrary(editing, tools), /um/);
  const reading = opened().library;
  reading.onList({ items: [], places: [] });
  assert.equal(reading.open, null);
});

test("leaving the editor asks only when something changed", () => {
  const { library } = opened();
  library.edit();
  assert.equal(library.leaveEdit("um\n"), true);
  library.edit();
  assert.equal(library.leaveEdit("mudei"), false);
  assert.match(renderLibrary(library, tools), /Descartar o que você mudou/);
  assert.equal(library.leaveEdit("mudei", { sure: true }), true);
  assert.equal(library.open.content, "um\n");
});

test("only a whole text can be edited, and one too large does not go out", () => {
  const cut = withItems().library;
  cut.read("s1");
  cut.onText({ id: "s1", content: "começo", revision: "" });
  cut.edit();
  assert.equal(cut.draft, null);
  assert.match(renderLibrary(cut, tools), /só o começo/);
  const { library, sent } = opened();
  library.fits = () => false;
  library.edit();
  library.save("x");
  assert.equal(library.draft.error.code, "size");
  assert.notEqual(sent.at(-1).type, "save_library_item");
});

test("a text of another item or file is ignored", () => {
  const { library } = withItems([item({ files: ["guia.md"] })]);
  library.read("s1", "guia.md");
  library.onText({ id: "s1", content: "errado", revision: "r" });
  library.onText({ id: "s9", file: "guia.md", content: "errado", revision: "r" });
  assert.equal(library.open.loading, true);
  library.onText({ id: "s1", file: "guia.md", content: "certo", revision: "r" });
  assert.equal(library.open.content, "certo");
});

test("creates in the level and for the agent picked, then opens it", () => {
  const { library, sent } = withItems([], [place(), place({ id: "p2", scope: "user" }), place({ id: "p3", scope: "user", agents: ["codex"] })]);
  library.startCreate();
  assert.equal(library.form.place, "p1");
  library.pickPlace({ scope: "user" });
  assert.equal(library.form.place, "p2");
  library.pickPlace({ place: "p3" });
  library.create({ name: "deploy", description: "Publica" });
  library.create({ name: "deploy", description: "Publica" });
  assert.equal(sent.filter(({ type }) => type === "create_library_item").length, 1);
  assert.equal(sent.at(-1).place, "p3");
  library.onDone({ op: "create", error: "exists" });
  assert.match(renderLibrary(library, tools), /Já existe um item/);
  library.create({ name: "deploy2", description: "Publica" });
  assert.equal(library.onDone({ op: "create", id: "n1" }), "created");
  assert.deepEqual(sent.at(-1), { type: "read_library_item", workspace_id: "7", id: "n1" });
});

test("deletes once, after the question, and says what goes", () => {
  const { library, sent } = withItems([item({ files: ["a.md"], scope: "user" })]);
  library.askDelete("s1");
  assert.equal(sent.length, 1);
  const sheet = renderDeleteSheet(library, tools);
  assert.match(sheet, /A pasta inteira/);
  assert.match(sheet, /então sai de todos/);
  library.remove();
  library.remove();
  assert.equal(sent.filter(({ type }) => type === "delete_library_item").length, 1);
  assert.equal(library.onDone({ op: "delete", id: "s1", error: "trash", detail: "sem lixeira" }), null);
  assert.match(renderDeleteSheet(library, tools), /sem lixeira/);
  library.remove();
  assert.equal(library.onDone({ op: "delete", id: "s1" }), "deleted");
  library.onList({ items: [item({ deletes: false })], places: [] });
  library.askDelete("s1");
  assert.equal(library.deleting, null);
});

test("a link says that only the link goes", () => {
  const { library } = withItems([item({ link: "/opt/skills/x", files: ["a.md"] })]);
  library.askDelete("s1");
  assert.match(renderDeleteSheet(library, tools), /Sai só o atalho/);
});

test("MCP servers and hooks are only shown", () => {
  const { library, sent } = withItems([item({ kind: "mcp", opens: false, deletes: false, description: "npx servidor" })]);
  library.kind = "mcp";
  library.read("s1");
  assert.equal(sent.length, 1);
  const page = renderLibrary(library, tools);
  assert.match(page, /npx servidor/);
  assert.doesNotMatch(page, /data-lib="(edit|delete)"/);
  library.close();
  assert.doesNotMatch(renderLibrary(library, tools), /data-lib="new"/);
});

test("a dropped connection does not leave the screen waiting", () => {
  const { library, sent } = opened();
  library.edit();
  library.save("dois");
  library.resume();
  assert.equal(sent.filter(({ type }) => type === "save_library_item").length, 2);
  const other = withItems().library;
  other.startCreate();
  other.create({ name: "x", description: "y" });
  other.askDelete("s1");
  other.remove();
  other.resume();
  assert.deepEqual([other.form.busy, other.deleting.busy], [false, false]);
  assert.match(errorText(other.form.error), /conexão caiu/);
});

test("offline nothing waits for an answer that will not come", () => {
  const { library, link } = withItems();
  link.online = false;
  library.read("s1");
  assert.equal(library.open.error.code, "offline");
  library.startCreate();
  library.create({ name: "x", description: "y" });
  assert.equal(library.form.busy, false);
});

test("another project starts empty", () => {
  const { library } = opened();
  library.load(8);
  assert.deepEqual([library.items, library.open, library.workspace], [null, null, "8"]);
});

test("an unknown error still says something", () => {
  assert.match(errorText({ code: "toString" }), /não conseguiu fazer isso/);
});

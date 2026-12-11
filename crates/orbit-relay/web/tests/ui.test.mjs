import assert from "node:assert/strict";
import test from "node:test";

import {
  extractPairingUrl,
  flattenSessions,
  folderName,
  parseBlocks,
  relativeTime,
  statusInfo,
} from "../ui.js";

test("statusInfo maps agent states and falls back to idle", () => {
  assert.equal(statusInfo("awaiting_input").attention, true);
  assert.equal(statusInfo("running").tone, "accent");
  assert.equal(statusInfo("error").tone, "err");
  assert.equal(statusInfo("???").label, "Ocioso");
});

test("folderName returns the last path segment", () => {
  assert.equal(folderName("/home/x/orbit/"), "orbit");
  assert.equal(folderName("C:\\dev\\app"), "app");
  assert.equal(folderName(""), "");
});

test("relativeTime is compact and pt-BR", () => {
  const now = 10_000_000_000;
  assert.equal(relativeTime(now - 5_000, now), "agora");
  assert.equal(relativeTime(now - 120_000, now), "2 min");
  assert.equal(relativeTime(now - 3 * 3_600_000, now), "3 h");
  assert.equal(relativeTime(now - 26 * 3_600_000, now), "ontem");
  assert.equal(relativeTime(null, now), "");
});

test("flattenSessions puts attention first and keeps order otherwise", () => {
  const workspaces = [{ name: "a", path: "/w/a", sessions: [
    { id: "1", title: "one", kind: "shell", status: "idle" },
    { id: "2", title: "two", kind: "agent", status: "running" },
  ] }, { name: "b", path: "/w/b", sessions: [
    { id: "3", title: "three", kind: "agent", status: "idle" },
  ] }];
  const rows = flattenSessions(workspaces, new Map([["3", "awaiting_input"]]), new Map([["2", 5]]));
  assert.deepEqual(rows.map((row) => row.id), ["3", "1", "2"]);
  assert.equal(rows[0].folder, "b");
  assert.equal(rows[2].at, 5);
});

test("extractPairingUrl accepts only complete pairing links", () => {
  const ok = "https://relay.test/pair#v=1&code=AB12&dpk=xyz&ps=abc";
  assert.equal(extractPairingUrl(`  ${ok}\n`), ok);
  assert.equal(extractPairingUrl("https://relay.test/pair#code=AB12"), null);
  assert.equal(extractPairingUrl("hello"), null);
});

test("parseBlocks splits by prompt and flags non-zero exit", () => {
  const blocks = parseBlocks("user@h:~$ ls\na\nb\nuser@h:~$ false\nexit 101\n");
  assert.equal(blocks.length, 2);
  assert.equal(blocks[0].command, "user@h:~$ ls");
  assert.deepEqual(blocks[0].output, ["a", "b"]);
  assert.equal(blocks[0].failed, false);
  assert.equal(blocks[1].failed, true);
  assert.equal(blocks[1].exit, 101);
});

test("parseBlocks keeps output without a prompt and respects the limit", () => {
  assert.equal(parseBlocks("just text").length, 1);
  assert.equal(parseBlocks("remote$ ready\n")[0].command, "remote$ ready");
  const many = Array.from({ length: 10 }, (_, i) => `$ c${i}`).join("\n");
  assert.equal(parseBlocks(many, 3).length, 3);
});

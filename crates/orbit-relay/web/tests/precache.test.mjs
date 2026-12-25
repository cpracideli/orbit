import assert from "node:assert/strict";
import { readFile, stat } from "node:fs/promises";
import test from "node:test";

const web = new URL("../", import.meta.url);

// Paths are compared relative to the web root, without the leading "./".
const normalize = (path) => path.replace(/^\.\//, "");

// Resolve a relative reference found in `fromFile` (also relative to the web
// root) to a web-root-relative path, e.g. ("./i18n.js", "app.js") -> "i18n.js".
function resolve(reference, fromFile) {
  return normalize(new URL(reference, new URL(fromFile, web)).pathname.slice(web.pathname.length));
}

async function precacheList() {
  const source = await readFile(new URL("sw.js", web), "utf8");
  const shell = source.match(/const SHELL = \[([\s\S]*?)\];/);
  assert.ok(shell, "sw.js should declare the SHELL precache list");
  return [...shell[1].matchAll(/"([^"]+)"/g)].map(([, path]) => normalize(path));
}

// Every script the phone app loads: the <script> tags in index.html plus the
// static and dynamic imports reachable from them (app.js and its modules).
async function importedScripts() {
  const index = await readFile(new URL("index.html", web), "utf8");
  const queue = [...index.matchAll(/<script[^>]*\bsrc="(\.[^"]+\.m?js)"/g)]
    .map(([, src]) => resolve(src, "index.html"));
  assert.ok(queue.includes("app.js"), "index.html should load app.js");

  const found = new Set();
  while (queue.length > 0) {
    const file = queue.pop();
    if (found.has(file)) continue;
    found.add(file);
    const source = await readFile(new URL(file, web), "utf8");
    const references = [
      ...source.matchAll(/^\s*(?:import|export)\b[^;]*?\bfrom\s*["'](\.[^"']+\.m?js)["']/gm),
      ...source.matchAll(/^\s*import\s*["'](\.[^"']+\.m?js)["']/gm),
      ...source.matchAll(/\bimport\(\s*["'](\.[^"']+\.m?js)["']\s*\)/g),
    ];
    for (const [, reference] of references) queue.push(resolve(reference, file));
  }
  return found;
}

test("every script the phone app imports is precached by the service worker", async () => {
  const precached = new Set(await precacheList());
  const imported = await importedScripts();
  assert.ok(imported.size > 1, "the import walk should reach beyond app.js");
  assert.deepEqual([...imported].filter((file) => !precached.has(file)).sort(), []);
});

test("every precached file exists on disk", async () => {
  const precached = await precacheList();
  assert.ok(precached.length > 0, "the precache list should not be empty");
  const missing = [];
  for (const file of precached) {
    try {
      await stat(new URL(file || ".", web));
    } catch {
      missing.push(file);
    }
  }
  assert.deepEqual(missing, []);
});

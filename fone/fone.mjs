// The phone app in a real mobile browser engine, with the real relay and the real Orbit or orbit-server.
import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import { createIdentity } from "../../crypto.js";

const require = createRequire(import.meta.url);
const playwright = require("playwright");
const [host, engine] = process.argv.slice(2);
const OUT = process.env.LAB_OUT ?? "/tmp/out";
const EXE = process.env.EXE;
const WEB = new URL("../..", import.meta.url).pathname;
fs.mkdirSync(OUT, { recursive: true });
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
let good = 0; const bad = [];
const ok = (name, c, extra = "") => { if (c) good++; else bad.push(name); console.log(`${c ? "ok  " : "FAIL"} ${name}${c ? "" : `  >> ${String(typeof extra === "string" ? extra : JSON.stringify(extra)).replace(/\s+/g, " ").slice(0, 500)}`}`); return c; };
const sh = (cmd, cwd) => execFileSync("bash", ["-c", cmd], { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
const w = (f, t) => { fs.mkdirSync(f.replace(/\/[^/]*$/, ""), { recursive: true }); fs.writeFileSync(f, t); };

// ---- project, notes and agents of the lab
const HOME = "/tmp/casa"; const P = `${HOME}/loja`; const V = `${HOME}/cofre`; const PROOF = "/tmp/lab-proof";
const FAKE = "ghp_" + "a1B2".repeat(9);
w(`${P}/src/main.rs`, 'fn main() {\n    println!("oi");\n}\n'); w(`${P}/README.md`, "# Loja\n\nUm projeto de **teste**.\n"); w(`${P}/package.json`, '{"name":"loja","scripts":{"test":"echo ok"}}\n');
w(`${P}/foto.bin`, Buffer.from([0, 1, 2, 3, 0, 9])); w(`${P}/.gitignore`, ".env\n"); w(`${P}/.env`, "CHAVE=local\n");
sh(`git init -q -b main; git config user.name Ana; git config user.email ana@example.com; git add .; git commit -qm "Primeiro commit"; git checkout -qb feature/login; echo 'pub fn login() {}' > src/login.rs; git add .; git commit -qm Login; git checkout -q main; git clone -q --bare . ../loja.git; git remote add origin ../loja.git; git fetch -q; git branch -q -u origin/main`, P);
w(`${P}/README.md`, "# Loja\n\nUm projeto de **teste** alterado.\n"); w(`${P}/novo.txt`, "arquivo novo\n");
sh(`git worktree add -q ../loja-wt -b conserto; cd ../loja-wt; echo x > x.txt; git add .; git -c user.name=A -c user.email=a@b.c commit -qm X`, P);
w(`${V}/.obsidian/app.json`, "{}"); w(`${V}/Inicio.md`, "---\ntags: [orbit]\n---\n# Inicio\n\nVeja [[Plano]].\n"); w(`${V}/Ideias/Plano.md`, "# Plano\n\n- [ ] um\n");
const head = (n, d, more = "") => `---\nname: ${n}\ndescription: ${d}\n${more}---\n\nCorpo de ${n}.\n`;
const SECRET = "segredo-que-nao-pode-aparecer";
w(`${P}/.claude/skills/revisar-pr/SKILL.md`, head("revisar-pr", "Revisa um pull request seguindo as regras da loja, do mais grave ao mais simples", "campo-novo: {a: 1}   # nota\n"));
w(`${P}/.claude/skills/revisar-pr/scripts/lista.py`, 'print("lista")\n'); w(`${P}/.agents/skills/migracao/SKILL.md`, head("migracao", "Escreve migrações do banco com volta"));
w(`${HOME}/.claude/skills/traduzir/SKILL.md`, head("traduzir", '"Traduz textos: pt para en"', "model: haiku\n").replaceAll("\n", "\r\n"));
w(`${HOME}/guardadas/changelog/SKILL.md`, head("changelog", "Escreve o changelog")); fs.mkdirSync(`${HOME}/.agents/skills`, { recursive: true }); fs.symlinkSync(`${HOME}/guardadas/changelog`, `${HOME}/.agents/skills/changelog`);
w("/tmp/fora/SKILL.md", head("de-fora", SECRET)); fs.symlinkSync("/tmp/fora", `${P}/.claude/skills/de-fora`);
w(`${P}/.claude/agents/revisor.md`, head("revisor", "Lê o código e aponta riscos")); w(`${P}/.claude/agents/sem-nome.md`, "---\ndescription: x\n---\n");
w(`${P}/.claude/commands/git/commit.md`, "---\ndescription: Faz o commit\n---\nx"); w(`${P}/AGENTS.md`, "# Regras da loja\n"); w(`${HOME}/.claude/CLAUDE.md`, "Responda em português.\n");
w(`${P}/.mcp.json`, JSON.stringify({ mcpServers: { banco: { command: "npx", args: ["-y", "@loja/mcp", "--token", SECRET], env: { DB_SENHA: SECRET } } } }));
w(`${HOME}/.claude/settings.json`, JSON.stringify({ permissions: { defaultMode: "default" } }));
w(`${HOME}/.claude.json`, JSON.stringify({ hasCompletedOnboarding: true, hasSeenAutoDefaultNudge: true, theme: "dark", customApiKeyResponses: { approved: ["fake-key-for-local-mock".slice(-20)], rejected: [] }, projects: { [P]: { hasTrustDialogAccepted: true, hasCompletedProjectOnboarding: true, enabledMcpjsonServers: [], disabledMcpjsonServers: ["banco"] }, [V]: { hasTrustDialogAccepted: true } } }));
if (process.env.PARTE === "3") { const { seed } = await import("./conversas.mjs"); seed({ w, fs, HOME, P }); }
let extra = ""; if (process.env.PARTE === "4") { const { seed, config } = await import("./modelo.mjs"); seed({ w, fs, HOME, P }); extra = config(P); }
const env = { ...process.env, HOME, PATH: `${HOME}/bin:${process.env.PATH}`, IS_SANDBOX: "1", ANTHROPIC_BASE_URL: "http://127.0.0.1:8899", ANTHROPIC_API_KEY: "fake-key-for-local-mock", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1", DISABLE_AUTOUPDATER: "1", ORBIT_CONFIG_DIR: "/tmp/cfg", ICED_BACKEND: "tiny-skia", ORBIT_NO_UPDATE_CHECK: "1", WINIT_UNIX_BACKEND: "x11", RUST_BACKTRACE: "1", RUST_LOG: "orbit=debug,orbit_host=debug,orbit_relay=debug,warn" };
for (const k of ["WAYLAND_DISPLAY", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME"]) delete env[k];
const log = fs.openSync(`${OUT}/host.log`, "a"); const kids = [];
const run = (exe, args, e = env) => { const k = spawn(exe, args, { env: e, stdio: ["ignore", log, log] }); kids.push(k); return k; };
run("python3", ["-I", new URL("mock_api.py", import.meta.url).pathname, "8899"], process.env);
const relayEnv = { ...process.env, ORBIT_RELAY_BIND: "127.0.0.1:8787", ORBIT_RELAY_PUBLIC_URL: "http://localhost:8787", ORBIT_RELAY_WEB_DIR: WEB };
const startRelay = () => run(`${EXE}/orbit-relay-linux-x86_64`, [], relayEnv);
let relay = startRelay(); await wait(1200);

// ---- the computer or the server
const device = createIdentity(); let api; let pairUrl; let desktopRecord;
if (host === "desktop") {
  const me = createIdentity();
  w("/tmp/cfg/config.toml", `api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\nvaults = ["${V}"]\n[remote]\nrelay_url = "http://localhost:8787"\ndesktop_name = "PC do teste"\n${extra}`);
  fs.writeFileSync("/tmp/cfg/remote.json", JSON.stringify({ identity: { version: 1, secret_key: me.secret }, devices: [{ device_id: device.id, public_key_b64: device.publicKey, name: "Fone", paired_at: new Date().toISOString() }] }), { mode: 0o600 });
  desktopRecord = { id: me.id, publicKey: me.publicKey, relayUrl: "http://localhost:8787", name: "localhost:8787", readOnly: false };
  run(`${EXE}/orbit`, []);
  for (let i = 0; i < 100 && !fs.existsSync("/tmp/cfg/api.json"); i++) await wait(200);
  api = async (tool, args = {}) => { const info = JSON.parse(fs.readFileSync("/tmp/cfg/api.json", "utf8")); const d = JSON.parse(execFileSync("curl", ["-s", "-X", "POST", "-H", `authorization: Bearer ${info.token}`, "-H", "content-type: application/json", "--data-binary", JSON.stringify({ tool, arguments: args }), `${info.url}/v1/call`], { encoding: "utf8" })); return d.ok ? d.result : { error: d.error }; };
  await wait(1500); console.log(JSON.stringify(await api("create_group", { path: P, name: "Loja" })).slice(0, 200)); if (process.env.PARTE === "4") await api("create_group", { path: V, name: "Cofre" }); await api("focus", { group: "Loja" });
} else {
  w("/tmp/srv/config.toml", `relay_url = "http://localhost:8787"\nserver_name = "Servidor teste"\nallowed_roots = ["${HOME}"]\nvaults = ["${V}"]\n[[workspace]]\nname = "Loja"\npath = "${P}"\nlinked_vaults = ["${V}"]\n`); fs.chmodSync("/tmp/srv/config.toml", 0o600);
  const args = ["run", "--config", "/tmp/srv/config.toml", "--state-dir", "/tmp/srv/state", "--socket", "/tmp/srv/s.sock"];
  if (process.env.SAND) {
    // As the service file does: everything read only but these folders.
    fs.mkdirSync("/tmp/srv/state", { recursive: true });
    const set = Object.entries({ HOME, PATH: env.PATH }).map(([k, v]) => `--setenv=${k}=${v}`);
    run("sudo", ["systemd-run", "--unit=orbit-lab", `--uid=${process.getuid()}`, `--gid=${process.getgid()}`, "-p", "ProtectSystem=strict", "-p", "ProtectHome=read-only", "-p", `ReadWritePaths=${P} ${HOME}/.claude -${HOME}/.codex -${HOME}/.gemini -${HOME}/.agents /tmp/srv`, "-p", `StandardError=append:${OUT}/server.log`, ...set, `${EXE}/orbit-server-linux-x86_64`, ...args]);
  } else { globalThis.startServer = () => run(`${EXE}/orbit-server-linux-x86_64`, args); globalThis.server = globalThis.startServer(); } await wait(2500);
  pairUrl = execFileSync(`${EXE}/orbit-server-linux-x86_64`, ["pair", "--socket", "/tmp/srv/s.sock"], { encoding: "utf8" }).match(/https?:\/\/\S+/)?.[0];
}

// ---- the phone
const phone = engine === "webkit" ? playwright.devices["iPhone 13"] : playwright.devices["Pixel 7"];
const browser = await playwright[engine].launch();
const { defaultBrowserType, ...look } = phone;
const context = await browser.newContext({ ...look, locale: "pt-BR", ...(engine === "chromium" ? { permissions: ["clipboard-read", "clipboard-write"] } : {}) });
const errors = []; const page = await context.newPage(); page.setDefaultTimeout(5000);
const watch = (pg, name) => { pg.on("pageerror", (e) => errors.push(`${name}: ${e.message}`)); pg.on("console", (m) => m.type() === "error" && errors.push(`${name} console: ${m.text()}`)); pg.on("dialog", (d) => { console.log("dialog:", d.message()); d.accept(); }); };
watch(page, "fone");
let n = 0; const wide = [];
const text = () => page.innerText("body");
/** Picture, and what sticks out of the screen or is too small for a finger. */
async function shot(name) {
  await page.screenshot({ path: `${OUT}/${String(++n).padStart(2, "0")}-${name}.png` });
  const found = await page.evaluate(() => {
    const out = []; const W = innerWidth;
    if (document.scrollingElement.scrollWidth > W + 1) out.push(`page scrolls sideways ${document.scrollingElement.scrollWidth}>${W}`);
    const sheet = document.querySelector(".approval-overlay"); const root = sheet ?? document;
    for (const el of root.querySelectorAll("button, a, input, select, textarea, summary")) {
      const r = el.getBoundingClientRect(); if (!r.width || !r.height || getComputedStyle(el).visibility === "hidden") continue;
      const scroller = el.closest(".key-strip, .activity-bar, .git-bar, .code-scroll, .crumb-bar, .attach-strip, .graph-scroll, .seg, .terminal-output");
      const label = (el.getAttribute("aria-label") || el.innerText || el.id || "").trim().slice(0, 40);
      if (!scroller && (r.right > W + 1 || r.left < -1)) out.push(`off screen: ${label}`);
      if (r.height < 28 || r.width < 24) out.push(`small ${Math.round(r.width)}x${Math.round(r.height)}: ${label}`);
      if (["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName) && parseFloat(getComputedStyle(el).fontSize) < 16) out.push(`font ${getComputedStyle(el).fontSize} (iOS zoom): ${el.id || label}`);
    }
    return [...new Set(out)];
  });
  for (const f of found) wide.push(`${name}: ${f}`);
}
const tap = async (sel, ms = 500) => { await page.locator(sel).first().tap(); await wait(ms); };
const T = (t) => `button:has-text("${t}")`;
const until = async (re, ms = 8000, where = text) => { const end = Date.now() + ms; let last = ""; while (Date.now() < end) { last = await where(); if (re.test(last)) return true; await wait(150); } return ok(`até aparecer ${re}`, false, last) && false; };
const SAND = Boolean(process.env.SAND);
const step = async (name, f) => { const mine = /^modelo/.test(name) ? "4" : /^conversas/.test(name) ? "3" : /^(skills|teclado|convidado)/.test(name) ? "2" : "1"; if (name !== "conectar" && process.env.PARTE !== mine) return; if (SAND && /convidado/.test(name)) return; try { await f(); } catch (e) { ok(name, false, e.message.split("\n").slice(0, 3).join(" | ")); await shot(`ERRO-${name.replace(/\W+/g, "-")}`).catch(() => {}); } await closeSheets(); };
const closeSheets = async () => { for (let i = 0; i < 2; i++) { const o = page.locator('.approval-overlay[data-action="sheet-close"], .approval-overlay[data-action="menu-close"]'); if (await o.count()) { await page.touchscreen.tap(20, 20); await wait(300); } } };
const goHome = async () => { for (let i = 0; i < 5 && !(await page.locator('.tab-bar [data-screen="home"]').count()); i++) { await closeSheets(); const back = page.locator('.term-head [data-screen], .back-link, .term-head button').first(); if (await back.count()) await back.tap(); await wait(400); } await tap('.tab-bar [data-screen="home"]'); };
const goProject = async (tab) => { await goHome(); if (await page.locator('[data-view="projects"]').count()) await tap('[data-view="projects"]', 200); await tap('.project-row:has-text("Loja")'); if (tab) await tap(`[data-project-tab="${tab}"]`, 900); };
const type = async (t) => { await page.fill("#terminal-input", t); await tap(".send-button", 900); };
const term = () => page.innerText("#terminal-output");

await step("conectar", async () => {
  if (pairUrl) { await page.goto(pairUrl); await wait(900); await shot("parear"); await tap("#pair-url", 1500); } else {
    await page.goto("http://localhost:8787/");
    await page.evaluate(async ({ identity, desktop }) => {
      const db = await new Promise((r, j) => { const q = indexedDB.open("orbit-remote", 1); q.onupgradeneeded = () => q.result.createObjectStore("records", { keyPath: "key" }); q.onsuccess = () => r(q.result); q.onerror = () => j(q.error); });
      await new Promise((r) => { const tx = db.transaction("records", "readwrite"); const s = tx.objectStore("records"); s.put({ key: "identity", value: identity }); s.put({ key: `desktop:${desktop.id}`, value: desktop }); s.put({ key: "last-desktop", value: desktop.id }); tx.oncomplete = r; }); db.close();
    }, { identity: device, desktop: desktopRecord });
    await page.reload();
  }
  ok("conecta e mostra o projeto", await until(/Loja/)); await wait(800); await shot("inicio");
});

await step("terminal", async () => {
  await goProject(); await shot("projeto"); await tap("[data-start-terminal]", 2500); ok("abre terminal", await page.locator("#terminal-input").count());
  await type("echo conta-$((40+2))"); ok("comando roda", await until(/conta-42/, 8000, term)); await type("false"); await shot("terminal-blocos");
  await type("sleep 60"); await tap('[data-key="Ctrl C"]', 800); await type("echo depois-do-ctrl-c"); ok("Ctrl C interrompe", await until(/\ndepois-do-ctrl-c/, 6000, term));
  await tap('[data-key="↑"]', 300); await tap('[data-key="Enter"]', 900); ok("seta e Enter repetem", ((await term()).match(/^depois-do-ctrl-c/gm) ?? []).length >= 2, await term());
  await tap('[data-action="menu"]'); await shot("menu-terminal"); await tap('[data-term-view="screen"]'); await tap('[data-font-delta="1"]'); await closeSheets(); await shot("terminal-tela");
  if (engine === "chromium") { await tap('[data-action="menu"]'); await tap('[data-action="copy-output"]'); ok("copia a saída", /conta-42/.test(await page.evaluate(() => navigator.clipboard.readText()))); }
  await tap('[data-action="menu"]'); await tap('[data-action="clear"]'); await tap('[data-action="menu"]'); await tap('[data-term-view="blocks"]'); await closeSheets();
  await tap('.key-button[data-open-sheet="snippets"]'); await page.fill("#snippet-label", "Data"); await page.fill("#snippet-cmd", "echo do-snippet"); await tap("#snippet-form button"); await shot("snippets"); await tap("[data-run-snippet]:text-is('Enviar') >> nth=0", 1200); ok("snippet roda", await until(/do-snippet/, 5000, term));
  await tap('[data-open-sheet="long-prompt"]'); await page.fill("#long-prompt-text", "echo linha-um\necho linha-dois"); await shot("mensagem-longa"); await tap("#long-prompt-form .primary", 1500); ok("mensagem longa chega", await until(/linha-dois/, 5000, term)); if (/\$ *echo linha-um/.test(await term())) await tap('[data-key="Enter"]');
  await page.setInputFiles; const [chooser] = await Promise.all([page.waitForEvent("filechooser"), page.locator('[data-action="attach"]').first().tap()]); await chooser.setFiles({ name: "nota do fone.txt", mimeType: "text/plain", buffer: Buffer.from("do celular\n") }); await wait(1500); await shot("anexo"); await type("cat"); await wait(800); ok("arquivo anexado chega", await until(/do celular/, 6000, term));
  await tap(".term-switcher"); await shot("abas"); await closeSheets();
});

await step("arquivos", async () => {
  await goProject("files"); ok("lista arquivos", await until(/README\.md/)); await shot("arquivos"); await tap('[data-open-dir="src"]', 900); await tap('[data-open-file="src/main.rs"]', 900); ok("abre arquivo", await until(/println/)); await shot("arquivo"); await tap('[data-action="close-file"]'); ok("volta para a pasta", /main\.rs/.test(await text())); await tap('[data-open-dir=""]', 900); await tap('[data-open-file="foto.bin"]', 900); ok("binário avisa", await until(/Arquivo binário/)); await tap('[data-action="close-file"]');
});

await step("git", async () => {
  await goProject("git"); ok("mostra alterações", await until(/novo\.txt/)); await shot("git"); await tap('[data-git-diff="README.md"]', 1000); ok("mostra o diff", await until(/alterado/)); await shot("diff");
  await tap("[data-review-line] >> nth=-1", 600); if (await page.locator("#review-text").count()) { await page.fill("#review-text", "Troque a palavra"); await shot("comentario"); await tap('#review-form [type="submit"]'); } else ok("comentar linha", false, await text());
  await tap('[data-action="git-close-diff"]'); await shot("git-com-comentario"); await tap('[data-git-stage="README.md"]', 1200); ok("prepara", await until(/Preparadas \(1\)/)); await tap('[data-git-stage="README.md"]', 1200); await tap('[data-git-stage-all="1"]', 1200); await tap('[data-git-stage="novo.txt"]', 1200); ok("prepara tudo", await until(/Preparadas \(\d+\)/));
  await page.fill("#git-commit-msg", "Do celular"); await tap("#git-commit-form .primary", 1800); ok("commit", /Do celular/.test(sh("git log -1 --format=%s", P)), await text());
  w(`${P}/chave.txt`, `token = "${FAKE}"\n`); await tap('[data-action="git-refresh"]', 1200); await tap('[data-git-stage="chave.txt"]', 1200); await page.fill("#git-commit-msg", "Com segredo"); await tap("#git-commit-form .primary", 1500); ok("segredo barra o commit", await page.locator(".git-secret-warn").count() && !/Com segredo/.test(sh("git log -1 --format=%s", P)), await text()); await shot("segredo"); await tap('[data-action="git-secret-dismiss"]');
  await tap('[data-git-stage="chave.txt"]', 1000); fs.rmSync(`${P}/chave.txt`);
  await tap('[data-git-sync="push"]', 2500); ok("push", /Do celular/.test(sh("git log -1 --format=%s main", `${HOME}/loja.git`)), await text()); await tap('[data-git-sync="fetch"]', 1500);
  await tap('[data-git-subtab="history"]', 1200); ok("histórico", await until(/Primeiro commit/)); await shot("historico"); await tap("[data-git-commit-open]", 1200); ok("commit aberto", await until(/Arquivos \(\d/)); await shot("commit"); await tap("[data-git-diff]", 1200); await tap('[data-action="git-close-diff"]'); await tap('[data-action="git-close-commit"]');
  if (await page.locator('[data-git-subtab="worktrees"]').count()) { await tap('[data-git-subtab="worktrees"]', 2500); ok("worktrees", await until(/conserto/)); await shot("worktrees"); }
  await tap('[data-git-subtab="changes"]'); await tap('[data-action="git-refs"]', 1500); await shot("branches"); await tap('[data-git-checkout="feature/login"]', 2000); ok("troca de branch", /feature\/login/.test(sh("git branch --show-current", P)), await text()); await tap('[data-action="git-refs"]', 1500); await tap('[data-git-checkout="main"]', 2000); ok("volta para a main", /main/.test(sh("git branch --show-current", P)), await text());
});

await step("notas", async () => {
  await goProject("notes"); ok("lista notas", await until(/Inicio/)); await shot("notas"); await page.fill("#note-search", "plano"); await wait(400); ok("busca nota", !/Inicio\.md/.test(await text())); await page.fill("#note-search", ""); await wait(300);
  await tap('[data-open-note="Inicio.md"]', 900); await shot("nota"); await tap('[data-action="note-edit-start"]'); await page.fill("#note-edit-text", "# Inicio\n\nMudei no celular.\n"); await shot("nota-editar"); await tap("#note-edit-form .primary", 1500); ok("salva nota", /Mudei no celular/.test(fs.readFileSync(`${V}/Inicio.md`, "utf8")), await text()); await shot("nota-salva"); ok("nota salva mostra o texto novo", /Mudei no celular/.test(await text()), await text());
  if (await page.locator('[data-action="note-close"]').count()) await tap('[data-action="note-close"]'); await tap('[data-action="note-new-open"]'); await page.fill("#note-new-title", "Do celular"); await page.fill("#note-new-body", "# Nova\n"); await tap("#note-create-form .primary", 1500); ok("cria nota", fs.existsSync(`${V}/Do celular.md`), await text());
});

if (host === "desktop") await step("grafo e uso", async () => {
  await goProject("graph"); await wait(800); await shot("grafo"); ok("grafo abre", /Orquestrador|Execuções/.test(await text())); await tap('[data-screen="usage"]', 1500); await shot("uso"); ok("uso abre", /Hoje/.test(await text()), await text());
});

await step("agente e pedidos", async () => {
  await tap('.tab-bar [data-screen="new-agent"]'); await shot("novo-agente"); await page.selectOption("#agent-provider", "claude"); await page.fill("#agent-prompt", "RUN agora"); await tap('#agent-form [type="submit"]', 1000);
  ok("pedido chega", await until(/Permitir/, 25000)); await wait(900); await shot("pedido"); await tap("[data-approve]", 1500); let i = 0; while (!fs.existsSync(PROOF) && i++ < 40) await wait(200); ok("Permitir roda o comando", fs.existsSync(PROOF)); await until(/terminei|Pronto/, 12000); await shot("agente");
  await type("ASK agora"); ok("pergunta chega", await until(/Postgres/, 20000)); await wait(900); await shot("pergunta"); await tap("[data-ask-pick] >> nth=1", 1200); if (await page.locator("[data-ask-answer]").count()) await tap("[data-ask-answer]", 1000); ok("resposta fecha a folha", await page.locator("#approvals").count() === 0); await wait(2500);
  for (let i = 0; i < 4 && !/plan mode on/.test(await term()); i++) await tap('[data-key="Shift Tab"]', 900); ok("Shift Tab muda o modo", /plan mode on/.test(await term()), (await term()).slice(-300));
  await type("PLANEJE agora"); const plan = await until(/Criar o arquivo/, 20000); ok("plano chega", plan); await wait(900); await shot("plano"); if (await page.locator("[data-reject]").count()) await tap("[data-reject]", 1500);
});

await step("fila", async () => {
  await goProject("sessions"); await wait(500); await shot("fila-vazia"); if (!(await page.locator("#queue-text").count())) return ok("fila aparece", false, await text());
  await tap('[data-queue-pause="1"]', 500).catch(() => {}); await page.fill("#queue-text", "Diga oi"); await tap("#queue-form .primary", 1200); ok("entra na fila", await until(/Fila de pedidos \(1\)|está fazendo|Prontos/)); await shot("fila"); if (await page.locator('[data-queue-pause="0"]').count()) await tap('[data-queue-pause="0"]', 3000); ok("sai da fila", await until(/está fazendo|Prontos \(\d/, 15000)); await shot("fila-andando");
});

await step("ajustes", async () => {
  await goProject(); await tap('.back-link'); await tap('.tab-bar [data-screen="settings"]'); await shot("ajustes"); await tap('[data-theme-set="light"]'); await shot("ajustes-claro"); await tap('.tab-bar [data-screen="home"]'); await shot("inicio-claro"); await tap('.tab-bar [data-screen="settings"]'); await tap("[data-rename]"); await page.fill(".rename-form input", "Meu PC"); await tap(".rename-form .accent", 600); ok("renomeia", /Meu PC/.test(await text())); await tap("[data-safety]"); await shot("numero-de-seguranca"); await tap("[data-safety-ok]"); await tap('[data-theme-set="dark"]');
  if (await page.locator('[data-action="open-access-log"]').count()) { await tap('[data-action="open-access-log"]', 900); await shot("log"); ok("log de acessos", /open_shell/.test(await text()), await text()); await closeSheets(); }
  await tap('[data-language-set="en"]', 2500); ok("inglês", await until(/Settings|Projects/)); await tap('.tab-bar [data-screen="settings"]'); await tap('[data-language-set="pt"]', 2500); await until(/Projetos/);
  await tap('[data-open-sheet="hosts"]'); await shot("trocar-computador"); await closeSheets();
});

await step("deitado", async () => { const size = page.viewportSize(); await goProject(); await tap(".session-row", 1500); await page.setViewportSize({ width: size.height, height: size.width }); await wait(700); await shot("deitado-terminal"); await page.setViewportSize({ width: size.width, height: 360 }); await wait(500); await shot("teclado-aberto"); ok("campo visível com o teclado", (await page.locator("#terminal-input").boundingBox())?.y < 340); await page.setViewportSize(size); await wait(400); });

await step("servidor", async () => {
  if (host === "desktop") { if (process.env.OLD) return; await goProject(); const before = await page.locator(".session-row").count(); await tap('.session-row:has-text("Shell")', 1200); await tap('[data-action="menu"]'); await shot("fechar-terminal"); await tap(".danger-soft[data-close-session]", 2000); await goProject(); ok("fecha terminal do computador", await page.locator(".session-row").count() === before - 1, await text()); return; }
  await goProject(); await tap(".back-link"); fs.mkdirSync(`${HOME}/api`, { recursive: true }); await tap('[data-open-sheet="create-workspace"]'); await page.fill("#create-ws-name", "api"); await page.fill("#create-ws-path", `${HOME}/api`); await shot("novo-projeto"); await tap("#create-ws-form .primary", 1500); ok("cria projeto", await until(/\bapi\b/));
  await goProject(); await tap(".session-row", 1200); await tap('[data-action="menu"]'); await tap(".danger-soft[data-close-session]", 1500); ok("fecha terminal", !(await page.locator("#terminal-input").count())); await shot("terminal-fechado");
});

if (host === "desktop") await step("convidado", async () => {
  const made = await api("create_terminal", { group: "Loja", focus: true }); await wait(1500); sh(`w=$(xdotool search --onlyvisible --name Orbit | tail -1); echo janela $w; xdotool windowfocus $w; xdotool mousemove 640 400 click 1; sleep .6; xdotool key Return; sleep .8; xdotool key ctrl+k; sleep 1.2; import -window root ${OUT}/97-x-paleta.png; xdotool type --delay 60 'aba por link'; sleep 1; import -window root ${OUT}/98-x-busca.png; xdotool key Return; sleep .7; import -window root ${OUT}/99-x-link.png; sleep 5; import -window root ${OUT}/99-x-link2.png; xclip -o -selection clipboard -t TARGETS || true; xclip -o -selection primary | head -c 80 || true`); const link = sh("timeout 3 xclip -o -selection clipboard || true").trim(); if (!ok("link copiado", /ro=1/.test(link), [link.slice(0, 60), made])) return;
  const other = await browser.newContext({ ...look, locale: "pt-BR" }); const g = await other.newPage(); watch(g, "convidado"); g.setDefaultTimeout(5000); await g.goto(link); await wait(900); await g.locator("#pair-url").tap(); await wait(2500); await g.screenshot({ path: `${OUT}/${String(++n).padStart(2, "0")}-convidado.png` }); ok("convidado só vê a aba", await g.locator("#terminal-output").count() === 1 && await g.locator("#terminal-input").count() === 0, await g.innerText("body")); if (await g.locator(".term-head [data-screen]").count()) { await g.locator(".term-head [data-screen]").tap(); await wait(500); await g.screenshot({ path: `${OUT}/${String(++n).padStart(2, "0")}-convidado-inicio.png` }); } globalThis.guest = g;
});

if (process.env.PARTE === "2" && fs.existsSync(new URL("skills.mjs", import.meta.url))) { const { skills } = await import("./skills.mjs"); await skills({ page, step, ok, tap, T, until, wait, text, shot, goHome, goProject, closeSheets, fs, HOME, P, SECRET, SAND, host, engine, api, sh, browser, look, w, context }); }

if (process.env.PARTE === "4") { const { modelo } = await import("./modelo.mjs"); await modelo({ page, step, ok, tap, until, wait, text, term, type, shot, goHome, goProject, fs, HOME, P, V, host, engine, api, sh, OUT }); }

if (process.env.PARTE === "3") { const { conversas } = await import("./conversas.mjs"); await conversas({ page, step, ok, tap, until, wait, text, term, type, shot, goHome, goProject, fs, HOME, P, host, engine, api, sh, OUT }); }

await step("queda e volta", async () => {
  relay.kill(); await wait(1200); await goProject().catch(() => {}); await shot("sem-conexao"); ok("diz que está sem conexão", /Sem conexão|Reconect|conex/i.test(await text()), await text()); relay = startRelay(); ok("reconecta sozinho", await until(/Loja/) && await (async () => { for (let i = 0; i < 90; i++) { if (!(await page.locator(".offline-strip").count())) return true; await wait(500); } return false; })()); await wait(500); await shot("voltou");
});

const real = errors.filter((e) => !/interactive-widget|ERR_CONNECTION_REFUSED|WebSocket|Failed to load resource|Could not connect/.test(e));
ok("nenhum erro de página", real.length === 0, real);
console.log("\nTELA:"); for (const x of [...new Set(wide)]) console.log("  " + x);
console.log(`\n${host}/${engine}: ${good} ok, ${bad.length} falhas`); for (const b of bad) console.log("  - " + b);
if (SAND) console.log("lixeiras:", sh("find /tmp/casa -path '*rash*' | head -30; sudo journalctl -u orbit-lab --no-pager | tail -5"));
await browser.close(); kids.forEach((k) => k.kill()); process.exit(0);

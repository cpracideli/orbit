const OLD = "0a1b2c3d-1111-4222-8333-444455556666"; const CODEX = "0a1b2c3d-2222-4222-8333-444455556666"; const GONE = "0a1b2c3d-3333-4222-8333-444455556666"; const OUTSIDE = "0a1b2c3d-4444-4222-8333-444455556666"; const GEM = "abcdef12-5555-4222-8333-444455556666";
export function seed({ w, fs, HOME, P }) {
  const claude = (id, cwd, prompt, answer) => w(`${HOME}/.claude/projects/${id.slice(9, 13)}/${id}.jsonl`, [["user", prompt], ["assistant", answer]].map(([type, content]) => JSON.stringify({ type, cwd, gitBranch: "main", message: { role: type, content } })).join("\n") + "\n");
  for (const d of [`${HOME}/site`, `${HOME}/muitas`, "/tmp/fora-da-raiz"]) fs.mkdirSync(d, { recursive: true });
  claude(OLD, `${HOME}/site`, "Troque a cor do botão de comprar", "O cálculo do frete usava o CEP errado, e troquei a cor."); claude(GONE, `${HOME}/apagada`, "Suba a versão velha", "Pronto"); claude(OUTSIDE, "/tmp/fora-da-raiz", "Conversa de fora da raiz", "ok");
  const codex = (id, cwd, prompt, day) => w(`${HOME}/.codex/sessions/2026/12/${day}/rollout-2026-12-${day}T10-00-00-${id}.jsonl`, [{ type: "session_meta", payload: { id, cwd, source: "cli" } }, { type: "event_msg", payload: { type: "user_message", message: prompt } }].map((x) => JSON.stringify(x)).join("\n") + "\n");
  for (let i = 0; i < 250; i++) codex(`0a1b2c3d-9999-4222-8333-${String(i).padStart(12, "0")}`, `${HOME}/muitas`, `Pedido número ${i} ${"com um texto comprido ".repeat(8)}`, "10");
  for (const f of fs.readdirSync(`${HOME}/.codex/sessions/2026/12/10`)) fs.utimesSync(`${HOME}/.codex/sessions/2026/12/10/${f}`, 1765000000, 1765000000);
  codex(CODEX, P, "Publique o deploy da loja", "20");
  w(`${HOME}/.gemini/tmp/loja/.project_root`, `${P}\n`); w(`${HOME}/.gemini/tmp/loja/chats/session-2026-12-20T10-00-abcdef12.jsonl`, `${JSON.stringify({ sessionId: GEM, projectHash: "x", startTime: "2026-12-20T10:00:00Z", kind: "main" })}\n${JSON.stringify({ id: "1", type: "user", content: "Revise o README" })}\n`);
  w(`${HOME}/bin/codex`, `#!/bin/sh\n[ "$1" = --version ] && { echo codex-cli 0.99.0; exit 0; }\necho "codex-de-teste $*" | tee -a /tmp/codex.log\nexec cat\n`); fs.chmodSync(`${HOME}/bin/codex`, 0o755);
}

export async function conversas({ page, step, ok, tap, until, wait, text, term, type, shot, goHome, goProject, fs, HOME, P, host, engine, api, sh, OUT }) {
  const list = () => page.innerText("#conversation-list").catch(() => "");
  const open = async () => { await goProject(); await tap("[data-past]", 900); await until(/Arrume o checkout/, 8000, list); };
  const pick = (t) => tap(`.conv-row:has-text("${t}")`, 900);
  const resume = async () => { await tap('[data-conv="resume"]', 1500); };
  const procs = () => sh("ps -eo args | grep -E 'claude|codex-de|/codex' | grep -v grep || true");
  const session = () => page.getAttribute("#terminal-output", "data-session");
  const rows = async () => { await goProject(); return page.locator(".session-row").count(); };
  const transcripts = () => sh(`grep -rl 'Arrume o checkout' ${HOME}/.claude/projects || true`).trim().split("\n").filter(Boolean);
  let first; let file;

  await step("conversas: começa uma", async () => {
    await goProject(); ok("conversas: botão no projeto", await page.locator("[data-past]").count() === 1); await shot("conversas-projeto");
    await tap("[data-start-agent]"); ok("conversas: botão em Agentes", await page.locator("#agent-form [data-past]").count() === 1); await page.selectOption("#agent-provider", "claude"); await page.fill("#agent-prompt", "Arrume o checkout da loja"); await tap('#agent-form [type="submit"]', 1000);
    ok("conversas: o agente responde", await until(/terminei/, 30000, term)); first = await session(); await type("Agora confira o carrinho"); await wait(3500); file = transcripts()[0]; ok("conversas: uma conversa gravada", transcripts().length === 1, transcripts());
    await tap('[data-action="menu"]'); await tap(".danger-soft[data-close-session]", 2000); ok("conversas: a aba fechou", !(await page.locator("#terminal-input").count()));
  });
  await step("conversas: lista e busca", async () => {
    await open(); await shot("conversas-lista"); let seen = await list(); ok("conversas: só as do projeto", /Publique o deploy/.test(seen) && /Revise o README/.test(seen) && !/Troque a cor/.test(seen), seen); ok("conversas: último pedido", /Agora confira o carrinho/.test(seen), seen);
    const t0 = Date.now(); await tap('[data-conv="everywhere"]', 100); ok("conversas: todas as pastas", await until(/Troque a cor/, 8000, list)); console.log("tempo da lista de todas:", Date.now() - t0); await shot("conversas-todas"); seen = await list();
    ok("conversas: diz que há mais", /Há mais conversas/.test(seen), seen.slice(-200)); ok("conversas: pasta apagada marcada", /pasta apagada/.test(seen));
    ok(host === "server" ? "conversas: fora de allowed_roots não aparece" : "conversas: as de outras pastas aparecem", /Conversa de fora/.test(seen) === (host === "desktop"), seen.slice(0, 400));
    const t1 = Date.now(); await page.fill("#conversation-search", "calculo FRETE"); ok("conversas: acha pelo texto", await until(/O cálculo do frete/, 9000, list)); console.log("tempo da busca no texto:", Date.now() - t1); await wait(300); await shot("conversas-busca"); ok("conversas: só ela", await page.locator(".conv-row").count() === 1);
    await page.fill("#conversation-search", "nadanadanada"); ok("conversas: nada achado", await until(/Nenhuma conversa com essas palavras/, 9000, list)); await shot("conversas-nada");
    await page.fill("#conversation-search", "versão velha"); await until(/Suba a versão/, 8000, list); await pick("Suba a versão"); ok("conversas: sem a pasta não continua", /foi apagada/.test(await text()) && !(await page.locator('[data-conv="resume"]').count()), await text()); await shot("conversas-apagada"); await tap('[data-conv="back"]'); ok("conversas: a busca fica", await page.inputValue("#conversation-search") === "versão velha");
  });
  await step("conversas: continua", async () => {
    await open(); await pick("Arrume o checkout"); await shot("conversas-detalhe"); ok("conversas: escolha de permissão só no servidor", (await page.locator('[data-conv="permissions"]').count() > 0) === (host === "server"));
    await resume(); ok("conversas: abre a aba", await page.locator("#terminal-output").count() === 1, await text()); ok("conversas: com o que já foi dito", await until(/Arrume o checkout da loja[\s\S]*Agora confira o carrinho/, 20000, term)); await wait(1200); await shot("conversas-retomada");
    const id = file.split("/").at(-1).replace(".jsonl", ""); ok("conversas: --resume com o id certo", new RegExp(`--resume ${id}`).test(procs()), procs()); ok("conversas: a aba volta com o mesmo id", await session() === first && id === first, [await session(), first, id]);
    await type("E o frete tambem"); await wait(3500); ok("conversas: segue no mesmo arquivo", /E o frete tambem/.test(fs.readFileSync(file, "utf8")) && transcripts().length === 1, transcripts());
  });
  await step("conversas: aberta", async () => {
    const before = await rows(); await open(); ok("conversas: marcada como aberta", /aberta/.test(await list()), await list()); await pick("Arrume o checkout"); await shot("conversas-ja-aberta"); await resume(); ok("conversas: vai para a mesma aba", await session() === first); ok("conversas: sem aba nova", await rows() === before);
    // The agent leaves and comes back.
    await tap(".session-row:not(:has-text('Shell'))", 1500); await type("/exit"); await wait(4000); ok("conversas: o agente saiu", !/--resume/.test(procs()), procs());
    await open(); ok("conversas: parada não é aberta", !/aberta/.test(await list()), await list()); await pick("Arrume o checkout"); await resume(); ok("conversas: o agente volta", await until(/E o frete tambem/, 20000, term)); const back = await session(); const now = await rows(); ok("conversas: na mesma aba", back === first && now === before, [back, now, before]);
  });
  await step("conversas: outros agentes", async () => {
    const id = "0a1b2c3d-2222-4222-8333-444455556666"; await open(); await pick("Publique o deploy"); if (host === "server") { await tap('[data-conv="permissions"][data-skip="1"]'); await shot("conversas-permissoes"); } await resume(); ok("conversas: codex resume", await until(new RegExp(`codex-de-teste resume ${id}${host === "server" ? " .*--full-auto" : ""}`), 8000, async () => (await term()).replace(/\n/g, ""))); await shot("conversas-codex"); const s = await session();
    await open(); await pick("Publique o deploy"); await resume(); ok("conversas: codex vai para a mesma aba", await session() === s);
    await open(); await pick("Revise o README"); await resume(); ok("conversas: diz que o agente não está instalado", await until(/não está instalado/)); await shot("conversas-recusa");
    if (host === "server") { globalThis.server.kill(); await wait(2500); globalThis.server = globalThis.startServer(); await wait(3500); const p = procs(); ok("conversas: o servidor reinicia e volta às duas", (fs.readFileSync("/tmp/codex.log", "utf8").match(new RegExp(`resume ${id}`, "g")) ?? []).length === 2 && new RegExp(`--resume ${first}`).test(p), p); await wait(6000); ok("conversas: o celular reconecta", await until(/Loja/)); }
  });
  await step("conversas: tela larga", async () => {
    const size = page.viewportSize(); await page.setViewportSize({ width: 1180, height: 780 }); await wait(900); await tap(".ds-ws-row [data-past]", 1500); await shot("conversas-larga"); ok("conversas: folha na tela larga", /Arrume o checkout/.test(await list()), await text()); await pick("Arrume o checkout"); await resume(); ok("conversas: abre na tela larga", await page.locator("#xterm-host").count() === 1); await wait(1500); await shot("conversas-larga-aba"); await page.setViewportSize(size); await wait(600);
    await tap('.term-head [data-screen]').catch(() => {}); await goHome(); await tap('.tab-bar [data-screen="settings"]'); await tap('[data-language-set="en"]', 2500); await tap('.project-row:has-text("Loja")'); await tap("[data-past]", 1500); await shot("conversas-ingles"); ok("conversas: inglês", /Past conversations/.test(await text())); await page.touchscreen.tap(20, 20); await wait(300); await tap('.tab-bar [data-screen="settings"]').catch(() => {}); if (await page.locator('[data-language-set="pt"]').count()) await tap('[data-language-set="pt"]', 2500);
    if (host === "desktop") sh(`import -window root ${OUT}/99-x-computador.png`);
  });
}

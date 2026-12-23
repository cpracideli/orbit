export async function skills({ page, step, ok, tap, until, wait, text, shot, goProject, fs, HOME, P, SECRET, SAND, host, engine, w, context }) {
  const kind = (k) => tap(`[data-kind="${k}"]`, 400);
  const open = async (name) => { await tap(`.lib-row:has(strong:text-is("${name}"))`, 900); };
  const html = () => page.content();
  const box = () => page.inputValue("#library-text");
  const read = (f) => fs.readFileSync(f, "utf8");
  if (process.env.SOCONVIDADO) return; if (process.env.OLD) { await goProject(); ok("computador antigo: sem a aba Skills", !(await page.locator('[data-project-tab="library"]').count())); return; }
  const S = `${P}/.claude/skills/revisar-pr/SKILL.md`; const U = `${HOME}/.claude/skills/traduzir/SKILL.md`;

  await step("skills lista", async () => {
    await goProject("library"); ok("skills: lista do projeto e do usuário", await until(/revisar-pr[\s\S]*Em todos os seus projetos[\s\S]*traduzir/i)); await shot("skills-lista");
    const seen = [await html()];
    for (const [k, re] of [["agent", /revisor[\s\S]*Falta o nome/], ["command", /git:?\/?commit|commit/], ["instructions", /AGENTS\.md/], ["mcp", /banco/], ["hook", /Nada aqui|Hooks/]]) { await kind(k); ok(`skills: aba ${k}`, re.test(await text()), await text()); await shot(`skills-${k}`); seen.push(await html()); }
    await kind("mcp"); await tap(".lib-row", 500); await shot("skills-mcp-aberto"); seen.push(await html()); ok("skills: MCP só para ver", !(await page.locator('[data-lib="edit"], [data-lib="delete"]').count())); await tap('[data-lib="close"]');
    await kind("skill"); if (await page.locator('.lib-row:has(strong:text-is("de-fora"))').count()) { await open("de-fora"); await shot("skills-atalho-de-fora"); seen.push(await html()); ok("skills: atalho para fora não abre", /atalho para fora/.test(await text()), await text()); await tap('[data-lib="close"]'); } else ok("skills: atalho para fora aparece", false);
    ok("skills: nenhum segredo na tela", !seen.some((page) => page.includes(SECRET)));
    await page.fill("#library-search", "codex"); await wait(300); ok("skills: busca", !/revisar-pr/.test(await text()) && /migracao/.test(await text()), await text()); await page.fill("#library-search", ""); await wait(300); ok("skills: limpar a busca", /revisar-pr/.test(await text()));
  });
  await step("skills editar", async () => {
    await open("revisar-pr"); ok("skills: abre o texto", await until(/campo-novo/)); await shot("skills-aberta"); await tap('[data-lib="file"]', 900); ok("skills: abre outro arquivo", await until(/print\("lista"\)/)); await tap('[data-lib="item"]', 900); await until(/campo-novo/);
    await tap('[data-lib="edit"]'); await shot("skills-editar"); const old = await box(); await page.fill("#library-text", `${old}\nDo celular.\n`); await tap('[data-lib="edit-cancel"]'); ok("skills: pergunta antes de descartar", /Descartar o que você mudou/.test(await text())); await shot("skills-descartar"); await tap('[data-lib="edit-keep"]'); ok("skills: o texto fica", (await box()).endsWith("Do celular.\n"));
    await tap("#library-edit-form [type=submit]", 1500); ok("skills: salva", read(S) === `${old}\nDo celular.\n`, read(S)); ok("skills: mostra o salvo", /Do celular\./.test(await text())); await shot("skills-salva");
    await tap('[data-lib="edit"]'); const mine = await box(); w(S, read(S) + "Do computador.\n"); await page.fill("#library-text", `${mine}Meu texto.\n`); await tap("#library-edit-form [type=submit]", 1500); ok("skills: não grava por cima", /mudou no computador/.test(await text()) && !/Meu texto/.test(read(S)), await text()); ok("skills: não perde o texto", (await box()).includes("Meu texto")); await shot("skills-mudou"); await tap('[data-lib="reload"]', 1200); ok("skills: abre o atual", await until(/Do computador/)); await tap('[data-lib="close"]');
    await open("traduzir"); await tap('[data-lib="edit"]'); await page.fill("#library-text", (await box()).replace("Corpo de", "Texto de")); await tap("#library-edit-form [type=submit]", 1500); const raw = read(U); ok("skills: mantém o fim de linha do Windows", /Texto de traduzir\.\r\n/.test(raw) && !/[^\r]\n/.test(raw), JSON.stringify(raw)); await tap('[data-lib="close"]');
  });
  await step("skills criar e apagar", async () => {
    await tap('[data-lib="new"]'); await shot("skills-nova"); await page.fill("#library-name", "revisar pr"); await page.fill("#library-description", "Repetida"); await tap("#library-form [type=submit]", 1200); ok("skills: nome repetido", /Já existe/.test(await text()) && !/Repetida/.test(read(S)), await text()); await shot("skills-repetida");
    await page.fill("#library-name", "Publicar Loja"); await tap("#library-form [type=submit]", 2000); const N = `${P}/.claude/skills/publicar-loja`; ok("skills: cria", fs.existsSync(`${N}/SKILL.md`), await text()); ok("skills: abre a criada", await until(/publicar-loja/)); await shot("skills-criada");
    await tap('[data-lib="delete"]', 900); await shot("skills-apagar"); ok("skills: nada sai antes do sim", fs.existsSync(N)); await tap('[data-lib="delete-now"]', 2000); ok("skills: apaga para a lixeira", !fs.existsSync(N) && (fs.existsSync(`${HOME}/.local/share/Trash/files/publicar-loja`) || fs.existsSync(`${P}/.Trash-${process.getuid()}/files/publicar-loja`)), [await text(), fs.existsSync(N)]); await shot("skills-apagada");
    await open("changelog"); await tap('[data-lib="delete"]', 900); await shot("skills-apagar-atalho"); await tap('[data-lib="delete-now"]', 2000); ok("skills: do atalho sai só o atalho", !fs.existsSync(`${HOME}/.agents/skills/changelog`) && fs.existsSync(`${HOME}/guardadas/changelog/SKILL.md`), await text());
    await kind("agent"); await tap('[data-lib="new"]'); await tap('[data-scope="user"]'); const codex = page.locator('.lib-places [data-place]:has-text("Codex")'); if (await codex.count()) await codex.first().tap(); await page.fill("#library-name", "ajudante"); await page.fill("#library-description", "Ajuda"); await shot("skills-novo-agente"); await tap("#library-form [type=submit]", 1500); ok("skills: cria agente do Codex no usuário", (fs.existsSync(`${HOME}/.codex/agents/ajudante.toml`) || SAND), await text()); await tap('[data-lib="close"]');
    await kind("skill");
  });
  if (engine === "chromium") await step("teclado do Android", async () => {
    const cdp = await context.newCDPSession(page); await page.locator("#library-search").tap(); await page.evaluate(() => { window.campo = document.querySelector("#library-search"); });
    for (const part of ["r", "rev", "revi"]) { await cdp.send("Input.imeSetComposition", { text: part, selectionStart: part.length, selectionEnd: part.length }); await wait(150); }
    ok("teclado: busca enquanto compõe a palavra", await page.evaluate(() => window.campo.isConnected && window.campo.value) === "revi" && !/migracao/.test(await text()), await text()); await cdp.send("Input.insertText", { text: "revisar" }); await wait(300); ok("teclado: palavra inteira", await page.inputValue("#library-search") === "revisar", await page.inputValue("#library-search")); await page.fill("#library-search", ""); await wait(300);
    // The screen is drawn again for a list that changed, in the middle of a word.
    await open("revisar-pr"); await tap('[data-lib="edit"]'); await page.locator("#library-text").tap(); await page.evaluate(() => { window.campo = document.querySelector("#library-text"); }); await cdp.send("Input.imeSetComposition", { text: "pala", selectionStart: 4, selectionEnd: 4 }); await wait(3500); ok("teclado: a tela não troca o campo no meio da palavra", await page.evaluate(() => window.campo.isConnected)); await cdp.send("Input.insertText", { text: "palavra" }); await wait(400); ok("teclado: a palavra entra uma vez", ((await page.inputValue("#library-text")).match(/pala/g) ?? []).length === 1, await page.inputValue("#library-text")); await tap('[data-lib="edit-cancel"]'); await tap('[data-lib="edit-drop"]'); await tap('[data-lib="close"]');
  });
  if (globalThis.guest) ok("skills: convidado não vê a aba", !(await globalThis.guest.locator('[data-project-tab="library"]').count()));
}

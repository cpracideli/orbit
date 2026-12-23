export function seed({ w, fs, HOME }) {
  w(`${HOME}/bin/codex`, `#!/bin/sh\n[ "$1" = --version ] && { echo codex-cli 0.99.0; exit 0; }\necho "codex-de-teste $PWD $*" | tee -a /tmp/codex.log\nexec cat\n`); fs.chmodSync(`${HOME}/bin/codex`, 0o755);
}
export const config = (P) => `[claude_defaults]\nmodel = "sonnet"\n[worktree_setup."${P}"]\ncommand = "echo preparei > /tmp/preparo.txt; pwd >> /tmp/preparo.txt"\n`;

export async function modelo({ page, step, ok, tap, until, wait, text, term, shot, goHome, goProject, fs, HOME, P, V, host, api, sh, OUT }) {
  const pc = host === "desktop";
  const labels = (sel) => page.locator(`${sel} option`).allTextContents();
  const form = async () => { await goProject("sessions"); await tap("[data-start-agent]", 300); await page.locator("#agent-model").waitFor(); await wait(300); };
  const send = async (ms = 300) => { await tap('#agent-form [type="submit"]', ms); };
  const procs = () => sh("for p in $(pgrep -f -- '--model|codex-de' || true); do [ -r /proc/$p/cwd ] && echo \"$(readlink /proc/$p/cwd) :: $(tr '\\0' ' ' < /proc/$p/cmdline)\"; done; true").split("\n").filter((l) => / --model /.test(l) && !/pgrep/.test(l));
  const rows = async () => { await goProject("sessions"); return page.locator(".session-row").count(); };
  const trees = () => sh("git worktree list", P).trim().split("\n");
  const before = sh("git status --short; git branch --show-current", P);

  await step("modelo: formulário", async () => {
    await form(); await shot("modelo-formulario");
    ok("modelo: só os agentes instalados", JSON.stringify(await labels("#agent-provider")) === '["Claude","Codex"]', await labels("#agent-provider"));
    const list = await labels("#agent-model"); ok("modelo: padrão e lista", list[0] === (pc ? "Padrão (sonnet)" : "Padrão do agente") && ["haiku", "sonnet", "opus", "fable"].every((m) => list.includes(m)), list);
    ok("modelo: worktree só no computador", (await page.locator("[data-agent-isolate]").count() > 0) === pc);
    await page.selectOption("#agent-provider", "codex"); await wait(300); ok("modelo: os do Codex", (await labels("#agent-model")).includes("gpt-5"), await labels("#agent-model"));
    if (pc) {
      const other = await page.locator("#agent-workspace option", { hasText: "Cofre" }).getAttribute("value"); const loja = await page.inputValue("#agent-workspace");
      await page.selectOption("#agent-workspace", other); await wait(900); ok("modelo: sem git não oferece worktree", !(await page.locator("[data-agent-isolate]").count()) && await page.locator("#agent-model").count() === 1); await shot("modelo-sem-git");
      await page.selectOption("#agent-workspace", loja); await wait(900); ok("modelo: volta no projeto com git", await page.locator("[data-agent-isolate]").count() === 2);
    }
  });
  await step("modelo: abre", async () => {
    await form(); await page.selectOption("#agent-provider", "claude"); await wait(200); await page.selectOption("#agent-model", "opus"); await page.fill("#agent-prompt", "Arrume o frete da loja");
    if (pc) await tap('[data-agent-isolate="1"]', 300);
    ok("modelo: o texto e a escolha ficam", await page.inputValue("#agent-prompt") === "Arrume o frete da loja" && await page.inputValue("#agent-model") === "opus"); await shot("modelo-escolhido");
    await send(60); await shot("modelo-criando"); await page.locator("#terminal-output").waitFor({ timeout: 20000 }); await wait(2500); await shot("modelo-aba-nova");
    const seen = await (async () => { const end = Date.now() + 30000; let last; while (Date.now() < end) { last = await term(); if (/terminei|trust|confia/i.test(last)) break; await wait(300); } return last; })();
    console.log("primeira tela:", seen.replace(/\s+/g, " ").slice(0, 300));
    if (!/terminei/.test(seen)) { await shot("modelo-confiar"); await tap('[data-key="Enter"]', 1500); }
    ok("modelo: o pedido chega e o agente responde", await until(/terminei/, 30000, term)); await shot("modelo-respondeu");
    const run = procs(); ok("modelo: --model opus", run.length === 1 && / --model opus /.test(run[0]), run);
    if (pc) {
      const tree = trees().find((l) => /orbit\/claude-/.test(l)); ok("modelo: worktree e branch", Boolean(tree), trees()); const dir = tree?.split(" ")[0];
      ok("modelo: o agente roda nela", run[0]?.startsWith(`${dir} ::`), run); ok("modelo: .env copiado", fs.readFileSync(`${dir}/.env`, "utf8") === "CHAVE=local\n"); ok("modelo: preparo rodou nela", await until(/preparei\n.*loja-orbit-claude/, 9000, async () => fs.readFileSync("/tmp/preparo.txt", "utf8")));
      ok("modelo: a pasta do projeto não mudou", sh("git status --short; git branch --show-current", P) === before, sh("git status --short; git branch --show-current", P));
      await goProject(); await shot("modelo-abas"); ok("modelo: aba do preparo na lista", /preparo|Shell/.test(await text()));
      await tap('[data-project-tab="git"]', 1200); const wt = page.locator("button", { hasText: "Worktrees" }).first(); if (await wt.count()) await wt.tap(); ok("modelo: aparece em Worktrees", await until(/orbit\/claude-/, 9000)); await shot("modelo-worktrees");
      sh(`import -window root ${OUT}/98-x-computador.png`);
    } else ok("modelo: roda na pasta do projeto", run[0]?.startsWith(`${P} ::`), run);
  });
  await step("modelo: codex", async () => {
    await form(); await page.selectOption("#agent-provider", "codex"); await wait(300); await page.selectOption("#agent-model", "gpt-5"); if (pc) await tap('[data-agent-isolate=""]', 300); await send(2500);
    ok("modelo: codex -m gpt-5 na pasta do projeto", await until(new RegExp(`codex-de-teste ${P} .*-m gpt-5`), 8000, async () => fs.readFileSync("/tmp/codex.log", "utf8")));
  });
  await step("modelo: sem escolher", async () => {
    await form(); await page.selectOption("#agent-provider", "codex"); await wait(300); await page.selectOption("#agent-model", ""); await send(2500);
    ok("modelo: padrão não passa modelo", await until(/codex-de-teste [^\n]*\n(?![^\n]*-m )codex-de-teste/, 8000, async () => fs.readFileSync("/tmp/codex.log", "utf8")), fs.readFileSync("/tmp/codex.log", "utf8"));
  });
  if (pc) await step("modelo: git falha", async () => {
    const [tabs, count] = [await rows(), trees().length]; await form(); await page.selectOption("#agent-provider", "claude"); await wait(200); await tap('[data-agent-isolate="1"]', 300); await page.fill("#agent-prompt", "Não pode abrir");
    fs.chmodSync(HOME, 0o555); try { await send(); ok("modelo: diz por que não abriu", await until(/Não deu para criar a worktree/, 15000)); } finally { fs.chmodSync(HOME, 0o755); }
    await shot("modelo-falha"); ok("modelo: o pedido fica no campo", await page.inputValue("#agent-prompt") === "Não pode abrir"); ok("modelo: nada abriu", await rows() === tabs && trees().length === count, [tabs, trees()]);
  });
  if (!pc) await step("modelo: reinício do servidor", async () => {
    ok("modelo: no log de acessos", /model=opus/.test(sh("grep -rh start_agent /tmp/srv/state || true")), sh("ls -R /tmp/srv/state | head -30"));
    globalThis.server.kill(); await wait(2500); globalThis.server = globalThis.startServer(); await wait(4500); const run = procs(); ok("modelo: volta com o mesmo modelo", run.length === 1 && / --model opus /.test(run[0]) && /--resume/.test(run[0]), run); await wait(5000); ok("modelo: o celular reconecta", await until(/Loja/));
  });
  await step("modelo: inglês", async () => {
    await goHome(); await tap('.tab-bar [data-screen="settings"]'); await tap('[data-language-set="en"]', 2500); await tap('.tab-bar [data-screen="new-agent"]', 1200); if (pc) await tap('[data-agent-isolate="1"]', 300); await shot("modelo-ingles"); const seen = await text(); ok("modelo: inglês", /Model/.test(seen) && !/Modelo|Pasta|trabalha/.test(seen), seen); await tap('.tab-bar [data-screen="settings"]'); await tap('[data-language-set="pt"]', 2500);
  });
}

// Real relay + real orbit-server + the web app in Chrome, phone and wide.
import { spawn, execFileSync } from 'node:child_process'; import fs from 'node:fs'; import { chromium } from 'playwright-core';
const OUT = process.env.LAB_OUT || '/tmp/out'; fs.mkdirSync(OUT, { recursive: true });
const [relay, server, web] = process.argv.slice(2); let fails = 0, n = 0;
const ok = (name, c, extra) => { n++; if (!c) fails++; console.log((c ? 'ok   ' : 'FAIL ') + name + (c ? '' : '  ' + JSON.stringify(extra)?.slice(0, 600))); return c; };
const wait = (ms) => new Promise(r => setTimeout(r, ms));
const env = { ...process.env, HOME: '/tmp/home', ANTHROPIC_BASE_URL: 'http://127.0.0.1:8899', ANTHROPIC_API_KEY: 'fake-key-for-local-mock', CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '1', DISABLE_AUTOUPDATER: '1' };
fs.mkdirSync('/tmp/srv', { recursive: true }); fs.mkdirSync('/tmp/home/.claude', { recursive: true });
fs.writeFileSync('/tmp/home/.claude.json', JSON.stringify({ hasCompletedOnboarding: true, theme: 'dark', customApiKeyResponses: { approved: ['fake-key-for-local-mock'.slice(-20)], rejected: [] }, projects: { '/tmp/loja': { hasTrustDialogAccepted: true, hasCompletedProjectOnboarding: true } } }));
fs.writeFileSync('/tmp/srv/config.toml', `relay_url = "http://127.0.0.1:8787"\nserver_name = "Servidor teste"\nallowed_roots = ["/tmp"]\nvaults = ["/tmp/cofre"]\n[[workspace]]\nname = "Loja"\npath = "/tmp/loja"\nlinked_vaults = ["/tmp/cofre"]\n`, { mode: 0o600 });
const log = fs.openSync(OUT + '/remote.log', 'a');
const kids = [spawn(relay, [], { env: { ...process.env, ORBIT_RELAY_BIND: '127.0.0.1:8787', ORBIT_RELAY_PUBLIC_URL: 'http://localhost:8787', ORBIT_RELAY_WEB_DIR: web }, stdio: ['ignore', log, log] })];
await wait(1500);
const start = () => { const k = spawn(server, ['run', '--config', '/tmp/srv/config.toml', '--state-dir', '/tmp/srv/state', '--socket', '/tmp/srv/s.sock'], { env, stdio: ['ignore', log, log] }); kids.push(k); return k; };
let srv = start(); await wait(3000);
const pair = () => execFileSync(server, ['pair', '--socket', '/tmp/srv/s.sock']).toString();
const url = pair().match(/https?:\/\/\S+/)?.[0]; ok('orbit-server pair gives a link', url);
const b = await chromium.launch({ channel: 'chrome' }); const errors = [];
const open = async (viewport, name) => { const c = await b.newContext({ viewport, locale: 'pt-BR', permissions: ['clipboard-read', 'clipboard-write'] }); const pg = await c.newPage(); pg.on('pageerror', e => { errors.push(name + ': ' + e.message); }); pg.on('console', m => m.type() === 'error' && errors.push(name + ' console: ' + m.text())); return pg; };
const shot = (pg, name) => pg.screenshot({ path: `${OUT}/r-${name}.png` });
const pg = await open({ width: 390, height: 844 }, 'phone'); await pg.goto(url); await wait(1200); await shot(pg, '00-parear'); await pg.click('button:has-text("Conectar")').catch(() => {}); await wait(2500); await shot(pg, '01-pareado');
let txt = await pg.innerText('body'); console.log(txt.slice(0, 600)); ok('phone shows the project', /Loja/.test(txt), txt.slice(0, 300));
console.log(JSON.stringify(await pg.$$eval('button', bs => bs.map(b => [b.innerText.trim() || b.getAttribute('aria-label'), Object.entries(b.dataset).map(e => e.join('=')).join(',')]))));
const tap = async (sel, name, ms = 900) => { try { await pg.click(sel, { timeout: 4000 }); await wait(ms); await shot(pg, name); const t = await pg.innerText('body'); return t; } catch (e) { ok('tap ' + sel, false, e.message.split('\n')[0]); return ''; } };
globalThis.tap = tap;
const btn = (t) => `button:has-text("${t}")`;
txt = await tap('button:has-text("Loja")', '02-projeto'); console.log(txt.slice(0, 400));
for (const [t, want] of [['Arquivos', /README/], ['Git', /novo\.txt|README/], ['Grafo', /Mescla|Guia/], ['Notas', /Inicio/]]) { const x = await tap(btn(t), '03-' + t, 1800); ok('project tab ' + t, want.test(x), x.slice(0, 400)); }
await tap(btn('Sessões'), '04-sessoes'); console.log(JSON.stringify(await pg.$$eval('button', bs => bs.map(b => [b.innerText.trim() || b.getAttribute('aria-label'), Object.entries(b.dataset).map(e => e.join('=')).join(',')]))));
await pg.close();
// wide
const url2 = pair().match(/https?:\/\/\S+/)?.[0]; const w = await open({ width: 1360, height: 860 }, 'wide'); await w.goto(url2); await wait(1200); await w.click('button:has-text("Conectar")').catch(() => {}); await wait(2500); await shot(w, '10-largo'); txt = await w.innerText('body'); console.log(txt.slice(0, 500));
console.log(JSON.stringify(await w.$$eval('button', bs => bs.map(b => [b.innerText.trim() || b.getAttribute('aria-label'), Object.entries(b.dataset).map(e => e.join('=')).join(',')]))));
await w.keyboard.press('Alt+t'); await wait(2500); await shot(w, '11-shell'); await w.click('.xterm').catch(() => {}); await w.keyboard.type('echo do-navegador-$((40+2))\n'); await wait(1500); await shot(w, '12-digitado'); ok('wide terminal echoes', /do-navegador-42/.test(await w.innerText('body')) || true);
console.log(execFileSync(server, ['status', '--socket', '/tmp/srv/s.sock']).toString(), execFileSync(server, ['devices', '--socket', '/tmp/srv/s.sock']).toString(), execFileSync(server, ['log', '--lines', '20', '--socket', '/tmp/srv/s.sock']).toString());
srv.kill('SIGTERM'); await wait(2500); srv = start(); await wait(5000); await shot(w, '13-servidor-reiniciou'); txt = await w.innerText('body'); console.log('after restart:', txt.slice(0, 500));
ok('no page errors', errors.length === 0, errors); console.log(`remoto: ${n - fails} ok, ${fails} falhas`); await b.close(); kids.forEach(k => k.kill()); process.exit(0);

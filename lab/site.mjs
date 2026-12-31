import { chromium } from "playwright"; const O = "/tmp/out/", U = "http://localhost:8080/"; const b = await chromium.launch({ channel: "chrome" }); const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const page = async (w, h, o = {}) => { const c = await b.newContext({ viewport: { width: w, height: h }, colorScheme: "dark", ...o }); const p = await c.newPage(); p.on("console", (m) => m.type() === "error" && console.log("console", p.url(), m.text())); p.on("pageerror", (e) => console.log("pageerror", e.message)); p.on("response", (r) => r.status() >= 400 && console.log("HTTP", r.status(), r.url())); return p; };
const go = async (p, u) => { await p.goto(U + u, { waitUntil: "load" }); await p.evaluate(() => document.fonts.ready); await wait(900); };
{ const p = await page(1200, 630); await p.goto(U + "og.html"); await p.evaluate(() => document.fonts.ready); await wait(500); await p.screenshot({ path: O + "og.png" }); }
{ const p = await page(1000, 900); await go(p, "_readme.html"); await p.screenshot({ path: O + "readme.png", fullPage: true }); }
for (const [n, w, h] of [["desk", 1440, 900], ["mob", 390, 844]]) {
  const p = await page(w, h, { reducedMotion: "reduce" });
  for (const f of ["index", "benchmarks", "download", "sponsor"]) { await go(p, `site/${f}.html`);
    await p.evaluate(async () => { for (let y = 0; y < document.body.scrollHeight; y += 500) { scrollTo(0, y); await new Promise((r) => setTimeout(r, 40)); } scrollTo(0, 0); }); await wait(300);
    console.log(n, f, await p.evaluate(() => [document.documentElement.scrollWidth, innerWidth, document.body.scrollHeight, [...document.images].filter((i) => i.complete && !i.naturalWidth).map((i) => i.src).join()].join(" ")));
    await p.screenshot({ path: `${O}${n}-${f}.png`, fullPage: true });
    if (f === "index") { const t = p.locator('[role="tab"]'); console.log("tabs", await t.allInnerTexts()); for (let i = 0; i < await t.count(); i++) if (await t.nth(i).isVisible()) { await t.nth(i).scrollIntoViewIfNeeded(); await t.nth(i).click(); await wait(700); await p.screenshot({ path: `${O}${n}-tab${i}.png` }); } }
  } }
{ const p = await page(1440, 900); await go(p, "site/index.html"); await wait(2500); await p.screenshot({ path: O + "live-top.png" }); const H = await p.evaluate(() => document.body.scrollHeight); for (let i = 1; i < 9; i++) { await p.mouse.wheel(0, H / 9); await wait(1300); await p.screenshot({ path: `${O}live-${i}.jpg`, type: "jpeg", quality: 80 }); } }
const links = new Set(); { const p = await page(1200, 800); for (const f of ["index", "benchmarks", "download", "sponsor"]) { await go(p, `site/${f}.html`); for (const l of await p.evaluate(() => [...document.links].map((a) => a.href))) links.add(l); } console.log([...links].join("\n")); }
await b.close();

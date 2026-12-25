// Orbit: página do produto. Sem build e sem dependências.
(() => {
  "use strict";
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const calm = matchMedia("(prefers-reduced-motion: reduce)");
  const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
  const mix = (a, b, t) => a + (b - a) * t;

  /* ---------- órbitas ----------
     Círculos em 3D projetados na tela. A posição vem só do scroll (com uma
     suavização curta), então nada se mexe enquanto a pessoa lê. */
  const TAU = Math.PI * 2;
  const point = (r, a, tilt, roll) => {
    const x = r * Math.cos(a), y = r * Math.sin(a) * Math.sin(tilt), z = Math.sin(a);
    const c = Math.cos(roll), s = Math.sin(roll);
    return { x: x * c - y * s, y: x * s + y * c, z };
  };
  const rgb = (c, a = 1) => `rgb(${c[0] | 0} ${c[1] | 0} ${c[2] | 0} / ${a})`;

  // Uma esfera com lado de dia e lado de noite. A luz vem de cima, à esquerda.
  const ball = (g, x, y, r, light, dark) => {
    g.fillStyle = rgb(light);
    g.beginPath(); g.arc(x, y, r, 0, TAU); g.fill();
    g.save();
    g.translate(x, y); g.rotate(Math.PI * .25);
    g.fillStyle = rgb(dark);
    g.beginPath(); g.arc(0, 0, r + .25, -Math.PI / 2, Math.PI / 2);
    g.ellipse(0, 0, r * .38, r + .25, 0, Math.PI / 2, -Math.PI / 2, false);
    g.fill(); g.restore();
  };
  const arc = (g, cx, cy, r, tilt, roll, from, to) => {
    g.beginPath();
    g.ellipse(cx, cy, r, Math.max(.01, r * Math.sin(tilt)), roll, from, to);
    g.stroke();
  };

  const scenes = [];
  class Scene {
    constructor(canvas, host) {
      this.canvas = canvas; this.host = host; this.g = canvas.getContext("2d");
      this.now = null; this.seen = false; this.size();
      new ResizeObserver(() => { this.size(); this.dirty = true; wake(); }).observe(canvas);
      new IntersectionObserver(([e]) => { this.seen = e.isIntersecting; this.dirty = true; if (this.seen) wake(); }, { rootMargin: "80px" }).observe(canvas);
      scenes.push(this);
    }
    size() {
      const b = this.canvas.getBoundingClientRect();
      const d = Math.min(devicePixelRatio || 1, b.width > 1000 ? 1.75 : 2);
      this.w = b.width; this.h = b.height;
      const W = Math.round(b.width * d), H = Math.round(b.height * d);
      if (this.canvas.width !== W || this.canvas.height !== H) { this.canvas.width = W; this.canvas.height = H; }
      this.g.setTransform(d, 0, 0, d, 0, 0);
      this.layout?.();
    }
    frame() { // devolve true enquanto ainda há movimento a suavizar
      if (!this.seen || !this.w) return false;
      const goal = this.goal();
      if (!this.now || calm.matches) this.now = goal.slice();
      let moving = false;
      this.now = this.now.map((v, i) => {
        const d = goal[i] - v;
        if (Math.abs(d) < .0006) return goal[i];
        moving = true; return v + d * .14;
      });
      if (moving || this.dirty) { this.dirty = false; this.draw(this.now); }
      return moving;
    }
  }

  let raf = 0;
  const loop = () => { raf = 0; let on = false; for (const s of scenes) on = s.frame() || on; if (on) wake(); };
  const wake = () => { raf ||= requestAnimationFrame(loop); };
  addEventListener("scroll", wake, { passive: true });
  calm.addEventListener("change", () => { scenes.forEach((s) => { s.dirty = true; }); wake(); });

  const INK = [10, 12, 18], WHITE = [255, 255, 255], SKY = [143, 163, 255];
  const RUN = [74, 98, 240], WAIT = [226, 146, 0], DONE = [21, 146, 90];

  /* Abertura: os quatro agentes em volta da janela, passando por trás e pela frente. */
  class Hero extends Scene {
    layout() {
      const c = this.canvas.getBoundingClientRect(), f = $("[data-hero-window] .clip-frame").getBoundingClientRect();
      this.box = { x: f.left - c.left, y: f.top - c.top, w: f.width, h: f.height };
      this.start ??= performance.now();
    }
    goal() {
      const r = this.canvas.getBoundingClientRect();
      const p = clamp(-r.top / Math.max(1, r.height));
      return [calm.matches ? .25 : p * 1.9, calm.matches ? .3 : p];
    }
    draw([turn, p]) {
      const g = this.g, b = this.box, small = this.w < 760;
      g.clearRect(0, 0, this.w, this.h);
      const cx = b.x + b.w / 2, cy = b.y + b.h * (small ? .45 : .44);
      const tilt = mix(.2, .5, p), roll = mix(-.2, -.1, p);
      const base = b.w / 2;
      const rings = small ? [1.12, 1.3, 1.5, 1.72] : [1.05, 1.16, 1.29, 1.44];
      const ang = [3.62, 5.3, 2.75, .34], speed = [1.35, 1.1, .9, .74];
      const names = ["Claude Code", "Codex", "Gemini", "Antigravity"];
      const half = (front) => {
        rings.forEach((k, i) => {
          const r = base * k;
          g.lineWidth = 1.5; g.strokeStyle = rgb(WHITE, front ? .92 : .8);
          arc(g, cx, cy, r, tilt, roll, front ? 0 : Math.PI, front ? Math.PI : TAU);
          const a = ang[i] + turn * speed[i], q = point(r, a, tilt, roll);
          if ((q.z >= 0) !== front) return;
          const size = (small ? 7 : 11) * mix(.82, 1.18, (q.z + 1) / 2);
          const x = cx + q.x, y = cy + q.y;
          ball(g, x, y, size, WHITE, INK);
          const over = x > b.x - 130 && x < b.x + b.w + 10 && y > b.y - 14 && y < b.y + b.h;
          if (!small && !over && x < this.w - 130 && x > 20) {
            g.font = "600 15px Archivo, sans-serif"; g.fillStyle = rgb(INK);
            g.fillText(names[i], x + size + 8, y + 5);
          }
        });
      };
      // nada é desenhado por cima da janela do app
      g.save(); g.beginPath(); g.rect(0, 0, this.w, this.h); g.roundRect(b.x, b.y, b.w, b.h, 12); g.clip("evenodd");
      half(false); half(true); g.restore();
    }
  }

  /* Agentes: o mesmo sistema visto de cima. As cores são os estados do app. */
  class Agents extends Scene {
    layout() { this.steps ??= $$("[data-step]", this.host); }
    goal() {
      const vh = innerHeight, small = this.w && innerWidth < 760;
      const line = vh * (small ? .74 : .55);
      const tops = this.steps.map((s) => s.getBoundingClientRect());
      let step = 0;
      tops.forEach((t, i) => { if (t.top + t.height * .55 < line + 60) step = i; });
      const first = tops[0].top, last = tops[2].bottom;
      const p = clamp((line - first) / (last - first), -.6, 1.3);
      const open = clamp((vh * 1.15 - first) / (vh * .75));
      return calm.matches ? [.4, 1, step === 0 ? 1 : 0, step === 1 ? 1 : 0, step === 2 ? 1 : 0]
        : [p, open, +(step === 0), +(step === 1), +(step === 2)];
    }
    draw([p, open, s0, s1, s2]) {
      const g = this.g, w = this.w, h = this.h, small = innerWidth < 760;
      g.clearRect(0, 0, w, h);
      const cx = w / 2, cy = h / 2, R = Math.min(w * (small ? .4 : .46), h * (small ? .39 : .46));
      const tilt = mix(.28, 1.32, open), roll = mix(-.42, -.18, open);
      const names = ["Claude Code", "Codex", "Gemini", "Antigravity"];
      const ks = [.46, .64, .82, 1], ang = [5.5, 2.5, 4.3, .75], sp = [1.5, 1.1, .85, .66];
      const blend = (a, b, c) => [0, 1, 2].map((i) => a[i] * s0 + b[i] * s1 + c[i] * s2);
      const cols = [blend(RUN, WAIT, DONE), blend(RUN, RUN, RUN), blend(RUN, DONE, DONE), blend(RUN, RUN, WAIT)];
      const planet = R * .2;
      const rings = (front) => ks.forEach((k, i) => {
        const r = R * k;
        g.lineWidth = i ? 1.5 : 1.5 + s1 * 1.2 + s2 * .6;
        g.strokeStyle = i ? "rgb(10 12 18 / .22)" : rgb(blend(INK, WAIT, DONE), .22 + .6 * (s1 + s2));
        arc(g, cx, cy, r, tilt, roll, front ? 0 : Math.PI, front ? Math.PI : TAU);
      });
      const labels = [];
      const balls = (front) => ks.forEach((k, i) => {
        const q = point(R * k, ang[i] + p * sp[i], tilt, roll);
        if ((q.z >= 0) !== front) return;
        const x = cx + q.x, y = cy + q.y, focus = i === 0 ? s1 : i === 3 ? s2 * .0 : 0;
        const r = R * .05 * mix(.92, 1.1, (q.z + 1) / 2) * (1 + focus * .35);
        if (focus > .01) { g.fillStyle = rgb(WAIT, .2 * focus); g.beginPath(); g.arc(x, y, r * 2.1, 0, TAU); g.fill(); }
        ball(g, x, y, r, cols[i], cols[i].map((c) => c * .42));
        labels.push([names[i], x, y + r * (1 + focus * .9) + (small ? 17 : 22)]);
      });
      rings(false); balls(false);
      ball(g, cx, cy, planet, WHITE, INK);
      rings(true); balls(true);
      g.font = `600 ${small ? 13 : 16}px Archivo, sans-serif`; g.textAlign = "center"; g.lineJoin = "round"; g.lineWidth = 4; g.strokeStyle = "#f0f2f8";
      for (const [name, x, y] of labels) {
        const tw = g.measureText(name).width / 2, lx = clamp(x, tw + 6, w - tw - 6);
        g.strokeText(name, lx, y); g.fillStyle = rgb(INK); g.fillText(name, lx, y);
      }
      g.textAlign = "start";
    }
  }

  const heroCanvas = $(".hero-orbit"), agentsCanvas = $(".agents-stage canvas");
  if (heroCanvas) new Hero(heroCanvas, $("[data-hero]"));
  if (agentsCanvas) new Agents(agentsCanvas, $("[data-agents]"));
  document.fonts?.ready.then(() => { scenes.forEach((s) => { s.size(); s.dirty = true; }); wake(); });

  /* ---------- clipes ----------
     Só baixam perto da tela, só tocam visíveis. Com movimento reduzido fica o
     quadro parado, e o botão toca se a pessoa quiser. */
  const clips = $$("[data-clip]").map((el) => {
    const video = $("video", el), button = $(".clip-toggle", el), name = el.dataset.clip;
    const clip = { el, video, held: calm.matches, seen: false };
    const label = () => {
      const paused = clip.held;
      el.classList.toggle("is-paused", paused);
      button.setAttribute("aria-label", `${paused ? "Play" : "Pause"} video: ${name}`);
    };
    clip.sync = () => {
      if (clip.seen && !clip.held && !document.hidden) {
        if (!video.src) { video.src = video.dataset.src; }
        video.play().catch((e) => { if (e.name === "NotAllowedError") { clip.held = true; label(); } });
      } else video.pause();
      label();
    };
    video.muted = true;
    video.addEventListener("playing", () => el.classList.add("is-live"));
    button.addEventListener("click", () => { clip.held = !clip.held; clip.sync(); });
    new IntersectionObserver(([e]) => { clip.seen = e.intersectionRatio >= .3; clip.sync(); }, { threshold: [0, .3, .6] }).observe($(".clip-frame", el));
    label();
    return clip;
  });
  document.addEventListener("visibilitychange", () => clips.forEach((c) => c.sync()));
  calm.addEventListener("change", () => clips.forEach((c) => { c.held = calm.matches; c.sync(); }));

  /* O amanhecer toca uma vez, quando a seção chega, e para no último quadro. */
  const dawn = $("[data-dawn]");
  if (dawn && !calm.matches) {
    const v = $("video", dawn); v.muted = true;
    v.addEventListener("playing", () => dawn.classList.add("is-live"), { once: true });
    new IntersectionObserver(([e], o) => { if (e.isIntersecting) { v.src = v.dataset.src; v.preload = "auto"; v.load(); o.disconnect(); } }, { rootMargin: "700px" }).observe(dawn);
    new IntersectionObserver(([e], o) => { if (e.intersectionRatio >= .35) { v.play().catch(() => {}); o.disconnect(); } }, { threshold: [.35] }).observe(dawn);
  }

  /* ---------- abas ---------- */
  $$("[data-tabs]").forEach((root) => {
    const tabs = $$("[role=tab]", root), panels = tabs.map((t) => document.getElementById(t.getAttribute("aria-controls")));
    const pick = (i, focus) => {
      tabs.forEach((t, k) => { t.setAttribute("aria-selected", k === i); t.tabIndex = k === i ? 0 : -1; panels[k].hidden = k !== i; });
      if (focus) { tabs[i].focus(); }
      const list = tabs[i].parentElement;
      list.scrollTo?.({ left: tabs[i].offsetLeft - list.offsetWidth / 2 + tabs[i].offsetWidth / 2, behavior: calm.matches ? "auto" : "smooth" });
    };
    tabs.forEach((t, i) => {
      t.addEventListener("click", () => pick(i));
      t.addEventListener("keydown", (e) => {
        const to = { ArrowRight: (i + 1) % tabs.length, ArrowLeft: (i + tabs.length - 1) % tabs.length, Home: 0, End: tabs.length - 1 }[e.key];
        if (to !== undefined) { e.preventDefault(); pick(to, true); }
      });
    });
    tabs.forEach((t, k) => { panels[k].hidden = k !== 0; });
  });

  /* ---------- links internos ----------
     Funcionam também quando a página é servida com <base> (a prévia). */
  const go = (hash) => {
    const el = document.getElementById(hash.slice(1)); if (!el) return;
    el.scrollIntoView({ behavior: calm.matches ? "auto" : "smooth" });
    if (!el.hasAttribute("tabindex")) el.tabIndex = -1;
    el.focus({ preventScroll: true });
    try { history.replaceState(null, "", location.pathname + location.search + hash); } catch { /* sem histórico */ }
  };
  document.addEventListener("click", (e) => {
    const a = e.target.closest('a[href^="#"]');
    if (a && !e.ctrlKey && !e.metaKey && !e.shiftKey) { e.preventDefault(); go(a.getAttribute("href")); }
  });

  /* ---------- sistema de quem visita ---------- */
  const rel = "https://github.com/cpracideli/orbit/releases/latest/download/";
  const ua = navigator.userAgent, phone = /Android|iPhone|iPad|Mobile/i.test(ua);
  const os = phone ? "" : /Windows/i.test(ua) ? "windows" : /Linux|X11/i.test(ua) ? "linux" : "";
  if (os) {
    const a = $("[data-os-link]"), b = $("[data-os-other]");
    a.textContent = os === "windows" ? "Download for Windows" : "Download for Linux";
    a.href = rel + (os === "windows" ? "orbit-windows-x86_64-setup.exe" : "orbit-linux-x86_64.AppImage");
    b.textContent = os === "windows" ? "Other formats and Linux" : "Other formats and Windows";
  }

  $$("[data-copy]").forEach((b) => b.addEventListener("click", async () => {
    const code = $("code", b.parentElement);
    try { await navigator.clipboard.writeText(code.textContent); b.textContent = "Copied"; }
    catch { getSelection().selectAllChildren(code); b.textContent = "Selected"; }
    setTimeout(() => { b.textContent = "Copy"; }, 1800);
  }));

  /* ---------- paleta ---------- */
  const gh = "https://github.com/cpracideli/orbit";
  const items = [
    ["Download for Windows", "Installer", rel + "orbit-windows-x86_64-setup.exe", "get install exe setup"],
    ["Download for Linux", "AppImage", rel + "orbit-linux-x86_64.AppImage", "get install"],
    ["All formats", "Download", "#download", "deb rpm portable binary fedora ubuntu debian"],
    ["Agents and their states", "Section", "#agents", "claude codex gemini antigravity"],
    ["Terminal, Git, editor and themes", "Section", "#features", "features blocks palette"],
    ["Orbit on your phone", "Section", "#phone", "remote mobile qr relay iphone android"],
    ["Questions", "Section", "#faq", "faq price free cost macos"],
    ["Code on GitHub", "Link", gh, "source repository"],
    ["Release notes", "Link", gh + "/releases", "what's new changelog versions"],
    ["Documentation", "Link", gh + "/blob/main/docs/README.md", "docs help"],
    ["Privacy policy", "Link", gh + "/blob/main/PRIVACY.md", "data telemetry"],
  ];
  const box = $("#palette"), input = $("input", box), list = $("ul", box), note = $("p", box);
  const plain = (s) => s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "");
  let hits = items, at = 0;
  const paint = () => {
    list.replaceChildren(...hits.map(([name, kind], i) => {
      const li = document.createElement("li"), small = document.createElement("small");
      li.role = "option"; li.id = "op-" + i; li.setAttribute("aria-selected", i === at);
      small.textContent = kind; li.append(name, small);
      li.addEventListener("click", () => run(i));
      li.addEventListener("pointermove", () => { if (at !== i) { at = i; mark(); } });
      return li;
    }));
    note.textContent = hits.length ? "" : "Nothing by that name. Try “download” or “phone”.";
    mark();
  };
  const mark = () => {
    [...list.children].forEach((li, i) => li.setAttribute("aria-selected", i === at));
    hits.length ? input.setAttribute("aria-activedescendant", "op-" + at) : input.removeAttribute("aria-activedescendant");
    list.children[at]?.scrollIntoView({ block: "nearest" });
  };
  const run = (i) => {
    const to = hits[i]?.[2]; if (!to) return;
    box.close();
    to[0] === "#" ? setTimeout(() => go(to)) : location.assign(to);
  };
  const open = () => { input.value = ""; hits = items; at = 0; box.showModal(); paint(); input.focus(); };
  $$("[data-palette]").forEach((b) => b.addEventListener("click", open));
  input.addEventListener("input", () => { const q = plain(input.value.trim()); hits = items.filter((x) => plain(x[0] + " " + x[1] + " " + x[3]).includes(q)); at = 0; paint(); });
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") { e.preventDefault(); if (hits.length) { at = (at + (e.key === "ArrowDown" ? 1 : hits.length - 1)) % hits.length; mark(); } }
    else if (e.key === "Enter") { e.preventDefault(); run(at); }
  });
  box.addEventListener("click", (e) => { if (e.target === box) box.close(); });
  addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "k") { e.preventDefault(); box.open ? box.close() : open(); }
  });
})();

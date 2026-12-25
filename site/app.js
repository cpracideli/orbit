// Orbit — landing page (sem build, sem dependências)
(function () {
  "use strict";
  var shots = window.ORBIT_SHOTS || {};

  // Ícones embutidos (Gemini) e galeria de prints reais
  document.querySelectorAll("[data-shot]").forEach(function (img) {
    var src = shots[img.getAttribute("data-shot")];
    if (src) img.src = src;
  });

  var prints = {
    "workspace": ["Orbit com explorador de arquivos, um agente Claude Code e um terminal lado a lado, cada comando como bloco com duração e código de saída",
      "Explorador, agente e terminal lado a lado — cada comando é um bloco com pasta, duração e código de saída."],
    "agent-flow": ["Fluxo de execução de um pedido ao Claude Code: pedido, grupo de ferramentas, subagente e resposta, da esquerda para a direita",
      "O fluxo ao vivo de um pedido ao Claude: ferramentas, subagentes e resposta num grafo navegável."],
    "command-palette": ["Paleta de comandos agrupada por seção, com ícones e atalhos de cada comando",
      "Ctrl+K lista todos os comandos por seção, com atalho — agentes primeiro, sistema por último."],
    "git-area": ["Área Git com branches, remotes, tags e stashes à esquerda, grafo colorido de branches e os detalhes do commit selecionado",
      "Área Git completa: grafo de branches, staging por linha, rebase interativo e editor de conflitos."],
    "theme-preview": ["Passar o mouse num tema na paleta mostra a prévia na janela inteira",
      "Passe o mouse num tema e veja a prévia na janela inteira — ou crie um tema a partir de uma imagem."],
    "settings": ["Configurações com cartões de tema, cor de acento e fontes",
      "Configurações que aplicam ao vivo e salvam num config.toml simples."]
  };
  var galleryImg = document.getElementById("galleryImg");
  var galleryCap = document.getElementById("galleryCap");
  function showPrint(name) {
    if (!shots[name] || !prints[name]) return;
    galleryImg.src = shots[name];
    galleryImg.alt = prints[name][0];
    galleryCap.textContent = prints[name][1];
    document.querySelectorAll("[data-print]").forEach(function (b) {
      b.setAttribute("aria-selected", b.getAttribute("data-print") === name ? "true" : "false");
    });
  }
  document.querySelectorAll("[data-print]").forEach(function (b) {
    b.addEventListener("click", function () { showPrint(b.getAttribute("data-print")); });
  });
  showPrint("workspace");

  // Terminal digitando no mockup
  var typed = document.getElementById("typed");
  var commands = ["cargo test", "claude \"adiciona exportação CSV\"", "git status", "orbit-server status"];
  var reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  if (typed && !reduced) {
    var ci = 0, pos = 0, deleting = false;
    (function tick() {
      var cmd = commands[ci];
      typed.textContent = cmd.slice(0, pos);
      var wait = deleting ? 34 : 68;
      if (!deleting && pos === cmd.length) { deleting = true; wait = 1900; }
      else if (deleting && pos === 0) { deleting = false; ci = (ci + 1) % commands.length; wait = 420; }
      else pos += deleting ? -1 : 1;
      setTimeout(tick, wait);
    })();
  } else if (typed) {
    typed.textContent = commands[0];
  }

  // Reveal on scroll
  var revealEls = document.querySelectorAll(".reveal");
  if ("IntersectionObserver" in window && !reduced) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); }
      });
    }, { threshold: 0.12 });
    revealEls.forEach(function (el) { io.observe(el); });
  } else {
    revealEls.forEach(function (el) { el.classList.add("in"); });
  }

  // Botões de copiar
  document.querySelectorAll(".copy").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var code = btn.parentElement.querySelector("code");
      if (!code || !navigator.clipboard) return;
      navigator.clipboard.writeText(code.textContent.trim()).then(function () {
        btn.textContent = "copiado";
        setTimeout(function () { btn.textContent = "copiar"; }, 1600);
      });
    });
  });

  // Paleta Ctrl+K de demonstração
  var commandsList = [
    ["Novo agente...", "Ctrl Shift A", "#agentes"],
    ["Agentes aguardando você", "Ctrl Shift J", "#agentes"],
    ["Fluxo ao vivo do agente", "Ctrl Shift L", "#prints"],
    ["Nova aba", "Ctrl T", "#baixar"],
    ["Dividir painel", "Ctrl Shift D", "#recursos"],
    ["Área Git", "", "#prints"],
    ["Buscar em tudo", "Ctrl Shift F", "#recursos"],
    ["Notas do Obsidian", "Ctrl Shift N", "#recursos"],
    ["Orbit no celular", "", "#celular"],
    ["Baixar o Orbit", "", "#baixar"],
    ["Ver no GitHub", "", "https://github.com/cpracideli/orbit"]
  ];
  var backdrop = document.getElementById("paletteBackdrop");
  var input = document.getElementById("paletteInput");
  var list = document.getElementById("paletteList");
  var sel = 0, visible = commandsList.slice();

  function render() {
    list.innerHTML = "";
    visible.forEach(function (c, i) {
      var li = document.createElement("li");
      if (i === sel) li.className = "sel";
      li.textContent = c[0];
      if (c[1]) {
        var keys = document.createElement("span");
        keys.className = "keys";
        c[1].split(" ").forEach(function (k) {
          var kbd = document.createElement("kbd");
          kbd.textContent = k;
          keys.appendChild(kbd);
        });
        li.appendChild(keys);
      }
      li.addEventListener("click", function () { go(c[2]); });
      li.addEventListener("mousemove", function () { sel = i; render(); });
      list.appendChild(li);
    });
    if (!visible.length) {
      var li = document.createElement("li");
      li.textContent = "Nenhum comando com esse nome";
      list.appendChild(li);
    }
  }
  function go(target) {
    closePalette();
    if (target.charAt(0) === "#") {
      var el = document.querySelector(target);
      if (el) el.scrollIntoView({ behavior: reduced ? "auto" : "smooth" });
    } else {
      window.open(target, "_blank", "noopener");
    }
  }
  function openPalette() {
    backdrop.hidden = false;
    input.value = "";
    visible = commandsList.slice();
    sel = 0;
    render();
    input.focus();
  }
  function closePalette() { backdrop.hidden = true; }

  input.addEventListener("input", function () {
    var q = input.value.toLowerCase();
    visible = commandsList.filter(function (c) { return c[0].toLowerCase().indexOf(q) !== -1; });
    sel = 0;
    render();
  });
  input.addEventListener("keydown", function (e) {
    if (e.key === "ArrowDown") { e.preventDefault(); sel = Math.min(sel + 1, visible.length - 1); render(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); sel = Math.max(sel - 1, 0); render(); }
    else if (e.key === "Enter" && visible[sel]) { go(visible[sel][2]); }
    else if (e.key === "Escape") { closePalette(); }
  });
  backdrop.addEventListener("click", function (e) { if (e.target === backdrop) closePalette(); });
  document.addEventListener("keydown", function (e) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      backdrop.hidden ? openPalette() : closePalette();
    } else if (e.key === "Escape" && !backdrop.hidden) {
      closePalette();
    }
  });
  ["openPalette", "tryPalette"].forEach(function (id) {
    var b = document.getElementById(id);
    if (b) b.addEventListener("click", openPalette);
  });
})();

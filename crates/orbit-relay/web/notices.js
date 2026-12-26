// Texto dos avisos (Web Push). Script classico: o service worker o carrega com importScripts.
// O computador manda o motivo e os nomes; a frase e montada aqui, no idioma do celular.
(() => {
  const TEXTS = {
    pt: {
      generic: "Uma sessão do seu desktop precisa de você",
      permission: (tab) => `${tab} pede sua permissão`,
      question: (tab) => `${tab} fez uma pergunta`,
      plan: (tab) => `${tab} tem um plano para você aprovar`,
      finished: (tab) => `${tab} terminou`,
      waiting: (tab) => `${tab} está esperando você`,
      ended: (tab) => `${tab} foi encerrado`,
      title: "Orbit Remoto",
    },
    en: {
      generic: "A session on your desktop needs you",
      permission: (tab) => `${tab} asks for your permission`,
      question: (tab) => `${tab} has a question`,
      plan: (tab) => `${tab} has a plan for you to approve`,
      finished: (tab) => `${tab} is done`,
      waiting: (tab) => `${tab} is waiting for you`,
      ended: (tab) => `${tab} was closed`,
      title: "Orbit Remote",
    },
  };

  const ID = /^[\w-]{1,64}$/;

  /** Título e opções da notificação. Sem dados (relay antigo) ou com dados estranhos, um aviso genérico. */
  function noticeOf(data, language) {
    const texts = TEXTS[language] ?? TEXTS.pt;
    const base = { icon: "./icon-192.png", badge: "./icon-192.png", renotify: true };
    const headline = Object.hasOwn(texts, data?.kind) && typeof texts[data.kind] === "function" && texts[data.kind];
    if (!headline || !ID.test(data.session ?? "") || !ID.test(data.host ?? "")) {
      return {
        title: texts.title,
        options: { ...base, body: texts.generic, tag: "orbit-remote", data: { url: "/index.html" } },
      };
    }
    return {
      title: headline(String(data.tab || "Orbit")),
      options: {
        ...base,
        body: [data.project, data.detail].filter(Boolean).join("\n"),
        // Um aviso novo da mesma aba troca o anterior.
        tag: `orbit-${data.session}`,
        data: { url: `/index.html#abrir=${data.host}.${data.session}`, host: data.host, session: data.session },
      },
    };
  }

  /** Idioma que o app guardou; sem app aberto ainda, o do navegador. */
  function language() {
    const fallback = /^pt\b/i.test(self.navigator?.language ?? "") ? "pt" : "en";
    return new Promise((resolve) => {
      let request;
      try {
        request = self.indexedDB.open("orbit-remote", 1);
      } catch {
        // Sem IndexedDB (ou open() lancando), vale o idioma do navegador.
        resolve(fallback);
        return;
      }
      request.onupgradeneeded = () => request.result.createObjectStore("records", { keyPath: "key" });
      request.onerror = () => resolve(fallback);
      request.onsuccess = () => {
        const database = request.result;
        try {
          const read = database.transaction("records").objectStore("records").get("language");
          read.onsuccess = () => resolve(read.result?.value ?? fallback);
          read.onerror = () => resolve(fallback);
          read.transaction.oncomplete = () => database.close();
        } catch {
          resolve(fallback);
        }
      };
    });
  }

  self.orbitNotices = { language, noticeOf };
})();

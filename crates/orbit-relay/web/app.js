import {
  authProof,
  createIdentity,
  createSession,
  decodeBase64,
  encodeBase64,
  identityId,
  pairingProof,
  publicKey,
  randomKey,
  toWebSocketUrl,
} from "./crypto.js";
import {
  base64UrlToBytes,
  pushSupported,
  registerFrame,
  relayHttpBase,
  sameKey,
} from "./push.js";

const $ = (selector, root = document) => root.querySelector(selector);
const app = $("#app");
const dbName = "orbit-remote";
const state = {
  identity: null,
  desktops: [],
  desktop: null,
  socket: null,
  session: null,
  workspaces: [],
  activeSession: null,
  outputBuffer: new Map(),
  lastAck: 0,
  receiveWindow: 32,
  terminalText: "",
  approvals: new Map(),
  statuses: new Map(),
  screen: "pairing",
  error: "",
  busy: false,
  pushEnabled: false,
  pushRegistered: false,
  pushHint: "",
};

const icons = {
  orbit: '<circle cx="12" cy="12" r="8.5" stroke-dasharray="40 14"/><circle cx="12" cy="12" r="3" fill="currentColor" stroke="none"/><circle cx="18.2" cy="6.2" r="1.8" fill="currentColor" stroke="none"/>',
  home: '<path d="m3 9 9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M9 22V12h6v10"/>',
  terminal: '<path d="m4 17 6-6-6-6"/><path d="M12 19h8"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  check: '<path d="m20 6-11 11-5-5"/>',
  x: '<path d="m18 6-12 12M6 6l12 12"/>',
  send: '<path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/>',
  link: '<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>',
  back: '<path d="m15 18-6-6 6-6"/>',
  bell: '<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>',
  monitor: '<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8m-4-4v4"/>',
};

function icon(name, cls = "") {
  return `<svg class="icon ${cls}" viewBox="0 0 24 24" aria-hidden="true">${icons[name]}</svg>`;
}

function escapeHtml(value = "") {
  return String(value).replace(/[&<>"']/g, (char) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[char]);
}

function openDb() {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(dbName, 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore("records", { keyPath: "key" });
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

async function dbAction(mode, action) {
  const db = await openDb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction("records", mode);
    const store = tx.objectStore("records");
    const request = action(store);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
    tx.oncomplete = () => db.close();
    tx.onerror = () => reject(tx.error);
  });
}

const dbGet = (key) => dbAction("readonly", (store) => store.get(key));
const dbPut = (record) => dbAction("readwrite", (store) => store.put(record));
const dbDelete = (key) => dbAction("readwrite", (store) => store.delete(key));
const dbAll = () => dbAction("readonly", (store) => store.getAll());

function setError(message) {
  state.error = message;
  render();
}

function setScreen(screen) {
  state.screen = screen;
  state.error = "";
  render();
}

function setBusy(busy) {
  state.busy = busy;
  render();
}

function socketMessage(socket, message) {
  if (socket.readyState !== WebSocket.OPEN) throw new Error("Conexão com o relay fechada.");
  socket.send(JSON.stringify(message));
}

function sendApp(message) {
  if (!state.session || !state.desktop || !state.socket) {
    setError("Conecte um Orbit desktop antes de enviar comandos.");
    return;
  }
  const ciphertext = state.session.encryptMessage(message);
  socketMessage(state.socket, {
    type: "envelope",
    from: state.identity.id,
    to: state.desktop.id,
    ciphertext,
  });
}

function parsePairingUrl(raw) {
  const url = new URL(raw.trim());
  const params = new URLSearchParams(url.hash.slice(1));
  if (params.get("v") && params.get("v") !== "1") {
    throw new Error("Versão de pareamento não suportada.");
  }
  const code = params.get("code");
  const desktopPublic = params.get("dpk");
  const pairingSecret = params.get("ps");
  if (!code || !desktopPublic) {
    throw new Error("A URL precisa conter code e dpk no fragmento de pareamento.");
  }
  if (decodeBase64(desktopPublic).length !== 32) throw new Error("Chave pública do desktop inválida.");
  if (pairingSecret && decodeBase64(pairingSecret).length !== 32) throw new Error("Segredo de pareamento inválido.");
  const relayUrl = `${url.protocol}//${url.host}`;
  return {
    relayUrl,
    code,
    desktopPublic,
    pairingSecret,
    desktopId: identityId(decodeBase64(desktopPublic)),
  };
}

function waitForFrame(socket, timeoutMs = 15000) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      socket.removeEventListener("message", onMessage);
      reject(new Error("Tempo esgotado durante o handshake."));
    }, timeoutMs);
    const onMessage = (event) => {
      clearTimeout(timer);
      socket.removeEventListener("message", onMessage);
      try {
        resolve(JSON.parse(event.data));
      } catch {
        reject(new Error("O relay enviou uma mensagem inválida."));
      }
    };
    socket.addEventListener("message", onMessage);
    socket.addEventListener("error", () => {
      clearTimeout(timer);
      reject(new Error("Falha ao conectar ao Orbit Relay."));
    }, { once: true });
  });
}

async function answerChallenge(socket, identity) {
  const challenge = await waitForFrame(socket);
  if (challenge.type === "error") throw new Error(`${challenge.code}: ${challenge.message}`);
  if (challenge.type !== "challenge") throw new Error("Resposta inesperada: esperava Challenge do relay.");
  const proof = authProof(
    decodeBase64(identity.secret),
    decodeBase64(identity.publicKey),
    decodeBase64(challenge.relay_ephemeral_key),
    decodeBase64(challenge.nonce),
  );
  socketMessage(socket, { type: "auth_proof", proof: encodeBase64(proof, true) });
}

function waitForReady(socket, type) {
  return waitForFrame(socket).then((frame) => {
    if (frame.type === "error") throw new Error(`${frame.code}: ${frame.message}`);
    if (frame.type === "revoked") throw new Error(`Dispositivo revogado: ${frame.reason}`);
    if (frame.type !== type) throw new Error(`Resposta inesperada do relay: ${frame.type}.`);
    return frame;
  });
}

async function connectPairing(pairing) {
  if (state.busy) return;
  setBusy(true);
  try {
    const identity = state.identity ?? createIdentity();
    await dbPut({ key: "identity", value: identity });
    state.identity = identity;
    const deviceEphemeral = randomKey();
    const deviceEphemeralPublic = publicKey(deviceEphemeral);
    const ws = new WebSocket(toWebSocketUrl(pairing.relayUrl));
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", () => reject(new Error("Não foi possível abrir o WebSocket do relay.")), { once: true });
    });

    const proof = pairing.pairingSecret
      ? pairingProof(
        decodeBase64(pairing.pairingSecret),
        decodeBase64(pairing.desktopPublic),
        decodeBase64(identity.publicKey),
        deviceEphemeralPublic,
        pairing.code,
      )
      : new Uint8Array();
    socketMessage(ws, {
      type: "pair",
      code: pairing.code,
      device_public_key: identity.publicKey,
      device_ephemeral_key: encodeBase64(deviceEphemeralPublic, true),
      device_name: "Orbit Web",
      pairing_proof: proof.length ? encodeBase64(proof, true) : "",
    });
    await answerChallenge(ws, identity);
    const paired = await waitForReady(ws, "paired");
    if (paired.desktop_id !== pairing.desktopId || paired.device_id !== identity.id) {
      throw new Error("O relay retornou uma identidade diferente da esperada.");
    }
    state.desktop = {
      id: paired.desktop_id,
      publicKey: pairing.desktopPublic,
      relayUrl: pairing.relayUrl,
      name: hostName(pairing.relayUrl),
    };
    state.session = createSession({
      role: "device",
      localStaticSecret: decodeBase64(identity.secret),
      localEphemeralSecret: deviceEphemeral,
      peerStaticPublic: decodeBase64(pairing.desktopPublic),
      peerEphemeralPublic: decodeBase64(paired.desktop_ephemeral_key),
    });
    await saveDesktop();
    activateSocket(ws);
    setScreen("home");
    sendApp({ type: "hello", version: 1, device_name: "Orbit Web" });
    sendApp({ type: "list_workspaces" });
  } catch (error) {
    setError(error.message || "Falha ao parear com o desktop.");
  } finally {
    setBusy(false);
  }
}

async function reconnectDesktop(desktop) {
  if (state.busy) return;
  setBusy(true);
  try {
    const identity = state.identity;
    if (!identity) throw new Error("A identidade local não foi encontrada.");
    const ephemeral = randomKey();
    const ephemeralPublic = publicKey(ephemeral);
    const ws = new WebSocket(toWebSocketUrl(desktop.relayUrl));
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", () => reject(new Error("Não foi possível abrir o WebSocket do relay.")), { once: true });
    });
    socketMessage(ws, {
      type: "reconnect",
      desktop_id: desktop.id,
      device_public_key: identity.publicKey,
      device_ephemeral_key: encodeBase64(ephemeralPublic, true),
    });
    await answerChallenge(ws, identity);
    const ready = await waitForReady(ws, "ready");
    if (ready.desktop_id !== desktop.id || ready.device_id !== identity.id) {
      throw new Error("O relay retornou uma identidade diferente da esperada.");
    }
    state.desktop = desktop;
    state.session = createSession({
      role: "device",
      localStaticSecret: decodeBase64(identity.secret),
      localEphemeralSecret: ephemeral,
      peerStaticPublic: decodeBase64(desktop.publicKey),
      peerEphemeralPublic: decodeBase64(ready.desktop_ephemeral_key),
    });
    activateSocket(ws);
    setScreen("home");
    sendApp({ type: "hello", version: 1, device_name: "Orbit Web" });
    sendApp({ type: "list_workspaces" });
  } catch (error) {
    setError(error.message || "Falha ao reconectar.");
  } finally {
    setBusy(false);
  }
}

function hostName(relayUrl) {
  try { return new URL(relayUrl).host; } catch { return "Orbit desktop"; }
}

async function saveDesktop() {
  if (!state.desktop) return;
  await dbPut({ key: `desktop:${state.desktop.id}`, value: state.desktop });
  await refreshDesktops();
}

async function refreshDesktops() {
  const records = await dbAll();
  state.desktops = records
    .filter((record) => record.key.startsWith("desktop:"))
    .map((record) => record.value);
}

function pushPermission() {
  return typeof Notification === "undefined" ? "denied" : Notification.permission;
}

// Registers (or refreshes) this phone's push subscription with the relay. The
// relay keeps subscriptions in memory only, so this runs on every connection.
async function syncPush() {
  if (!state.pushEnabled || !pushSupported(window) || pushPermission() !== "granted") return;
  const socket = state.socket;
  if (!socket || socket.readyState !== WebSocket.OPEN || !state.desktop) return;
  try {
    const base = relayHttpBase(state.desktop.relayUrl);
    const response = await fetch(`${base}/push/public-key`, { cache: "no-store" });
    if (!response.ok) throw new Error("public key unavailable");
    const key = base64UrlToBytes((await response.json()).public_key);
    const registration = await navigator.serviceWorker.ready;
    let subscription = await registration.pushManager.getSubscription();
    if (subscription && !sameKey(subscription.options?.applicationServerKey, key)) {
      await subscription.unsubscribe();
      subscription = null;
    }
    subscription ??= await registration.pushManager.subscribe({
      userVisibleOnly: true,
      applicationServerKey: key,
    });
    socketMessage(socket, registerFrame(subscription));
    state.pushHint = "";
  } catch (error) {
    console.warn("Web Push subscription failed", error);
    state.pushHint = "Não foi possível ativar as notificações agora.";
    render();
  }
}

async function enablePush() {
  if (!pushSupported(window)) return;
  // requestPermission must run inside the click gesture, before other awaits.
  const permission = pushPermission() === "default"
    ? await Notification.requestPermission()
    : pushPermission();
  if (permission !== "granted") {
    state.pushHint = "Notificações bloqueadas. Libere nas configurações do navegador.";
    render();
    return;
  }
  state.pushEnabled = true;
  state.pushHint = "";
  await dbPut({ key: "push", value: { enabled: true } });
  render();
  await syncPush();
}

async function disablePush() {
  state.pushEnabled = false;
  state.pushRegistered = false;
  state.pushHint = "";
  await dbPut({ key: "push", value: { enabled: false } });
  try {
    if (state.socket?.readyState === WebSocket.OPEN) socketMessage(state.socket, { type: "unregister_push" });
    const registration = await navigator.serviceWorker.ready;
    await (await registration.pushManager.getSubscription())?.unsubscribe();
  } catch (error) {
    console.warn("Web Push unsubscribe failed", error);
  }
  render();
}

function renderPushControl() {
  if (!pushSupported(window)) return "";
  const hint = state.pushHint ? `<small class="push-hint">${escapeHtml(state.pushHint)}</small>` : "";
  const control = state.pushEnabled
    ? `<button class="push-chip on" data-action="push-disable" aria-pressed="true">${icon("bell")} Notificações ativas</button>`
    : `<button class="push-chip" data-action="push-enable" aria-pressed="false">${icon("bell")} Ativar notificações</button>`;
  return `<div class="push-row">${control}${hint}</div>`;
}

function activateSocket(socket) {
  if (state.socket && state.socket !== socket) state.socket.close();
  state.socket = socket;
  socket.addEventListener("message", (event) => {
    try {
      const frame = JSON.parse(event.data);
      if (frame.type === "envelope") {
        if (frame.from !== state.desktop.id) throw new Error("Identidade do desktop não confere.");
        handleRemoteMessage(state.session.decryptMessage(frame.ciphertext));
      } else if (frame.type === "revoked") {
        throw new Error(`Dispositivo revogado: ${frame.reason}`);
      } else if (frame.type === "push_registered") {
        state.pushRegistered = true;
      } else if (frame.type === "desktop_disconnected") {
        state.error = "O Orbit desktop foi desconectado do relay.";
        render();
      } else if (frame.type === "error") {
        state.error = `${frame.code}: ${frame.message}`;
        render();
      }
    } catch (error) {
      state.error = error.message || "Não foi possível processar a mensagem do relay.";
      render();
    }
  });
  syncPush();
  socket.addEventListener("close", () => {
    if (state.socket === socket) {
      state.pushRegistered = false;
      state.socket = null;
      state.session = null;
      render();
    }
  });
}

function handleRemoteMessage(message) {
  switch (message.type) {
    case "workspaces":
      state.workspaces = message.workspaces ?? [];
      render();
      break;
    case "agent_status":
      state.statuses.set(message.session_id, message.status);
      render();
      break;
    case "terminal_output":
      consumeOutput(message);
      break;
    case "approval_request":
      state.approvals.set(message.id, message);
      render();
      break;
    case "error":
      state.error = `${message.code}: ${message.message}`;
      render();
      break;
    case "pong":
      break;
    default:
      break;
  }
}

function cleanTerminal(text) {
  return text.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b\][^\x07]*(?:\x07|\x1b\\)/g, "");
}

function consumeOutput(message) {
  if (message.session_id !== state.activeSession) return;
  if (!Number.isSafeInteger(message.seq) || message.seq <= state.lastAck) return;
  if (message.seq > state.lastAck + state.receiveWindow) {
    state.error = "O desktop enviou saída fora da janela de crédito.";
    render();
    return;
  }
  let data;
  try {
    data = message.is_base64
      ? new TextDecoder().decode(decodeBase64(message.data))
      : message.data;
  } catch {
    state.error = "A saída do terminal não está em UTF-8 válido.";
    render();
    return;
  }
  state.outputBuffer.set(message.seq, cleanTerminal(data));
  let consumed = false;
  while (state.outputBuffer.has(state.lastAck + 1)) {
    const next = state.lastAck + 1;
    appendTerminal(state.outputBuffer.get(next));
    state.outputBuffer.delete(next);
    state.lastAck = next;
    consumed = true;
  }
  if (consumed) sendApp({ type: "ack", session_id: state.activeSession, seq: state.lastAck });
}

function appendTerminal(text) {
  state.terminalText = (state.terminalText + text).slice(-300000);
  const output = $("#terminal-output");
  if (!output) return;
  output.textContent = state.terminalText;
  output.scrollTop = output.scrollHeight;
}

function subscribe(sessionId) {
  state.activeSession = sessionId;
  state.lastAck = 0;
  state.terminalText = "";
  state.outputBuffer.clear();
  setScreen("terminal");
  sendApp({ type: "subscribe", session_id: sessionId, window: 32 });
}

function statusLabel(status) {
  const labels = {
    idle: "Ocioso", running: "Rodando", awaiting_input: "Precisa de você",
    awaiting_approval: "Aguardando", done: "Concluído", error: "Erro",
  };
  return labels[state.statuses.get(status.id) ?? status.status] ?? "Ocioso";
}

function renderPairing() {
  const saved = state.desktops.map((desktop) => `
    <button class="saved-device" data-reconnect="${escapeHtml(desktop.id)}">
      <span class="saved-icon">${icon("monitor")}</span>
      <span class="session-copy"><strong>${escapeHtml(desktop.name)}</strong><small>${escapeHtml(desktop.relayUrl)}</small></span>
      <span class="saved-chevron">${icon("back")}</span>
    </button>`).join("");
  return `
    <section class="pairing-screen">
      <div class="brand-mark">${icon("orbit", "icon-lg")}</div>
      <div class="brand-copy"><h1>Orbit Remoto</h1><p>Seu desktop, em qualquer lugar.</p></div>
      ${state.error ? `<p class="notice error" role="alert">${escapeHtml(state.error)}</p>` : ""}
      <article class="card pairing-card">
        <label for="pairing-url">URL completa do QR Code</label>
        <textarea id="pairing-url" class="field mono" rows="3" placeholder="Cole aqui a URL do pareamento…"></textarea>
        <button class="button primary wide" id="pair-url" ${state.busy ? "disabled" : ""}>
          ${icon("link")} ${state.busy ? "Conectando…" : "Conectar com QR"}
        </button>
        <details class="manual-pair">
          <summary>Inserir dados manualmente</summary>
          <div class="fields">
            <label>Endereço do relay<input id="relay-url" class="field" placeholder="https://relay.exemplo.com" inputmode="url"></label>
            <label>Código<input id="pair-code" class="field mono" placeholder="AB12-CD34"></label>
            <label>Chave pública do desktop (dpk)<input id="desktop-key" class="field mono" placeholder="Base64 URL-safe"></label>
            <label>Segredo do QR (ps)<input id="pair-secret" class="field mono" placeholder="Base64 URL-safe"></label>
            <button class="button secondary wide" id="pair-manual" ${state.busy ? "disabled" : ""}>Parear dispositivo</button>
          </div>
        </details>
      </article>
      ${saved ? `<div class="saved-list"><h2>Dispositivos pareados</h2>${saved}</div>` : ""}
      <p class="crypto-note">${icon("check")} Criptografia de ponta a ponta · suas mensagens ficam entre os dispositivos</p>
    </section>`;
}

function renderWorkspace(workspace) {
  const sessions = (workspace.sessions ?? []).map((session) => {
    const status = statusLabel(session);
    const statusClass = status === "Rodando" ? "running"
      : status === "Aguardando" || status === "Precisa de você" ? "waiting"
        : status === "Erro" ? "danger" : "muted";
    return `<button class="session-row" data-session="${escapeHtml(session.id)}">
      <span class="session-icon">${icon(session.kind === "shell" ? "terminal" : "orbit", "icon-sm")}</span>
      <span class="session-copy"><strong>${escapeHtml(session.title)}</strong><small>${escapeHtml(session.kind === "shell" ? "Terminal" : "Agente de IA")}</small></span>
      <span class="badge ${statusClass}">${escapeHtml(status)}</span>
    </button>`;
  }).join("");
  return `<section class="workspace-group">
    <header class="workspace-head"><span>${icon("folder", "icon-sm")} ${escapeHtml(workspace.name)}</span><small>${escapeHtml(workspace.path)}</small></header>
    ${sessions || '<p class="empty-note">Nenhuma sessão ativa neste workspace.</p>'}
  </section>`;
}

function renderApprovals() {
  if (!state.approvals.size) return "";
  return `<section class="approval-list"><h2>Precisa de você</h2>${Array.from(state.approvals.values()).map((approval) => `
    <article class="card approval-card" data-approval="${escapeHtml(approval.id)}">
      <span class="badge waiting">Aprovação solicitada</span>
      <p>${escapeHtml(approval.summary)}</p>
      <div class="decision-actions">
        <button class="button primary" data-approve="${escapeHtml(approval.id)}">${icon("check")} Aprovar</button>
        <button class="button secondary" data-reject="${escapeHtml(approval.id)}">${icon("x")} Rejeitar</button>
      </div>
    </article>`).join("")}</section>`;
}

function renderHome() {
  const connected = Boolean(state.socket?.readyState === WebSocket.OPEN);
  return `<header class="app-header">
    <div class="brand-inline">${icon("orbit")} <strong>Orbit</strong></div>
    <button class="connection-pill" data-action="pair"><span class="status-dot ${connected ? "online" : ""}"></span>${escapeHtml(state.desktop?.name ?? "Desconectado")}</button>
  </header>
  <div class="scroll-content">
    ${state.error ? `<p class="notice error" role="alert">${escapeHtml(state.error)}</p>` : ""}
    ${renderPushControl()}
    <div class="section-title"><h1>Workspaces</h1><button class="icon-button" data-screen="new-agent" aria-label="Iniciar agente">${icon("plus")}</button></div>
    ${state.workspaces.length ? state.workspaces.map(renderWorkspace).join("") : `<article class="card empty-card">${icon("folder", "icon-lg")}<p>Nenhum workspace recebido do desktop.</p><button class="button secondary" data-action="refresh">Atualizar lista</button></article>`}
  </div>
  ${renderNav("home")}`;
}

function renderTerminal() {
  const current = state.workspaces.flatMap((workspace) => workspace.sessions ?? []).find((item) => item.id === state.activeSession);
  return `<header class="app-header">
    <button class="icon-button" data-screen="home" aria-label="Voltar">${icon("back")}</button>
    <div class="header-copy"><strong>${escapeHtml(current?.title ?? "Terminal")}</strong><small>${escapeHtml(state.desktop?.name ?? "")}</small></div>
    <span class="badge ${state.socket?.readyState === WebSocket.OPEN ? "running" : "muted"}">${state.socket?.readyState === WebSocket.OPEN ? "Ao vivo" : "Offline"}</span>
  </header>
  <pre class="terminal-output mono" id="terminal-output" aria-label="Saída do terminal">${escapeHtml(state.terminalText)}</pre>
  ${state.error ? `<p class="notice error">${escapeHtml(state.error)}</p>` : ""}
  <div class="terminal-dock">
    <div class="key-strip">
      ${["Tab", "Esc", "Ctrl-C", "↑", "↓"].map((key) => `<button class="key-button" data-key="${key}" aria-label="Enviar ${key}">${key}</button>`).join("")}
    </div>
    <form class="composer" id="terminal-form"><input class="field" id="terminal-input" autocomplete="off" placeholder="Enviar comando…" aria-label="Comando do terminal"><button class="send-button" aria-label="Enviar">${icon("send")}</button></form>
  </div>
  ${renderNav("terminal")}`;
}

function renderNewAgent() {
  const workspaceOptions = state.workspaces.map((workspace) =>
    `<option value="${escapeHtml(workspace.id)}">${escapeHtml(workspace.name)}</option>`).join("");
  return `<header class="app-header">
    <button class="icon-button" data-screen="home" aria-label="Voltar">${icon("back")}</button>
    <div class="header-copy"><strong>Novo agente</strong><small>${escapeHtml(state.desktop?.name ?? "")}</small></div>
  </header>
  <form class="agent-form" id="agent-form">
    ${state.error ? `<p class="notice error">${escapeHtml(state.error)}</p>` : ""}
    <label>Workspace<select class="field" id="agent-workspace" required>${workspaceOptions}</select></label>
    <label>O que você quer fazer?<textarea class="field prompt-field" id="agent-prompt" placeholder="Descreva a tarefa em linguagem natural…" required></textarea></label>
    <label>Provedor<select class="field" id="agent-provider"><option value="">Automático</option><option value="claude">Claude</option><option value="codex">Codex</option><option value="gemini">Gemini</option><option value="agy">Antigravity</option></select></label>
    <button class="button primary wide launch-button" type="submit">${icon("plus")} Iniciar agente</button>
  </form>
  ${renderNav("new-agent")}`;
}

function renderNav(active) {
  return `<nav class="tab-bar" aria-label="Navegação principal">
    <button class="tab-item ${active === "home" ? "active" : ""}" data-screen="home">${icon("home")}<span>Início</span></button>
    <button class="tab-item ${active === "terminal" ? "active" : ""}" data-screen="terminal">${icon("terminal")}<span>Terminal</span></button>
    <button class="tab-item ${active === "new-agent" ? "active" : ""}" data-screen="new-agent">${icon("plus")}<span>Novo</span></button>
  </nav>`;
}

function render() {
  let content;
  if (state.screen === "pairing") {
    content = renderPairing();
  } else if (state.screen === "terminal") {
    content = renderTerminal();
  } else if (state.screen === "new-agent") {
    content = renderNewAgent();
  } else {
    content = renderHome();
  }
  const approvalOverlay = state.screen !== "pairing" && state.approvals.size
    ? `<div class="approval-overlay" role="dialog" aria-modal="true" aria-label="Aprovação pendente">${renderApprovals()}</div>`
    : "";
  app.innerHTML = content + approvalOverlay;
  bindEvents();
}

function bindEvents() {
  $("#pair-url")?.addEventListener("click", async () => {
    try {
      const pairing = parsePairingUrl($("#pairing-url").value);
      if (!pairing.pairingSecret) throw new Error("A URL do QR precisa incluir o segredo ps.");
      await connectPairing(pairing);
    } catch (error) { setError(error.message); }
  });
  $("#pair-manual")?.addEventListener("click", async () => {
    try {
      const relayUrl = $("#relay-url").value.trim();
      const desktopPublic = $("#desktop-key").value.trim();
      const code = $("#pair-code").value.trim();
      if (!relayUrl || !desktopPublic || !code) throw new Error("Informe endereço do relay, código e chave pública.");
      const desktopKey = decodeBase64(desktopPublic);
      if (desktopKey.length !== 32) throw new Error("A chave pública precisa ter 32 bytes.");
      const pairingSecret = $("#pair-secret").value.trim();
      if (!pairingSecret) throw new Error("Informe também o segredo ps incluído no QR Code.");
      if (decodeBase64(pairingSecret).length !== 32) throw new Error("O segredo precisa ter 32 bytes.");
      await connectPairing({
        relayUrl,
        code,
        desktopPublic,
        pairingSecret,
        desktopId: identityId(desktopKey),
      });
    } catch (error) { setError(error.message); }
  });
  app.querySelectorAll("[data-reconnect]").forEach((button) => {
    button.addEventListener("click", () => {
      const desktop = state.desktops.find((item) => item.id === button.dataset.reconnect);
      if (desktop) reconnectDesktop(desktop);
    });
  });
  app.querySelectorAll("[data-session]").forEach((button) => {
    button.addEventListener("click", () => subscribe(button.dataset.session));
  });
  app.querySelectorAll("[data-screen]").forEach((button) => {
    button.addEventListener("click", () => setScreen(button.dataset.screen));
  });
  app.querySelectorAll('[data-action="pair"]').forEach((button) => {
    button.addEventListener("click", () => setScreen("pairing"));
  });
  app.querySelectorAll('[data-action="push-enable"]').forEach((button) => {
    button.addEventListener("click", () => enablePush());
  });
  app.querySelectorAll('[data-action="push-disable"]').forEach((button) => {
    button.addEventListener("click", () => disablePush());
  });
  app.querySelectorAll('[data-action="refresh"]').forEach((button) => {
    button.addEventListener("click", () => sendApp({ type: "list_workspaces" }));
  });
  app.querySelectorAll("[data-approve]").forEach((button) => {
    button.addEventListener("click", () => decideApproval(button.dataset.approve, true));
  });
  app.querySelectorAll("[data-reject]").forEach((button) => {
    button.addEventListener("click", () => decideApproval(button.dataset.reject, false));
  });
  $("#terminal-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    const input = $("#terminal-input");
    if (!input.value) return;
    sendApp({ type: "input", session_id: state.activeSession, data: `${input.value}\n` });
    input.value = "";
  });
  app.querySelectorAll("[data-key]").forEach((button) => {
    button.addEventListener("click", () => {
      const values = { Tab: "\t", Esc: "\x1b", "Ctrl-C": "\x03", "↑": "\x1b[A", "↓": "\x1b[B" };
      sendApp({ type: "input", session_id: state.activeSession, data: values[button.dataset.key] });
    });
  });
  $("#agent-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    const workspaceId = $("#agent-workspace").value;
    const prompt = $("#agent-prompt").value.trim();
    if (!workspaceId || !prompt) return;
    const provider = $("#agent-provider").value || null;
    sendApp({ type: "start_agent", workspace_id: workspaceId, prompt, ...(provider ? { provider } : {}) });
    setScreen("home");
  });
}

function decideApproval(id, approve) {
  sendApp({ type: "approval_decision", id, approve });
  state.approvals.delete(id);
  render();
}

async function start() {
  try {
    const savedIdentity = await dbGet("identity");
    state.identity = savedIdentity?.value ?? null;
    await refreshDesktops();
    state.pushEnabled = Boolean((await dbGet("push"))?.value?.enabled) && pushPermission() === "granted";
    let initialPairUrl = "";
    if (location.pathname.endsWith("/pair") && location.hash.includes("code=")) {
      initialPairUrl = location.href;
      history.replaceState(null, "", location.pathname + location.search);
    } else {
      initialPairUrl = new URLSearchParams(location.hash.slice(1)).get("pair") ?? "";
      if (initialPairUrl) {
        history.replaceState(null, "", location.pathname + location.search);
      }
    }
    render();
    if (initialPairUrl) {
      $("#pairing-url").value = initialPairUrl;
    }
  } catch (error) {
    state.error = `Não foi possível abrir o armazenamento local: ${error.message}`;
    render();
  }
}

if ("serviceWorker" in navigator && location.protocol !== "file:") {
  navigator.serviceWorker.register("./sw.js").catch((error) => {
    console.error("Service worker registration failed", error);
  });
}

start();

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { createRequire } from "node:module";
import { createServer } from "node:http";
import { readFile, stat } from "node:fs/promises";
import { extname, join, normalize, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

import {
  authProof,
  createSession,
  decodeBase64,
  encodeBase64,
  identityId,
  pairingProof,
  publicKey,
} from "../../crypto.js";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");
const webRoot = resolve(fileURLToPath(new URL("../..", import.meta.url)));
const b64url = (bytes) => encodeBase64(bytes, true);
const fixed = (value) => new Uint8Array(32).fill(value);
const desktopSecret = fixed(1);
const deviceSecret = fixed(2);
const desktopEphemeralSecret = fixed(3);
const relaySecret = fixed(5);
const relayNonce = fixed(6);
const pairingSecret = fixed(7);
const desktopPublic = publicKey(desktopSecret);
const devicePublic = publicKey(deviceSecret);
const desktopId = identityId(desktopPublic);
const deviceId = identityId(devicePublic);
const code = "AB12-CD34";
// Any 65-byte uncompressed-point-shaped value works: the browser API is mocked.
const vapidPublic = new Uint8Array(65).fill(4);

class MockPeer {
  constructor(socket, onText) {
    this.socket = socket;
    this.onText = onText;
    this.buffer = Buffer.alloc(0);
    socket.on("data", (chunk) => this.consume(chunk));
    socket.on("close", () => {});
    socket.on("error", () => {});
  }

  send(value) {
    const data = Buffer.from(JSON.stringify(value));
    let header;
    if (data.length < 126) {
      header = Buffer.from([0x81, data.length]);
    } else if (data.length <= 0xffff) {
      header = Buffer.from([0x81, 126, data.length >> 8, data.length & 0xff]);
    } else {
      header = Buffer.alloc(10);
      header[0] = 0x81;
      header[1] = 127;
      header.writeBigUInt64BE(BigInt(data.length), 2);
    }
    this.socket.write(Buffer.concat([header, data]));
  }

  close() {
    this.socket.end(Buffer.from([0x88, 0x00]));
  }

  consume(chunk) {
    this.buffer = Buffer.concat([this.buffer, chunk]);
    while (this.buffer.length >= 2) {
      const first = this.buffer[0];
      const second = this.buffer[1];
      const opcode = first & 0x0f;
      const masked = (second & 0x80) !== 0;
      let length = second & 0x7f;
      let offset = 2;
      if (length === 126) {
        if (this.buffer.length < 4) return;
        length = this.buffer.readUInt16BE(2);
        offset = 4;
      } else if (length === 127) {
        if (this.buffer.length < 10) return;
        const longLength = this.buffer.readBigUInt64BE(2);
        if (longLength > 1_000_000n) return this.close();
        length = Number(longLength);
        offset = 10;
      }
      const maskOffset = offset;
      if (masked) offset += 4;
      if (this.buffer.length < offset + length) return;
      let payload = this.buffer.subarray(offset, offset + length);
      if (masked) {
        const key = this.buffer.subarray(maskOffset, maskOffset + 4);
        payload = Buffer.from(payload);
        for (let index = 0; index < payload.length; index += 1) {
          payload[index] ^= key[index % 4];
        }
      }
      this.buffer = this.buffer.subarray(offset + length);
      if (opcode === 0x8) return this.close();
      if (opcode === 0x9) {
        this.socket.write(Buffer.concat([Buffer.from([0x8a, payload.length]), payload]));
        continue;
      }
      if (opcode === 0x1) this.onText(payload.toString("utf8"));
    }
  }
}

class MockRelay {
  constructor() {
    this.received = [];
    this.pushFrames = [];
    this.peer = null;
    this.session = null;
    this.deviceEphPublic = null;
    this.server = createServer((request, response) => this.serve(request, response));
    this.server.on("upgrade", (request, socket) => this.upgrade(request, socket));
  }

  async listen() {
    await new Promise((resolveListen) => this.server.listen(0, "127.0.0.1", resolveListen));
    return `http://127.0.0.1:${this.server.address().port}`;
  }

  async close() {
    this.peer?.close();
    await new Promise((resolveClose) => this.server.close(resolveClose));
  }

  async serve(request, response) {
    const urlPath = new URL(request.url, "http://localhost").pathname;
    if (urlPath === "/push/public-key") {
      response.writeHead(200, { "content-type": "application/json" });
      response.end(JSON.stringify({ public_key: b64url(vapidPublic) }));
      return;
    }
    const relative = urlPath === "/" || urlPath === "/pair" ? "index.html" : urlPath.slice(1);
    const file = resolve(webRoot, normalize(relative));
    if (file !== webRoot && !file.startsWith(`${webRoot}${sep}`)) {
      response.writeHead(403).end();
      return;
    }
    try {
      const info = await stat(file);
      if (!info.isFile()) throw new Error("not a file");
      const contentTypes = {
        ".html": "text/html; charset=utf-8",
        ".js": "text/javascript; charset=utf-8",
        ".svg": "image/svg+xml",
        ".png": "image/png",
        ".woff2": "font/woff2",
        ".webmanifest": "application/manifest+json",
      };
      response.writeHead(200, {
        "content-type": contentTypes[extname(file)] ?? "application/octet-stream",
        "cache-control": "no-store",
      });
      response.end(await readFile(file));
    } catch {
      response.writeHead(404).end("Not found");
    }
  }

  upgrade(request, socket) {
    if (request.url !== "/ws/device") return socket.destroy();
    const accept = createHash("sha1")
      .update(`${request.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
      .digest("base64");
    socket.write([
      "HTTP/1.1 101 Switching Protocols",
      "Upgrade: websocket",
      "Connection: Upgrade",
      `Sec-WebSocket-Accept: ${accept}`,
      "",
      "",
    ].join("\r\n"));
    this.peer = new MockPeer(socket, (text) => this.onWireMessage(JSON.parse(text)));
  }

  onWireMessage(message) {
    if (message.type === "pair" || message.type === "reconnect") {
      this.handshake = message;
      this.deviceEphPublic = decodeBase64(message.device_ephemeral_key);
      if (message.type === "pair") {
        const expectedProof = pairingProof(
          pairingSecret,
          desktopPublic,
          decodeBase64(message.device_public_key),
          this.deviceEphPublic,
          code,
        );
        assert.equal(message.code, code);
        assert.equal(message.pairing_proof, b64url(expectedProof));
      }
      this.peer.send({
        type: "challenge",
        relay_ephemeral_key: b64url(publicKey(relaySecret)),
        nonce: b64url(relayNonce),
      });
      return;
    }
    if (message.type === "auth_proof") {
      const expectedProof = authProof(
        deviceSecret,
        devicePublic,
        publicKey(relaySecret),
        relayNonce,
      );
      assert.equal(message.proof, b64url(expectedProof));
      this.session = createSession({
        role: "desktop",
        localStaticSecret: desktopSecret,
        localEphemeralSecret: desktopEphemeralSecret,
        peerStaticPublic: devicePublic,
        peerEphemeralPublic: this.deviceEphPublic,
      });
      this.peer.send({
        type: this.handshake.type === "pair" ? "paired" : "ready",
        desktop_id: desktopId,
        device_id: deviceId,
        desktop_ephemeral_key: b64url(publicKey(desktopEphemeralSecret)),
      });
      return;
    }
    if (message.type === "register_push") {
      this.pushFrames.push(message);
      this.peer.send({ type: "push_registered" });
      return;
    }
    if (message.type === "envelope") {
      assert.equal(message.from, deviceId);
      assert.equal(message.to, desktopId);
      const remote = this.session.decryptMessage(message.ciphertext);
      this.received.push(remote);
      if (remote.type === "list_workspaces") {
        this.sendRemote({
          type: "workspaces",
          workspaces: [{
            id: "workspace-1",
            name: "orbit",
            path: "/workspace/orbit",
            sessions: [{
              id: "session-1",
              title: "Terminal · bash",
              kind: "shell",
              status: "idle",
            }],
          }],
        });
      }
    }
  }

  sendRemote(message) {
    this.peer.send({
      type: "envelope",
      from: desktopId,
      to: deviceId,
      ciphertext: this.session.encryptMessage(message),
    });
  }

  async waitForMessage(type, predicate = () => true) {
    const find = () => this.received.find((message) => message.type === type && predicate(message));
    const initial = find();
    if (initial) return initial;
    await new Promise((resolveWait, reject) => {
      const poll = setInterval(() => {
        if (find()) {
          clearInterval(poll);
          clearTimeout(timeout);
          resolveWait();
        }
      }, 20);
      const timeout = setTimeout(() => {
        clearInterval(poll);
        reject(new Error(`Timed out waiting for ${type}`));
      }, 12000);
    });
    return find();
  }
}

test("paired phone UI operates the encrypted remote protocol", { timeout: 60000 }, async () => {
  const relay = new MockRelay();
  const baseUrl = await relay.listen();
  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });
  try {
    const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      deviceScaleFactor: 1,
      isMobile: true,
      hasTouch: true,
    });
    const page = await context.newPage();
    page.setDefaultTimeout(5000);
    const identity = {
      secret: b64url(deviceSecret),
      publicKey: b64url(devicePublic),
      id: deviceId,
    };
    await page.goto(baseUrl);
    await page.evaluate(async () => {
      await navigator.serviceWorker.ready;
      const manifest = await fetch("./manifest.webmanifest").then((response) => response.json());
      const appShell = await caches.match(new URL("./app.js", location.href));
      await document.fonts.ready;
      return {
        manifest,
        appShell: Boolean(appShell),
        inter: document.fonts.check("400 14px Inter"),
        mono: document.fonts.check('400 12px "JetBrains Mono"'),
      };
    }).then(({ manifest, appShell, inter, mono }) => {
      assert.equal(manifest.display, "standalone");
      assert.ok(manifest.icons.some((entry) => entry.sizes === "192x192"));
      assert.ok(manifest.icons.some((entry) => entry.sizes === "512x512"));
      assert.ok(appShell);
      assert.ok(inter);
      assert.ok(mono);
    });
    await page.evaluate(async (savedIdentity) => {
      const database = await new Promise((resolveDb, rejectDb) => {
        const request = indexedDB.open("orbit-remote", 1);
        request.onupgradeneeded = () => request.result.createObjectStore("records", { keyPath: "key" });
        request.onsuccess = () => resolveDb(request.result);
        request.onerror = () => rejectDb(request.error);
      });
      await new Promise((resolveTx, rejectTx) => {
        const tx = database.transaction("records", "readwrite");
        tx.objectStore("records").put({ key: "identity", value: savedIdentity });
        tx.oncomplete = resolveTx;
        tx.onerror = () => rejectTx(tx.error);
      });
      database.close();
    }, identity);

    const pairingUrl = `${baseUrl}/pair#v=1&code=${encodeURIComponent(code)}&dpk=${encodeURIComponent(b64url(desktopPublic))}&ps=${encodeURIComponent(b64url(pairingSecret))}`;
    await page.goto(pairingUrl);
    await page.getByRole("button", { name: "Conectar", exact: true }).click();
    await page.getByRole("heading", { name: "Orbit", exact: true }).waitFor();
    await page.locator('[data-session="session-1"]').waitFor();
    assert.equal(await page.locator("#pairing-url").count(), 0);

    await page.locator('[data-session="session-1"]').click();
    await page.locator("#terminal-output").waitFor();
    relay.sendRemote({
      type: "terminal_output",
      session_id: "session-1",
      seq: 1,
      data: "remote$ ready\n",
    });
    await page.getByText("remote$ ready").waitFor();
    const ack = await relay.waitForMessage("ack");
    assert.equal(ack.seq, 1);

    await page.locator("#terminal-input").fill("echo remote");
    await page.locator("#terminal-input").press("Enter");
    const input = await relay.waitForMessage("input");
    assert.equal(input.data, "echo remote\n");

    relay.sendRemote({
      type: "approval_request",
      id: "approval-1",
      session_id: "session-1",
      summary: "Executar uma ação de teste?",
    });
    await page.getByText("Executar uma ação de teste?").waitFor();
    assert.match(await page.locator("#terminal-output").textContent(), /remote\$ ready/);
    await page.locator('[data-approve="approval-1"]').click();
    const decision = await relay.waitForMessage("approval_decision");
    assert.equal(decision.id, "approval-1");
    assert.equal(decision.approve, true);

    assert.ok(relay.received.some((message) => message.type === "hello"));
    assert.ok(relay.received.some((message) => message.type === "list_workspaces"));
    assert.ok(relay.received.some((message) => message.type === "subscribe"));

    await page.locator('.icon-button[data-screen="home"]').click();
    await page.locator('.tab-item[data-screen="settings"]').click();
    await page.locator('[data-action="pair"]').click();
    await page.locator(`[data-reconnect="${desktopId}"]`).waitFor();
    await page.locator(`[data-reconnect="${desktopId}"]`).click();
    await page.getByRole("heading", { name: "Orbit", exact: true }).waitFor();
    assert.ok(relay.received.filter((message) => message.type === "hello").length >= 2);
  } finally {
    await browser.close();
    await relay.close();
  }
});

test("PWA shell opens from cache when the network is offline", { timeout: 60000 }, async () => {
  const relay = new MockRelay();
  const baseUrl = await relay.listen();
  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });
  try {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const page = await context.newPage();
    await page.goto(baseUrl);
    await page.evaluate(() => navigator.serviceWorker.ready);
    await page.reload();
    assert.ok(await page.evaluate(() => Boolean(navigator.serviceWorker.controller)));
    await context.setOffline(true);
    await page.goto(`${baseUrl}/pair`);
    await page.getByRole("heading", { name: "Orbit Remoto" }).waitFor();
    await context.setOffline(false);
  } finally {
    await browser.close();
    await relay.close();
  }
});

test("PWA offers notifications, subscribes with the relay VAPID key and registers it", { timeout: 60000 }, async () => {
  const relay = new MockRelay();
  const baseUrl = await relay.listen();
  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });
  try {
    const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      isMobile: true,
      hasTouch: true,
    });
    await context.addInitScript(() => {
      // Mock the browser push stack: no real push service in headless tests.
      window.__push = { subscribeCalls: [], unsubscribed: 0 };
      let permission = "default";
      Object.defineProperty(Notification, "permission", { get: () => permission, configurable: true });
      Notification.requestPermission = async () => { permission = "granted"; return permission; };
      let current = null;
      PushManager.prototype.getSubscription = async () => current;
      PushManager.prototype.subscribe = async function subscribe(options) {
        window.__push.subscribeCalls.push({
          userVisibleOnly: options.userVisibleOnly,
          key: Array.from(new Uint8Array(options.applicationServerKey)),
        });
        current = {
          endpoint: "https://push.example.test/send/abc",
          options: { applicationServerKey: options.applicationServerKey },
          toJSON: () => ({
            endpoint: "https://push.example.test/send/abc",
            keys: { p256dh: "B".repeat(87), auth: "a".repeat(22) },
          }),
          unsubscribe: async () => { window.__push.unsubscribed += 1; current = null; return true; },
        };
        return current;
      };
    });
    const page = await context.newPage();
    page.setDefaultTimeout(5000);
    await page.goto(baseUrl);
    await page.evaluate(async (savedIdentity) => {
      const database = await new Promise((resolveDb, rejectDb) => {
        const request = indexedDB.open("orbit-remote", 1);
        request.onupgradeneeded = () => request.result.createObjectStore("records", { keyPath: "key" });
        request.onsuccess = () => resolveDb(request.result);
        request.onerror = () => rejectDb(request.error);
      });
      await new Promise((resolveTx, rejectTx) => {
        const tx = database.transaction("records", "readwrite");
        tx.objectStore("records").put({ key: "identity", value: savedIdentity });
        tx.oncomplete = resolveTx;
        tx.onerror = () => rejectTx(tx.error);
      });
      database.close();
    }, { secret: b64url(deviceSecret), publicKey: b64url(devicePublic), id: deviceId });

    const pairingUrl = `${baseUrl}/pair#v=1&code=${encodeURIComponent(code)}&dpk=${encodeURIComponent(b64url(desktopPublic))}&ps=${encodeURIComponent(b64url(pairingSecret))}`;
    await page.goto(pairingUrl);
    await page.getByRole("button", { name: "Conectar", exact: true }).click();
    await page.getByRole("heading", { name: "Orbit", exact: true }).waitFor();

    await page.locator('.tab-item[data-screen="settings"]').click();
    // Button only shows because PushManager exists; nothing is sent before the click.
    const enable = page.getByRole("button", { name: "Ativar notificações" });
    await enable.waitFor();
    assert.equal(relay.pushFrames.length, 0);
    await enable.click();

    await page.getByRole("button", { name: "Notificações ativas" }).waitFor();
    for (let attempt = 0; attempt < 100 && !relay.pushFrames.length; attempt += 1) {
      await new Promise((resolveWait) => setTimeout(resolveWait, 50));
    }
    assert.equal(relay.pushFrames.length, 1);
    assert.deepEqual(relay.pushFrames[0], {
      type: "register_push",
      subscription: {
        endpoint: "https://push.example.test/send/abc",
        p256dh: "B".repeat(87),
        auth: "a".repeat(22),
      },
    });
    const calls = await page.evaluate(() => window.__push.subscribeCalls);
    assert.equal(calls.length, 1);
    assert.equal(calls[0].userVisibleOnly, true);
    assert.deepEqual(calls[0].key, Array.from(vapidPublic));

  } finally {
    await browser.close();
    await relay.close();
  }
});

test("service worker shows a generic notification on push", { timeout: 60000 }, async () => {
  const relay = new MockRelay();
  const baseUrl = await relay.listen();
  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });
  try {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const page = await context.newPage();
    await page.goto(baseUrl);
    await page.evaluate(() => navigator.serviceWorker.ready);
    const worker = context.serviceWorkers()[0] ?? await context.waitForEvent("serviceworker");
    const shown = await worker.evaluate(async () => {
      const calls = [];
      const original = self.registration.showNotification.bind(self.registration);
      self.registration.showNotification = async (title, options) => { calls.push({ title, options }); };
      self.dispatchEvent(Object.assign(new Event("push"), { waitUntil: (promise) => promise, data: null }));
      await new Promise((resolveWait) => setTimeout(resolveWait, 50));
      self.registration.showNotification = original;
      return calls;
    });
    assert.equal(shown.length, 1);
    assert.equal(shown[0].title, "Orbit Remoto");
    assert.equal(shown[0].options.body, "Uma sessão do seu desktop precisa de você");
    assert.equal(shown[0].options.tag, "orbit-remote");
    assert.equal(shown[0].options.icon, "./icon-192.png");
    assert.equal(shown[0].options.data.url, "/index.html");
    const caches = await page.evaluate(() => caches.keys());
    assert.ok(caches.includes("orbit-remote-shell-v3"));
  } finally {
    await browser.close();
    await relay.close();
  }
});

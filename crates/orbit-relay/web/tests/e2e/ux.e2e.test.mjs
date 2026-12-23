import assert from "node:assert/strict";
import { createECDH, createHash } from "node:crypto";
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
    this.parts = [];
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
      // Chromium splits large messages: opcode 0 continues the previous frame.
      if (opcode === 0x1 || opcode === 0x0) {
        this.parts.push(payload);
        if (first & 0x80) this.onText(Buffer.concat(this.parts.splice(0)).toString("utf8"));
      }
    }
  }
}

class MockRelay {
  constructor() {
    this.received = [];
    this.pushFrames = [];
    this.orchestratorRuns = null;
    this.capabilities = null;
    this.sessions = null;
    this.files = new Map();
    this.queue = null;
    this.git = null;
    this.holdUploads = false;
    this.heldUploads = [];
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
        ".mjs": "text/javascript; charset=utf-8",
        ".css": "text/css; charset=utf-8",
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
      if (remote.type === "hello" && this.capabilities) {
        this.sendRemote({ type: "hello", version: 2, device_name: "orbit-server", capabilities: this.capabilities });
      }
      if (remote.type === "open_shell") {
        this.sendRemote({
          type: "workspaces",
          workspaces: [{
            id: remote.workspace_id,
            name: "orbit",
            path: "/workspace/orbit",
            sessions: [
              { id: "session-1", title: "Terminal · bash", kind: "shell", status: "idle" },
              { id: "session-3", title: "Shell 3", kind: "shell", status: "idle" },
            ],
          }],
        });
        this.sendRemote({ type: "session_opened", session_id: "session-3" });
      }
      if (remote.type === "upload_chunk") {
        if (this.holdUploads) this.heldUploads.push(remote);
        else this.saveChunk(remote);
      }
      if (this.queue) this.serveQueue(remote);
      if (this.git && remote.type === "git_status") {
        this.sendRemote({ type: "git_status_result", workspace_id: remote.workspace_id, is_repo: true, branch: "main", staged: [], unstaged: [], untracked: [], conflicted: [], ...this.git.status });
      }
      if (this.git && remote.type === "list_worktrees") {
        this.sendRemote({ type: "worktrees_result", workspace_id: remote.workspace_id, base: "main", worktrees: this.git.worktrees });
      }
      if (this.git && remote.type === "git_diff") {
        this.sendRemote({ type: "git_diff_result", workspace_id: remote.workspace_id, path: remote.path, side: remote.side, additions: 1, deletions: 1, lines: this.git.lines });
      }
      if (remote.type === "list_workspaces") {
        this.sendRemote({
          type: "workspaces",
          workspaces: [{
            id: "workspace-1",
            name: "orbit",
            path: "/workspace/orbit",
            sessions: this.sessions ?? [{
              id: "session-1",
              title: "Terminal · bash",
              kind: "shell",
              status: "idle",
            }],
          }],
        });
      }
      if (remote.type === "start_terminal") {
        this.sendRemote({
          type: "workspaces",
          workspaces: [{
            id: remote.workspace_id,
            name: "orbit",
            path: "/workspace/orbit",
            sessions: [
              { id: "session-1", title: "Terminal · bash", kind: "shell", status: "idle" },
              { id: "session-2", title: "Shell 2", kind: "shell", status: "idle" },
            ],
          }],
        });
        this.sendRemote({ type: "session_started", session_id: "session-2" });
      }
      if (remote.type === "list_orchestrator_runs" && this.orchestratorRuns) {
        this.sendRemote({ type: "orchestrator_runs", runs: this.orchestratorRuns });
      }
    }
  }

  /** Same rule as the desktop: a request id counts once. */
  serveQueue(remote) {
    const { queue } = this;
    if (remote.type === "queue_add") {
      if (!queue.seen.has(remote.request_id)) {
        queue.seen.add(remote.request_id);
        queue.tasks.push({ id: queue.tasks.length + 1, workspace_id: remote.workspace_id, text: remote.text, target: remote.target, state: "waiting" });
      }
      this.sendRemote({ type: "queue_added", request_id: remote.request_id });
    } else if (remote.type === "queue_remove") {
      queue.tasks = queue.tasks.filter((task) => task.id !== remote.id);
    } else if (remote.type === "queue_pause") {
      queue.pause = remote.paused ? "asked" : undefined;
    } else if (remote.type !== "watch_queue") {
      return;
    }
    this.sendRemote({ type: "queue_state", tasks: queue.tasks, agents: queue.agents, pause: queue.pause });
  }

  /** Same rule as the desktop: only the next piece counts, and the answer says how much it has. */
  saveChunk({ upload_id: id, name, size, offset, data }) {
    const file = this.files.get(id) ?? { name, bytes: Buffer.alloc(0) };
    if (offset === file.bytes.length) {
      file.bytes = Buffer.concat([file.bytes, Buffer.from(data, "base64")]);
      this.files.set(id, file);
    }
    this.sendRemote({ type: "upload_progress", upload_id: id, received: file.bytes.length, done: file.bytes.length === size });
  }

  releaseUploads() {
    this.holdUploads = false;
    this.heldUploads.splice(0).forEach((chunk) => this.saveChunk(chunk));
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

import { writeFileSync } from "node:fs";
test("ux", { timeout: 170000 }, async () => {
  const relay = new MockRelay();
  relay.capabilities = ["queue", "worktrees", "uploads", "push", "approvals"];
  relay.sessions = [
    { id: "session-0", title: "bash: orbit", kind: "shell", status: "idle" },
    { id: "session-1", title: "claude", kind: "agent", status: "running" },
    { id: "session-2", title: "Rodar os testes", kind: "agent", status: "awaiting_approval" },
    { id: "session-3", title: "Atualizar o README", kind: "agent", status: "awaiting_input", finished: true },
    { id: "session-4", title: "Escolher o banco", kind: "agent", status: "awaiting_input" },
  ];
  relay.queue = { seen: new Set(), agents: [1, 2, 3, 4].map((n) => ({ session_id: `session-${n}`, workspace_id: "workspace-1", title: "claude", hold: n === 1 ? "working" : undefined })), tasks: [] };
  relay.git = { status: {}, worktrees: [], lines: [] };
  const baseUrl = await relay.listen();
  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });
  const context = await browser.newContext({ locale: process.env.LOC ?? "pt-BR", viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: "dark" });
  const page = await context.newPage(); page.setDefaultTimeout(4000);
  let n = 0;
  const shot = async (name) => { await page.waitForTimeout(500); console.log(`SHOT ${String(++n).padStart(2, "0")}-${name}`); const b = await page.screenshot({ type: "jpeg", quality: 70 }); for (const l of b.toString("base64").match(/.{1,4000}/g)) console.log(l); console.log("ENDSHOT"); };
  const step = async (name, f) => { try { await f(); } catch (e) { console.log("FAIL", name, String(e).split("\n")[0]); } await shot(name); };
  await page.goto(baseUrl); await pairPhone(page, baseUrl); await shot("inicio");
  relay.sendRemote({ type: "agent_status", session_id: "session-1", status: "running", title: "Corrigir o login" });
  await step("projeto", () => page.locator('[data-project="workspace-1"]').click());
  await context.setOffline(true); relay.peer.close(); await page.waitForTimeout(2600); await shot("projeto-sem-conexao");
  await step("terminal-sem-conexao", () => page.locator('[data-session="session-1"]').first().click());
  await step("inicio-sem-conexao", async () => { await page.locator('.term-head .icon-button').first().click(); await page.locator('[data-screen="home"]').first().click(); });
  await browser.close();
});

import assert from "node:assert/strict";
import test from "node:test";

import { decodeBase64 } from "../crypto.js";
import { CHUNK_BYTES, MAX_FILE_BYTES, Uploads, photoSize, renderUploads, uploadPercent } from "../uploads.js";

/** A host that keeps pieces like the desktop does; `lose` drops messages on the way. */
function fakeHost() {
  const host = { files: new Map(), log: [], online: true, lose: () => false, uploads: null };
  let clock = 0;
  host.wait = (ms) => { clock += ms; };
  host.uploads = new Uploads({
    now: () => clock,
    newId: () => `u${host.log.length}-${host.files.size}`,
    send: (message) => {
      if (!host.online) return false;
      host.log.push(message);
      if (!host.lose(message)) queueMicrotask(() => host.receive(message));
      return true;
    },
  });
  host.receive = (message) => {
    if (message.type === "upload_cancel") { host.files.delete(message.upload_id); return; }
    const file = host.files.get(message.upload_id) ?? { bytes: [], size: message.size, name: message.name };
    const data = decodeBase64(message.data);
    if (message.offset === file.bytes.length && data.length) {
      for (const byte of data) file.bytes.push(byte);
      host.files.set(message.upload_id, file);
    }
    host.uploads.onProgress({
      upload_id: message.upload_id,
      received: file.bytes.length,
      done: file.bytes.length === file.size,
    });
  };
  return host;
}

const content = (size) => Uint8Array.from({ length: size }, (_, index) => (index * 7) % 251);
const add = (host, bytes, name = "erro.png") =>
  host.uploads.add("s1", name, async () => ({ blob: new Blob([bytes]), name, thumb: "" }));
const settle = async (ready) => {
  for (let i = 0; i < 400 && !ready(); i += 1) await new Promise((done) => setTimeout(done, 2));
  assert.ok(ready(), "não terminou");
};

test("a file goes in pieces that fit a relay frame and arrives whole", async () => {
  const host = fakeHost();
  const bytes = content(CHUNK_BYTES * 3 + 17);
  await add(host, bytes);
  await settle(() => !host.uploads.sending("s1"));
  const [file] = host.files.values();
  assert.deepEqual(Uint8Array.from(file.bytes), bytes);
  assert.equal(host.log.length, 4);
  for (const message of host.log) {
    // Encrypted and in base64 again it grows by a third; the relay closes above 256 KiB.
    assert.ok(JSON.stringify(message).length * 4 / 3 + 1024 < 256 * 1024);
  }
  const [item] = host.uploads.of("s1");
  assert.equal(uploadPercent(item), 100);
  assert.deepEqual(host.uploads.take("s1"), [item.id]);
  assert.equal(host.uploads.of("s1").length, 0);
});

test("a lost piece and a dropped connection resume where the host stopped", async () => {
  const host = fakeHost();
  const bytes = content(CHUNK_BYTES * 4);
  let lost = 0;
  host.lose = (message) => message.offset === CHUNK_BYTES && lost++ === 0;
  await add(host, bytes);
  await settle(() => !host.uploads.sending("s1"));
  assert.deepEqual(Uint8Array.from([...host.files.values()][0].bytes), bytes);

  const other = fakeHost();
  other.lose = (message) => { if (message.offset >= CHUNK_BYTES) other.online = false; return !other.online; };
  await add(other, bytes);
  await settle(() => !other.online);
  assert.ok(other.uploads.sending("s1"));
  other.lose = () => false;
  other.online = true;
  other.uploads.resume();
  await settle(() => !other.uploads.sending("s1"));
  assert.deepEqual(Uint8Array.from([...other.files.values()][0].bytes), bytes);
});

test("silence makes it ask again, and a host that forgot the file gets it from the start", async () => {
  const host = fakeHost();
  const bytes = content(CHUNK_BYTES * 2);
  host.lose = () => true;
  await add(host, bytes);
  host.uploads.tick();
  assert.equal(host.log.filter((message) => message.data === "").length, 0);
  host.wait(9000);
  host.lose = () => false;
  host.uploads.tick();
  await settle(() => !host.uploads.sending("s1"));
  assert.equal([...host.files.values()][0].bytes.length, bytes.length);
});

test("a host that never takes the piece ends in an error that can be retried", async () => {
  const host = fakeHost();
  const receive = host.receive;
  host.receive = (message) => host.uploads.onProgress({ upload_id: message.upload_id, received: 0 });
  await add(host, content(10));
  await settle(() => host.uploads.failed("s1"));
  assert.ok(host.log.length < 20);
  host.receive = receive;
  host.uploads.retry(host.uploads.of("s1")[0].id);
  await settle(() => !host.uploads.sending("s1"));
  assert.ok(!host.uploads.failed("s1"));
});

test("empty, too large and refused files say why and are never sent", async () => {
  const host = fakeHost();
  await add(host, content(0));
  await host.uploads.add("s1", "video.mp4", async () => ({ blob: { size: MAX_FILE_BYTES + 1 } }));
  await host.uploads.add("s1", "x", async () => { throw new Error("gone"); });
  assert.deepEqual(host.uploads.of("s1").map((item) => item.error), ["Arquivo vazio", "Passa de 20 MB", "Não consegui ler o arquivo"]);
  assert.equal(host.log.length, 0);
  host.uploads.of("s1").forEach((item) => host.uploads.remove(item.id));
  assert.equal(host.uploads.of("s1").length, 0);

  host.receive = (message) => host.uploads.onFailed({ upload_id: message.upload_id, code: "disk" });
  await add(host, content(5));
  await settle(() => host.uploads.failed("s1"));
  assert.equal(host.uploads.of("s1")[0].error, "O computador não conseguiu salvar");
});

test("only big photos are redrawn, and names are escaped", () => {
  assert.equal(photoSize({ type: "image/png", size: 300_000 }, 1170, 2532 / 2), null);
  assert.deepEqual(photoSize({ type: "image/jpeg", size: 4_000_000 }, 4032, 3024), { width: 2400, height: 1800 });
  assert.deepEqual(photoSize({ type: "image/heic", size: 900_000 }, 1200, 900), { width: 1200, height: 900 });
  const escapeHtml = (value) => value.replaceAll("<", "&lt;").replaceAll('"', "&quot;");
  const html = renderUploads([{ id: "a", name: '<img src=x onerror="1">.png', size: 10, acked: 5, blob: {} }], { escapeHtml, icon: () => "" });
  assert.ok(!html.includes("<img src=x"));
  assert.match(html, /50%/);
});

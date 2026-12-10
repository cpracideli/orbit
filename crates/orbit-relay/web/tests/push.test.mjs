import assert from "node:assert/strict";
import test from "node:test";

import {
  base64UrlToBytes,
  pushSupported,
  registerFrame,
  relayHttpBase,
  sameKey,
} from "../push.js";

test("pushSupported needs service worker, PushManager and Notification", () => {
  const full = { navigator: { serviceWorker: {} }, PushManager: {}, Notification: {} };
  assert.equal(pushSupported(full), true);
  const noPush = { navigator: { serviceWorker: {} }, Notification: {} };
  assert.equal(pushSupported(noPush), false);
  assert.equal(pushSupported({ navigator: {}, PushManager: {}, Notification: {} }), false);
  assert.equal(pushSupported(null), false);
});

test("base64url decoding and key comparison", () => {
  const bytes = base64UrlToBytes("BAUG-_8");
  assert.deepEqual(Array.from(bytes), [4, 5, 6, 251, 255]);
  assert.equal(sameKey(bytes.buffer, new Uint8Array([4, 5, 6, 251, 255])), true);
  assert.equal(sameKey(bytes.buffer, new Uint8Array([4, 5, 6])), false);
  assert.equal(sameKey(null, bytes), false);
});

test("relayHttpBase maps ws(s) and http(s) relay URLs to an origin", () => {
  assert.equal(relayHttpBase("wss://relay.example.com/ws/device"), "https://relay.example.com");
  assert.equal(relayHttpBase("ws://127.0.0.1:8787/ws/device?x=1"), "http://127.0.0.1:8787");
  assert.equal(relayHttpBase("https://relay.example.com/path/"), "https://relay.example.com");
});

test("registerFrame matches the relay wire format and rejects incomplete subscriptions", () => {
  const sub = { toJSON: () => ({ endpoint: "https://p/x", keys: { p256dh: "k", auth: "a" } }) };
  assert.deepEqual(registerFrame(sub), {
    type: "register_push",
    subscription: { endpoint: "https://p/x", p256dh: "k", auth: "a" },
  });
  assert.throws(() => registerFrame({ endpoint: "https://p/x", keys: {} }));
});

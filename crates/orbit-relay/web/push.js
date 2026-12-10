// Web Push helpers for the Orbit Remote PWA. Pure functions (no DOM access
// beyond the objects passed in) so they can be unit-tested under Node.

/** True when this browser can subscribe to Web Push. */
export function pushSupported(win) {
  return Boolean(
    win
    && "serviceWorker" in (win.navigator ?? {})
    && "PushManager" in win
    && "Notification" in win,
  );
}

/** Decodes base64url (padding optional) into bytes. */
export function base64UrlToBytes(value) {
  const normalized = String(value).replace(/-/g, "+").replace(/_/g, "/");
  const padded = normalized + "=".repeat((4 - (normalized.length % 4)) % 4);
  const binary = atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  return bytes;
}

/** HTTP(S) origin of a relay URL given as http(s):// or ws(s)://. */
export function relayHttpBase(relayUrl) {
  const url = new URL(relayUrl);
  url.protocol = url.protocol === "https:" || url.protocol === "wss:" ? "https:" : "http:";
  url.pathname = "";
  url.search = "";
  url.hash = "";
  return url.origin;
}

/** True when a subscription's applicationServerKey equals `expected` bytes. */
export function sameKey(actual, expected) {
  if (!actual) return false;
  const left = new Uint8Array(actual instanceof ArrayBuffer ? actual : actual.buffer ?? actual);
  if (left.length !== expected.length) return false;
  return left.every((byte, index) => byte === expected[index]);
}

/** Builds the `register_push` wire frame from a PushSubscription. */
export function registerFrame(subscription) {
  const json = typeof subscription.toJSON === "function" ? subscription.toJSON() : subscription;
  const keys = json.keys ?? {};
  if (!json.endpoint || !keys.p256dh || !keys.auth) {
    throw new Error("Inscrição push incompleta.");
  }
  return {
    type: "register_push",
    subscription: { endpoint: json.endpoint, p256dh: keys.p256dh, auth: keys.auth },
  };
}

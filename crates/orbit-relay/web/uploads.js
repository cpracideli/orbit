// Photos and files sent from the phone to a session: split in pieces, sent through the
// encrypted channel and resumed where the host stopped when the connection drops.
import { encodeBase64 } from "./crypto.js";
import { t } from "./i18n.js";

/** Raw bytes per piece. In base64, encrypted and in base64 again it fits a 256 KiB relay frame. */
export const CHUNK_BYTES = 96 * 1024;
/** Same limit as the host (`MAX_UPLOAD_BYTES`). */
export const MAX_FILE_BYTES = 20 * 1024 * 1024;
export const MAX_FILES = 6;
/** Pieces on the way before the host answers. */
const WINDOW = 2;
/** Without an answer for this long, ask the host what it has. */
const STALL_MS = 8000;
const MAX_STALLS = 6;
/** Photos above this are re-encoded: agents shrink bigger ones anyway. */
const PHOTO_BYTES = 1.5 * 1024 * 1024;
const PHOTO_SIDE = 2400;

const FAILURES = {
  size: t("Passa de 20 MB"),
  busy: t("Muitos arquivos ao mesmo tempo"),
  disk: t("O computador não conseguiu salvar"),
  invalid: t("O envio falhou"),
};

export function uploadError(code) {
  return FAILURES[code] ?? FAILURES.invalid;
}

/** Files waiting in the message box, across sessions. `send` delivers one message to the host
 *  and returns false when offline; `changed` runs whenever what the screen shows changes. */
export class Uploads {
  constructor({ send, changed = () => {}, now = () => Date.now(), newId = () => crypto.randomUUID() }) {
    this.send = send;
    this.changed = changed;
    this.now = now;
    this.newId = newId;
    this.items = [];
  }

  of(sessionId) {
    return this.items.filter((item) => item.sessionId === sessionId);
  }

  /** Still on its way, not failed. */
  sending(sessionId) {
    return this.of(sessionId).some((item) => !item.done && !item.error);
  }

  failed(sessionId) {
    return this.of(sessionId).some((item) => item.error);
  }

  get active() {
    return this.items.some((item) => !item.done && !item.error && item.blob);
  }

  /** Puts a file in the message box at once; `load` prepares it (shrinks a photo) and gives
   *  `{ blob, name, thumb }`. */
  async add(sessionId, name, load) {
    const item = {
      id: this.newId(), sessionId, name, blob: null, size: 0, thumb: "",
      acked: 0, sent: 0, pumping: false, stalls: 0, heard: this.now(), done: false, error: "",
    };
    this.items.push(item);
    this.changed();
    try {
      const { blob, name: finalName, thumb } = await load();
      item.blob = blob;
      item.size = blob.size;
      item.name = finalName ?? name;
      item.thumb = thumb ?? "";
      if (!blob.size) item.error = t("Arquivo vazio");
      else if (blob.size > MAX_FILE_BYTES) item.error = uploadError("size");
      // Trying again would end the same way.
      if (item.error) item.blob = null;
    } catch {
      item.error = t("Não consegui ler o arquivo");
    }
    if (!this.items.includes(item)) return;
    this.changed();
    item.heard = this.now();
    await this.pump(item);
  }

  async pump(item) {
    if (item.pumping || item.error || item.done || !item.blob) return;
    item.pumping = true;
    try {
      while (item.sent < item.size && item.sent - item.acked < WINDOW * CHUNK_BYTES) {
        const offset = item.sent;
        const end = Math.min(offset + CHUNK_BYTES, item.size);
        const bytes = new Uint8Array(await item.blob.slice(offset, end).arrayBuffer());
        // Removed, failed or rewound while the piece was being read.
        if (!this.items.includes(item) || item.error || item.done) return;
        if (item.sent !== offset) continue;
        if (!this.piece(item, offset, encodeBase64(bytes))) return;
        item.sent = end;
      }
    } catch {
      this.fail(item, t("Não consegui ler o arquivo"));
    } finally {
      item.pumping = false;
    }
  }

  piece(item, offset, data) {
    return this.send({ type: "upload_chunk", upload_id: item.id, name: item.name, size: item.size, offset, data });
  }

  onProgress(message) {
    const item = this.items.find((entry) => entry.id === message.upload_id);
    if (!item || item.done) return;
    const received = Number(message.received) || 0;
    item.heard = this.now();
    if (message.done) {
      item.acked = item.size;
      item.done = true;
      item.blob = null;
      this.changed();
      return;
    }
    if (received > item.acked) {
      item.stalls = 0;
    } else {
      // The host did not take the last piece: go on from what it has.
      item.stalls += 1;
      if (item.stalls > MAX_STALLS) {
        this.fail(item, uploadError("invalid"));
        return;
      }
      item.sent = received;
    }
    item.acked = received;
    item.sent = Math.max(item.sent, received);
    this.changed();
    return this.pump(item);
  }

  onFailed(message) {
    const item = this.items.find((entry) => entry.id === message.upload_id);
    if (item && !item.done) this.fail(item, uploadError(message.code));
  }

  fail(item, text) {
    item.error = text;
    this.changed();
  }

  retry(id) {
    const item = this.items.find((entry) => entry.id === id);
    if (!item?.error || !item.blob) return;
    Object.assign(item, { error: "", stalls: 0, acked: 0, sent: 0 });
    this.changed();
    this.ask(item);
  }

  /** Asks the host how much it has; the answer restarts the sending. */
  ask(item) {
    item.heard = this.now();
    this.piece(item, item.acked, "");
  }

  /** The connection is back. */
  resume() {
    for (const item of this.items) {
      if (item.blob && !item.done && !item.error) this.ask(item);
    }
  }

  /** Call every few seconds while `active`. */
  tick() {
    for (const item of this.items) {
      if (item.blob && !item.done && !item.error && this.now() - item.heard > STALL_MS) this.ask(item);
    }
  }

  remove(id) {
    const item = this.items.find((entry) => entry.id === id);
    if (!item) return;
    this.items = this.items.filter((entry) => entry !== item);
    this.send({ type: "upload_cancel", upload_id: id });
    release(item);
    this.changed();
  }

  /** Takes the files out of the message box to go in a message. Returns their ids. */
  take(sessionId) {
    const items = this.of(sessionId);
    this.items = this.items.filter((item) => item.sessionId !== sessionId);
    items.forEach(release);
    this.changed();
    return items.map((item) => item.id);
  }

  /** Another computer: these files are not there. */
  clear() {
    this.items.forEach(release);
    this.items = [];
  }
}

function release(item) {
  if (item.thumb) URL.revokeObjectURL(item.thumb);
}

/** 0 to 100, never 100 before the host has it all. */
export function uploadPercent(item) {
  if (item.done) return 100;
  return item.size ? Math.min(99, Math.floor((item.acked / item.size) * 100)) : 0;
}

/** Size a photo is redrawn at, or null when it can go as it is. */
export function photoSize({ type = "", size = 0 }, width, height) {
  const side = Math.max(width, height);
  const unreadable = /hei[cf]/i.test(type);
  if (!side || (size <= PHOTO_BYTES && side <= PHOTO_SIDE && !unreadable)) return null;
  const scale = Math.min(1, PHOTO_SIDE / side);
  return { width: Math.round(width * scale), height: Math.round(height * scale) };
}

/** Browser only: makes a photo small enough to travel fast and still be readable. */
export async function preparePhoto(file) {
  const original = { blob: file, name: file.name || "foto.jpg", thumb: "" };
  if (!file.type.startsWith("image/") || /svg|gif/.test(file.type)) return original;
  original.thumb = URL.createObjectURL(file);
  const image = new Image();
  image.src = original.thumb;
  try {
    await image.decode();
  } catch {
    // The browser cannot read this format: it goes as it came, with no preview.
    URL.revokeObjectURL(original.thumb);
    return { ...original, thumb: "" };
  }
  const target = photoSize(file, image.naturalWidth, image.naturalHeight);
  if (!target) return original;
  const canvas = document.createElement("canvas");
  Object.assign(canvas, target);
  canvas.getContext("2d").drawImage(image, 0, 0, target.width, target.height);
  const blob = await new Promise((done) => canvas.toBlob(done, "image/jpeg", 0.86));
  if (!blob || (blob.size >= file.size && !/hei[cf]/i.test(file.type))) return original;
  return { blob, name: original.name.replace(/\.[^.]+$/, "") + ".jpg", thumb: original.thumb };
}

export function renderUploads(items, { escapeHtml, icon }) {
  return items.map((item) => {
    const state = item.error ? escapeHtml(item.error) : item.done ? t("Pronto") : item.blob ? `${uploadPercent(item)}%` : t("Preparando");
    const preview = item.thumb
      ? `<img src="${escapeHtml(item.thumb)}" alt="">`
      : `<span class="attach-file">${icon("file", "icon-sm")}</span>`;
    const label = `${preview}<span class="attach-copy"><strong>${escapeHtml(item.name)}</strong><small>${state}</small></span>`;
    return `<div class="attach${item.error ? " failed" : item.done ? " done" : ""}" data-upload="${escapeHtml(item.id)}">
      ${item.error && item.blob ? `<button type="button" class="attach-body" data-upload-retry="${escapeHtml(item.id)}" aria-label="${t("Tentar de novo: {0}", escapeHtml(item.name))}">${label}</button>` : `<span class="attach-body">${label}</span>`}
      <button type="button" class="attach-remove" data-upload-remove="${escapeHtml(item.id)}" aria-label="${t("Tirar {0}", escapeHtml(item.name))}">${icon("x", "icon-xs")}</button>
      ${item.done || item.error ? "" : `<span class="attach-bar" style="width:${uploadPercent(item)}%"></span>`}
    </div>`;
  }).join("");
}

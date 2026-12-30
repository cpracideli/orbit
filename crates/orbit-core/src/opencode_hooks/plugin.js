// Written by Orbit. Tells the Orbit tab what OpenCode is doing; changes nothing in OpenCode.
// `server` is the entry point of OpenCode 1 and `setup` the one of OpenCode 2.
const shared = (globalThis[Symbol.for("orbit.status")] ??= {
  url: process.env.ORBIT_HOOK_URL,
  token: process.env.ORBIT_HOOK_TOKEN,
  queue: Promise.resolve(),
  parents: new Map(), // session -> parent, or null for a conversation of the user
  running: new Set(),
  asks: new Map(), // open question -> session
  texts: new Map(), // session -> last text of the agent
});
// An `opencode` started by the agent itself must not speak for this tab.
delete process.env.ORBIT_HOOK_URL;
delete process.env.ORBIT_HOOK_TOKEN;

const clip = (text) => String(text ?? "").slice(0, 4000);
// At most what Orbit keeps; a longer text ends at a line or word so neither a character nor a secret is split.
const whole = (text) => {
  const raw = String(text ?? "");
  const limit = 256 * 1024;
  if (raw.length <= limit) return raw;
  const cut = raw.slice(0, limit + 1).replace(/[\ud800-\udbff]$/, "");
  const from = cut.length - 4096;
  const tail = cut.slice(from);
  const nl = tail.lastIndexOf("\n");
  const end = nl >= 0 ? nl : tail.search(/\s\S*$/);
  return cut.slice(0, from + Math.max(end, 0)).replace(/[\ud800-\udbff]$/, "").trimEnd();
};

async function post(event, session, extra) {
  const body = { hook_event_name: event, ...extra };
  if (session) body.session_id = session;
  try {
    await fetch(shared.url, {
      method: "POST",
      headers: { Authorization: `Bearer ${shared.token}`, "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal: AbortSignal.timeout(5000),
    });
  } catch {}
}

// One at a time, so that Orbit hears things in the order they happened.
const enqueue = (job) => (shared.queue = shared.queue.then(job).catch(() => {}));

function reporter(parentOf) {
  // Subagents run in child sessions, which must not end the request of the main one.
  const isChild = async (id) => {
    if (!shared.parents.has(id)) {
      const parent = await Promise.race([
        Promise.resolve().then(() => parentOf(id)).catch(() => null),
        new Promise((done) => setTimeout(done, 1000, null)),
      ]);
      shared.parents.set(id, parent ?? null);
    }
    return shared.parents.get(id) !== null;
  };
  const dropAsks = async (id) => {
    const had = shared.asks.size;
    for (const [ask, session] of shared.asks) if (session === id) shared.asks.delete(ask);
    if (had && !shared.asks.size) await post("DialogAnswered");
  };
  return {
    created: (id, parent) => shared.parents.set(id, parent ?? null),
    prompt: (id, text) =>
      enqueue(async () => {
        if (await isChild(id)) return;
        shared.running.add(id);
        shared.texts.delete(id);
        await post("UserPromptSubmit", id, { prompt: text });
      }),
    started: (id) =>
      enqueue(async () => {
        if (!(await isChild(id))) shared.running.add(id);
      }),
    said: (id, text) => void (text?.trim() && shared.texts.set(id, whole(text))),
    asked: (id, ask, kind, message) =>
      enqueue(async () => {
        shared.asks.set(ask, id);
        const from = (await isChild(id)) ? undefined : id;
        await post("Notification", from, { notification_type: kind, message: clip(message) });
      }),
    answered: (ask) =>
      enqueue(async () => {
        if (shared.asks.delete(ask) && !shared.asks.size) await post("DialogAnswered");
      }),
    // `how`: undefined for a normal end, a string for an error, null when the user stopped it.
    ended: (id, how) =>
      enqueue(async () => {
        await dropAsks(id);
        const last = shared.texts.get(id);
        shared.texts.delete(id);
        if ((await isChild(id)) || !shared.running.delete(id) || shared.running.size) return;
        if (how === null) return;
        const event = how === undefined ? "Stop" : "StopFailure";
        await post(event, id, { last_assistant_message: how ?? last });
      }),
  };
}

const errorText = (error) => clip(error?.data?.message ?? error?.message ?? error?.name ?? "");

async function server({ client }) {
  if (!shared.url) return {};
  const tell = reporter(async (id) => (await client.session.get({ path: { id } })).data?.parentID);
  const errors = new Map();
  return {
    "chat.message": async ({ sessionID }, { parts }) => {
      errors.delete(sessionID);
      const text = parts.filter((p) => p.type === "text" && !p.synthetic).map((p) => p.text);
      await tell.prompt(sessionID, text.join("\n"));
    },
    "experimental.text.complete": async ({ sessionID }, { text }) => tell.said(sessionID, text),
    event: async ({ event: { type, properties: p } }) => {
      if (type === "session.created") tell.created(p.info.id, p.info.parentID);
      else if (type === "session.status" && p.status.type === "busy") tell.started(p.sessionID);
      else if (type === "session.error" && p.sessionID)
        errors.set(p.sessionID, p.error?.name === "MessageAbortedError" ? null : errorText(p.error));
      else if (type === "session.status" && p.status.type === "idle") {
        tell.ended(p.sessionID, errors.get(p.sessionID));
        errors.delete(p.sessionID);
      } else if (type === "permission.asked")
        tell.asked(p.sessionID, p.id, "permission_prompt", [p.permission, ...(p.patterns ?? [])].join(" "));
      else if (type === "question.asked")
        tell.asked(p.sessionID, p.id, "elicitation_dialog", p.questions?.[0]?.question);
      else if (/^(permission|question)\.(replied|rejected)$/.test(type)) tell.answered(p.requestID);
    },
  };
}

function setup(ctx) {
  if (!shared.url) return;
  const tell = reporter(async (id) => (await ctx.session.get({ sessionID: id }))?.parentID);
  // One instance per folder, all hearing the same events: only the newest one speaks.
  const mine = (shared.owner = {});
  const handle = ({ type, data: d }) => {
    if (type === "session.created") tell.created(d.sessionID, d.parentID);
    else if (type === "session.inbox.enqueued" && d.item?.type === "user")
      tell.prompt(d.sessionID, d.item.payload?.text ?? "");
    else if (type === "session.execution.started") tell.started(d.sessionID);
    else if (type === "session.text.ended") tell.said(d.sessionID, d.text);
    else if (type === "session.execution.succeeded") tell.ended(d.sessionID);
    else if (type === "session.execution.failed") tell.ended(d.sessionID, errorText(d.error));
    else if (type === "session.execution.interrupted") tell.ended(d.sessionID, null);
    else if (type === "permission.asked")
      tell.asked(d.sessionID, d.id, "permission_prompt", d.message ?? [d.action, ...(d.resources ?? [])].join(" "));
    else if (type === "form.created")
      tell.asked(d.form.sessionID, d.form.id, "elicitation_dialog", d.form.title);
    else if (type === "permission.replied") tell.answered(d.requestID);
    else if (type === "form.replied" || type === "form.cancelled") tell.answered(d.id);
  };
  (async () => {
    for await (const event of ctx.event.subscribe({})) {
      if (shared.owner !== mine) return;
      try {
        handle(event);
      } catch {}
    }
  })().catch(() => {});
}

export default { id: "orbit-status", setup, server };

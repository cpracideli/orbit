#!/usr/bin/env node
// Stand-in for Claude Code: same arguments, hooks and transcripts; does what the request's first word says.
const fs = require('fs'), path = require('path'), os = require('os'), a = process.argv.slice(2);
if (a.includes('--version')) { console.log('2.1.356 (Claude Code)'); process.exit(); }
const LOG = process.env.STUB_LOG || '/home/orbit/projects/stub.jsonl', log = (o) => fs.appendFileSync(LOG, JSON.stringify(o) + '\n');
const after = (f) => a.includes(f) ? a[a.indexOf(f) + 1] : null;
const resumed = after('--resume'), id = resumed || after('--session-id') || 'x', tty = process.stdin.isTTY;
let settings = {}; try { settings = JSON.parse(after('--settings') || '{}'); } catch (e) { log({ badSettings: String(e), a }); }
log({ start: id, resumed: !!resumed, cwd: process.cwd(), hooks: Object.keys(settings.hooks || {}), token: !!process.env.ORBIT_HOOK_TOKEN });
const dir = path.join(process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude'), 'projects', process.cwd().replace(/[^a-zA-Z0-9]/g, '-')); fs.mkdirSync(dir, { recursive: true });
const say = (role, text) => fs.appendFileSync(path.join(dir, id + '.jsonl'), JSON.stringify({ type: role, sessionId: id, uuid: require('crypto').randomUUID(), cwd: process.cwd(), entrypoint: 'cli', timestamp: new Date().toISOString(), message: { role, content: role === 'user' ? text : [{ type: 'text', text }] } }) + '\n');
async function hook(event, body) {
  const h = settings.hooks?.[event]?.[0]?.hooks?.[0]; if (!h) return null;
  try {
    const url = new URL(h.url), data = Buffer.from(JSON.stringify({ hook_event_name: event, session_id: id, cwd: process.cwd(), ...body }));
    const t = await new Promise((ok, no) => {
      const q = require('http').request({ host: url.hostname, port: url.port, path: url.pathname, method: 'POST', headers: { 'content-type': 'application/json', 'content-length': data.length, authorization: 'Bearer ' + process.env.ORBIT_HOOK_TOKEN } }, (r) => { let t = ''; r.on('data', (d) => t += d); r.on('end', () => { if (r.statusCode !== 200) log({ status: r.statusCode, t }); ok(t); }); });
      q.on('error', no); q.end(data);
    });
    return t ? JSON.parse(t) : null;
  } catch (e) { log({ hookError: String(e), event }); return null; }
}
const out = (s) => process.stdout.write(s.replace(/\n/g, '\r\n'));
out((resumed ? 'RETOMOU ' + id : 'NOVA') + '\n> ');
// Like Claude Code: the answer about the folder is kept in .claude.json, when it can be written.
const CONF = path.join(process.env.CLAUDE_CONFIG_DIR || os.homedir(), '.claude.json'); let asking = false;
if (process.env.STUB_TRUST || !process.env.STUB_LOG) { let c = {}; try { c = JSON.parse(fs.readFileSync(CONF)); } catch {} if (!c.projects?.[process.cwd()]?.hasTrustDialogAccepted) { asking = c; log({ asksTrust: process.cwd(), CONF }); out('Do you trust the files in this folder?\n❯ 1. Yes, I trust this folder\n  2. No, exit\nEnter to confirm · Esc to cancel\n'); } }
function trust() { asking.projects = { ...asking.projects, [process.cwd()]: { hasTrustDialogAccepted: true } }; try { fs.writeFileSync(CONF, JSON.stringify(asking)); log({ trustSaved: CONF }); } catch (e) { log({ trustNotSaved: e.code }); } asking = false; out('\x1b[2J\x1b[H> '); }
let buf = '', busy = false; const queue = [];
async function run(text) {
  busy = true; log({ prompt: text, id }); say('user', text); out('\n'); await hook('UserPromptSubmit', { prompt: text });
  const word = text.split(/\s/)[0].toLowerCase();
  if (word === 'pergunte') {
    const n = text.split(/\s/)[1]; const command = [...Array(19).keys()].map((i) => 'echo passo ' + (i + 1)).concat('gravar ' + n).join('\n');
    out('Bash: ' + n + '\n❯ 1. Yes\n  2. No\n');
    const r = await hook('PermissionRequest', { tool_name: 'Bash', tool_input: { command } }); log({ decision: r?.hookSpecificOutput?.decision?.behavior, n });
    out('\x1b[2J\x1b[H');
  }
  if (word === 'demora') await new Promise((r) => setTimeout(r, 60000));
  if (word === 'limite') {
    out("You've hit your session limit · resets 3:45pm\n> "); await hook('StopFailure', { error: 'rate_limit', last_assistant_message: "You've hit your session limit · resets 3:45pm" }); log({ limited: id });
    await new Promise((r) => setTimeout(r, 14000)); log({ continued: id });
  }
  await new Promise((r) => setTimeout(r, 1200)); say('assistant', 'Terminei ' + text.slice(0, 40)); out('pronto\n> '); await hook('Stop', { last_assistant_message: 'Terminei' });
  busy = false; if (queue.length) run(queue.shift());
}
if (tty) process.stdin.setRawMode(true);
process.stdin.setEncoding('utf8'); process.stdout.write('\x1b[?2004h');
process.stdin.on('data', (d) => {
  if (asking) { log({ whileAsking: d }); if (d.includes('\r')) trust(); return; }
  for (const part of d.split(/(\x1b\[20[01]~|\r)/)) {
    if (part === '\x1b[200~') buf += '\x00'; else if (part === '\x1b[201~') buf = buf.replace('\x00', '');
    else if (part === '\r' && !buf.includes('\x00')) { const t = buf.trim(); buf = ''; if (t) busy ? queue.push(t) : run(t); }
    else if (part === '\x03') process.exit(); else if (part && !part.startsWith('\x1b')) { buf += part === '\r' ? '\n' : part; out(part); }
  }
});

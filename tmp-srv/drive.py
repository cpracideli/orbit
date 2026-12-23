"""Real orbit-server + relay + a test phone. drive.py <mode local|systemd> <server> <relay> <phone> [old server] """
import json, os, pathlib, re, shutil, subprocess, sys, threading, time
mode, server, relay, phone = sys.argv[1:5]; old = sys.argv[5] if len(sys.argv) > 5 else None; HERE = pathlib.Path(__file__).resolve().parent; fails = []
def ok(n, c, x=''): print(('ok   ' if c else 'FAIL ') + n, '' if c else json.dumps(x, default=str)[:1500], flush=True); c or fails.append(n); return c
def sh(c, check=False, **k): r = subprocess.run(c, shell=True, capture_output=True, text=True, **k); (check and r.returncode) and print('sh', c, r.stdout, r.stderr); return (r.stdout + r.stderr).strip()
def until(f, s=25):
    e = time.time() + s
    while time.time() < e:
        try:
            if f(): return True
        except Exception as x: until.err = x
        time.sleep(.2)
    return False
U = 'http://127.0.0.1:8787'; proj = pathlib.Path('/home/orbit/projects/loja'); LOG = pathlib.Path('/home/orbit/projects/stub.jsonl'); STATE = '/var/lib/orbit-server'; SOCK = '/run/orbit-server/orbit-server.sock'
web = os.environ['WEB']; subprocess.Popen([relay], env={**os.environ, 'ORBIT_RELAY_BIND': '127.0.0.1:8787', 'ORBIT_RELAY_PUBLIC_URL': U, 'ORBIT_RELAY_WEB_DIR': web}, stdout=open('/tmp/relay.log', 'w'), stderr=subprocess.STDOUT)
log = lambda: [json.loads(l) for l in LOG.read_text().splitlines()] if LOG.exists() else []
prompts = lambda: [e['prompt'] for e in log() if 'prompt' in e]
class Phone:
    def __init__(s):
        s.p = subprocess.Popen([phone], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1); s.got = []; threading.Thread(target=lambda: [s.got.append(json.loads(l)) for l in s.p.stdout], daemon=True).start(); s.n = 0
    def send(s, m): s.p.stdin.write((m if isinstance(m, str) else json.dumps(m)) + '\n'); s.p.stdin.flush()
    def last(s, t): return next((m for m in reversed(s.got) if m.get('type') == t), None)
    def ask(s, m, t, sec=10): k = len(s.got); s.send(m); until(lambda: any(x.get('type') in (t, '_error', '_unsent') for x in s.got[k:]), sec); return next((x for x in s.got[k:] if x.get('type') in (t, '_error', '_unsent')), None)
    def hello(s): s.caps = (s.ask({'type': 'hello', 'version': 2, 'device_name': 'Celular', 'capabilities': ['approvals']}, 'hello') or {}).get('capabilities', []); s.ws(); return s.caps
    def open(s):
        def go(): return (s.ask('open', '_open') or {}).get('type') == '_open' and s.hello()
        return until(go, 40)
    def ws(s): return (s.ask({'type': 'list_workspaces'}, 'workspaces') or {}).get('workspaces', [])
    def add(s, text, target=None, rid=None): s.n += 1; return s.ask({'type': 'queue_add', 'request_id': rid or 'r%d' % s.n, 'workspace_id': s.ws()[0]['id'], 'text': text, **({'target': target} if target else {})}, 'queue_added')
    def queue(s): return s.ask({'type': 'watch_queue'}, 'queue_state') or {}
cli = lambda *a: sh(f"sudo -u orbit ORBIT_SERVER_SOCKET={SOCK} orbit-server " + ' '.join(a))
doc = (HERE / 'SERVER.md').read_text(encoding='utf8'); sec = doc.split('## Atualizar um servidor já instalado')[1].split('\n## ')[0]; up, back = re.findall(r'```bash\n(.*?)```', sec, re.S)
def rundoc(name, block):
    r = subprocess.run(['bash', '-e', '-c', block], capture_output=True, text=True, cwd=pathlib.Path(server).parent); ok(name + ': os comandos do guia passam', r.returncode == 0, r.stdout[-600:] + r.stderr[-900:]); print(r.stdout[-500:]); return r
active = lambda: sh('systemctl is-active orbit-server')
st = lambda: cli('status')
pid = lambda: sh('systemctl show -p MainPID --value orbit-server')
# A. an installed 0.84.0, as the old guide says, with a Claude Code used before
sh('sudo useradd -m -s /bin/bash orbit; sudo mkdir -p /etc/orbit-server /home/orbit/projects; sudo chown orbit:orbit /home/orbit/projects; sudo chmod 755 /home/orbit')
sh(f'sudo install -m 0755 {old} /usr/local/bin/orbit-server', True); sh(f"sudo -u orbit mkdir -p {proj} /home/orbit/.claude /home/orbit/.codex /home/orbit/.gemini /home/orbit/.config; sudo -u orbit git -C {proj} init -q")
sh("echo '{\"hasCompletedOnboarding\":true}' | sudo -u orbit tee /home/orbit/.claude.json; sudo chmod 600 /home/orbit/.claude.json")
cfg = f'relay_url = "{U}"\nserver_name = "Oracle ARM"\nallowed_roots = ["/home/orbit/projects"]\n'; wk = f'\n[[workspace]]\nname = "loja"\npath = "{proj}"\n'
def config(extra=''): subprocess.run(['sudo', 'tee', '/etc/orbit-server/config.toml'], input=cfg + extra + wk, text=True, stdout=subprocess.DEVNULL); sh('sudo chown root:orbit /etc/orbit-server/config.toml; sudo chmod 0640 /etc/orbit-server/config.toml', True)
config(); sh(f'sudo install -m 0755 {HERE}/cli.js /usr/local/bin/claude; sudo ln -sf $(which node) /usr/local/bin/node', True)
sh(f'sudo cp {HERE}/old.service /etc/systemd/system/orbit-server.service; sudo systemctl daemon-reload; sudo systemctl enable --now orbit-server', True)
ok('0.84.0 instalada e ativa', until(lambda: 'Servidor' in st()), st() + sh('sudo journalctl -u orbit-server -n 30 --no-pager')); print(sh('uname -m'), sh('orbit-server --version'))
a = Phone(); url = re.search(r'https?://\S+/pair\S+', cli('pair')).group(0); r = a.ask('pair ' + url, '_paired'); ok('celular pareado', r and r['type'] == '_paired', r); dev = r.get('device')
ok('servidor antigo nao anuncia a fila', a.hello() and 'queue' not in a.caps, a.caps)
ws = a.ws()[0]; a.send({'type': 'start_agent', 'workspace_id': ws['id'], 'prompt': '', 'provider': 'claude'}); ok('agente abriu e perguntou da pasta', until(lambda: any('asksTrust' in e for e in log())), (log(), a.got[-3:]))
sid = lambda: a.ws()[0]['sessions'][0]['id']; key = lambda d: a.send({'type': 'input', 'session_id': sid(), 'data': d})
key('\r'); ok('na 0.84.0 a resposta nao fica guardada', until(lambda: any('trustNotSaved' in e for e in log())), log()); time.sleep(2)
key('ola\r'); ok('agente trabalha na 0.84.0', until(lambda: 'ola' in prompts()), log()[-4:]); time.sleep(3)
# B. the update, word for word from the guide
p0 = pid(); rundoc('atualizar', up); ok('servico reiniciou com a versao nova', pid() != p0 and until(lambda: 'Fila:' in st()), st()); print(st())
ok('aparelho continua valendo e ve a fila', a.open() and 'queue' in a.caps, a.got[-3:]); n = len(log())
ok('aba voltou e retomou a conversa', until(lambda: any(e.get('resumed') for e in log())), log()); ok('pergunta da pasta uma ultima vez, e a fila espera', until(lambda: 'asksTrust' in log()[-1] or any('asksTrust' in e and '/.claude/' in e['CONF'] for e in log())), log()[-3:])
time.sleep(2); hold = lambda: [x.get('hold') for x in a.queue().get('agents', [])]
a.add('antes da resposta'); time.sleep(3); ok('nada e digitado por cima da pergunta', 'antes da resposta' not in prompts() and hold() == ['asking'], (hold(), log()[-3:]))
key('\r'); ok('resposta guardada', until(lambda: any('trustSaved' in e for e in log())), log()[-3:]); ok('e a fila segue', until(lambda: 'antes da resposta' in prompts()), (a.queue(), log()[-3:]))
ok('fila so para o dono', sh(f'sudo stat -c "%a %U" {STATE}/agent_queue.json {STATE}') == '600 orbit\n700 orbit', sh(f'sudo ls -la {STATE}'))
# C. three requests, one asks permission, nobody connected
until(lambda: hold() == [None]); a.add('primeiro'); a.add('pergunte dois'); a.add('terceiro'); a.ask('close', '_closed')
ok('anda sem ninguem', until(lambda: 'pergunte dois' in prompts()), prompts()); time.sleep(12); ok('espera a permissao', 'terceiro' not in prompts())
a.open(); req = a.last('approval_request') if until(lambda: a.last('approval_request'), 8) else None; ok('celular recebe o pedido de permissao', req, a.got[-5:])
if req: a.send({'type': 'approval_decision', 'id': req['id'], 'approve': True}); a.ask('close', '_closed')
ok('termina a fila', until(lambda: 'terceiro' in prompts()), prompts()); time.sleep(4); a.open()
a.add('repetido', rid='x1'); a.add('repetido', rid='x1'); ok('pedido repetido entra uma vez', until(lambda: prompts().count('repetido') == 1) and (time.sleep(5) or prompts().count('repetido') == 1), prompts())
# D. killed in the middle
until(lambda: hold() == [None]); a.add('demora muito'); a.add('depois da queda'); ok('no meio', until(lambda: 'demora muito' in prompts())); time.sleep(1); p0 = pid(); sh(f'sudo kill -9 {p0}'); asks = sum('asksTrust' in e for e in log())
ok('systemd sobe de novo', until(lambda: pid() not in ('0', p0) and 'Fila:' in st(), 40), st()); print(st()); a.open(); states = lambda: {t['text']: t['state'] for t in a.queue().get('tasks', []) if t['state'] != 'done'}
ok('o que rodava fica a vista e a fila espera', states() == {'demora muito': 'stopped', 'depois da queda': 'waiting'} and a.queue().get('pause') == 'interrupted', a.queue()); time.sleep(8); ok('nada saiu sozinho', 'depois da queda' not in prompts())
ok('sem perguntar da pasta de novo', sum('asksTrust' in e for e in log()) == asks, log()[-3:]); a.send({'type': 'queue_pause', 'paused': False}); ok('retomada: sai o seguinte, nao o parado', until(lambda: 'depois da queda' in prompts()) and prompts().count('demora muito') == 1, prompts())
until(lambda: hold() == [None]); t = next(t for t in a.queue()['tasks'] if t['state'] == 'stopped'); a.send({'type': 'queue_remove', 'id': t['id']}); ok('parado pode ser apagado', until(lambda: states() == {}), states())
a.add('demora sozinho'); until(lambda: 'demora sozinho' in prompts()); time.sleep(1); sh('sudo systemctl restart orbit-server'); until(lambda: 'Fila:' in st()); a.open(); ok('sozinho na fila, tambem fica a vista', states() == {'demora sozinho': 'stopped'}, a.queue()); a.send({'type': 'queue_remove', 'id': a.queue()['tasks'][-1]['id'] if a.queue()['tasks'][-1]['state'] == 'stopped' else next(t['id'] for t in a.queue()['tasks'] if t['state'] == 'stopped')})
# D2. reboot with a permission question on the screen
until(lambda: hold() == [None]); a.add('pergunte queda'); a.add('depois da pergunta'); until(lambda: 'pergunte queda' in prompts()); time.sleep(3); sh('sudo systemctl restart orbit-server'); until(lambda: 'Fila:' in st()); a.open(); ok('pergunta antiga nao segura a fila', until(lambda: hold() == [None]), a.queue()); a.send({'type': 'queue_pause', 'paused': False}); ok('e ela segue ao retomar', until(lambda: 'depois da pergunta' in prompts()), prompts()); [a.send({'type': 'queue_remove', 'id': t['id']}) for t in a.queue()['tasks'] if t['state'] == 'stopped']
# E. usage limit
until(lambda: hold() == [None]); a.add('limite agora'); a.add('depois do limite'); until(lambda: any('limited' in e for e in log())); time.sleep(3); ok('limite segura a fila', hold() == ['limit'] and 'depois do limite' not in prompts(), a.queue()); ok('e ela continua', until(lambda: 'depois do limite' in prompts(), 30) and prompts().count('limite agora') == 1, prompts())
# F. resume by itself, with text in the field to keep it waiting
until(lambda: hold() == [None]); key('rascunho'); time.sleep(1); a.add('segue sozinho'); ok('rascunho segura', hold() == ['draft'], a.queue()); config('resume_queue_after_restart = true\n'); sh('sudo systemctl restart orbit-server'); ok('com a opcao, segue sozinha', until(lambda: 'segue sozinho' in prompts(), 40), (st(), prompts()))
until(lambda: 'Fila:' in st()); a.open(); until(lambda: hold() == [None]); key('outro'); time.sleep(1); a.add('do celular perdido'); r = cli('revoke', dev); ok('revogar pausa a fila', 'pausada' in r and 'pausada' in st(), (r, st())); print(r)
# G. way back, and forward again
rundoc('voltar', back); ok('0.84.0 de volta, com a opcao nova no config', until(lambda: 'Servidor' in st()) and 'Fila:' not in st() and active() == 'active', st() + sh('sudo journalctl -u orbit-server -n 20 --no-pager'))
rundoc('atualizar outra vez', up); ok('o pedido guardado volta, pausado', until(lambda: '1 esperando, pausada' in st()), st())
# H. the new unit on a machine without Codex and Gemini
sh(f'sudo systemctl stop orbit-server; sudo rm -rf /home/orbit/.codex /home/orbit/.gemini /etc/systemd/system/orbit-server.service.d; sudo cp {HERE}/new.service /etc/systemd/system/orbit-server.service; sudo systemctl daemon-reload; sudo systemctl start orbit-server'); ok('servico novo abre sem as pastas do Codex e do Gemini', until(lambda: 'Fila:' in st()), sh('sudo journalctl -u orbit-server -n 20 --no-pager'))
print(sh(f'sudo tail -25 {STATE}/access.log')); ok('registro sem o texto dos pedidos', 'depois' not in sh(f'sudo cat {STATE}/access.log')); print('falhas', fails); sys.exit(bool(fails))

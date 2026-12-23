"""Claude Code requests answered from Orbit's own window (real CLI, fake API)."""
import json, time
from orbitlab import *
home = pathlib.Path('/tmp/home'); shutil.rmtree(home, ignore_errors=True); (home / '.claude').mkdir(parents=True); shutil.rmtree(CFG, ignore_errors=True); CFG.mkdir(parents=True)
(home / '.claude/settings.json').write_text(json.dumps({'permissions': {'defaultMode': 'default'}}))
p = project('/tmp/loja'); pathlib.Path('/tmp/lab-proof').unlink(missing_ok=True); pathlib.Path('/tmp/mock-log.jsonl').unlink(missing_ok=True)
(home / '.claude.json').write_text(json.dumps({'hasCompletedOnboarding': True, 'hasSeenAutoDefaultNudge': True, 'theme': 'dark', 'customApiKeyResponses': {'approved': ['fake-key-for-local-mock'[-20:]], 'rejected': []}, 'projects': {str(p): {'hasTrustDialogAccepted': True, 'hasCompletedProjectOnboarding': True}}}))
mock = subprocess.Popen([sys.executable, '-I', 'mock_api.py', '8899'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "%s"\nglobal_hotkey = false\n' % os.environ.get('LAB_LANG', 'pt'))
env = {'HOME': str(home), 'IS_SANDBOX': '1', 'ANTHROPIC_BASE_URL': 'http://127.0.0.1:8899', 'ANTHROPIC_API_KEY': 'fake-key-for-local-mock', 'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC': '1', 'DISABLE_AUTOUPDATER': '1'}
for k in list(os.environ):
    if k.startswith(('CLAUDE', 'CCR_', 'ANTHROPIC')): os.environ.pop(k)
o = Orbit(env=env).start(); o.call('create_group', path=str(p), name='Loja'); o.call('focus', group='Loja')
shell = o.call('create_terminal', group='Loja', focus=True).get('terminal')
scr = lambda x: json.dumps(o.call('read_terminal', terminal=x), ensure_ascii=False)
def info(x): return next((a for a in o.call('list_agents').get('open', []) if a.get('terminal', a.get('id')) == x), {})
def until(f, s=20):
    e = time.time() + s
    while time.time() < e:
        if f(): return True
        time.sleep(.3)
    return False
def agent(prompt): r = o.call('start_agent', group='Loja', agent='claude', prompt=prompt, focus=False); print(r); return r.get('terminal')
waits = lambda x: info(x).get('agent_waits_for')
if __name__ == '__main__':
    a = agent('RUN agora'); ok('pede permissão', until(lambda: waits(a) == 'permission'), [info(a), scr(a)[-800:]])
    o.call('focus', terminal=shell); time.sleep(1); o.shot('p-01-permissao')
    o.cmd('ToggleAgentInbox'); time.sleep(.6); o.shot('p-02-lista'); o.cmd('ToggleAgentInbox')
    b = agent('ASK agora'); ok('faz pergunta', until(lambda: waits(b) == 'answer'), info(b)); o.call('focus', terminal=shell); time.sleep(.8); o.shot('p-03-dois')
    c = agent('EDIT agora'); ok('pede para escrever', until(lambda: waits(c) == 'permission'), info(c)); o.call('focus', terminal=shell); time.sleep(.8); o.shot('p-04-tres')
    print(json.dumps(o.call('list_agents'), ensure_ascii=False)[:1200])
    X = lambda x: o.click(*x, pause=1.2); proof = pathlib.Path('/tmp/lab-proof')
    ok('nada roda antes da resposta', not proof.exists()); X((1209, 189)); ok('Permitir no cartão roda o comando', until(proof.exists, 8), info(a))
    ok('agente segue e termina', until(lambda: waits(a) == 'next_task', 10), info(a)); o.shot('p-05-depois')
    X((1075, 210)); ok('opção no cartão responde a pergunta', until(lambda: waits(b) == 'next_task', 8) and 'Postgres' in scr(b), scr(b)[-500:])
    X((1138, 230)); ok('Negar no cartão recusa', until(lambda: waits(c) == 'next_task', 8) and not pathlib.Path('/tmp/novo.txt').exists(), scr(c)[-500:]); print(scr(c)[-420:]); o.shot('p-06-respondidos')
    proof.unlink(missing_ok=True); d = agent('RUN no terminal'); until(lambda: waits(d) == 'permission'); o.call('focus', terminal=d); time.sleep(.6); o.shot('p-07-na-aba'); o.key('Return')
    ok('responder no terminal resolve o pedido', until(proof.exists, 8) and until(lambda: waits(d) == 'next_task', 8), info(d)); o.call('focus', terminal=shell); time.sleep(1); o.shot('p-08-fim'); summary('pedidos'); o.stop()

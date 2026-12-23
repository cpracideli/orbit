"""Diff comments sent to the agent from Orbit's own window (real CLI, fake API)."""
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

waits_dialog = lambda: 'Do you want to proceed' in scr(a)
if __name__ == '__main__':
    print(json.dumps(o.call('list_app_commands'), ensure_ascii=False)[:300])
    a = agent('oi'); until(lambda: info(a).get('status') in ('waiting','idle'), 12); time.sleep(3); print(info(a))
    o.cmd('OpenGitArea'); time.sleep(3); o.click(150, 98, pause=3)
    o.click(745, 230, pause=1.2); o.type('escreva "teste" sem negrito'); time.sleep(2); o.shot('c-01-escrevendo'); o.key('Return', pause=1.5)
    o.click(700, 318, pause=1.2); o.type('por que tirou este item?'); o.key('Return', pause=2); o.click(352, 751, pause=2); o.shot('c-04-dois')
    o.call('focus', terminal=shell); time.sleep(.5); o.key('ctrl+shift+g'); time.sleep(3); o.move(600, 300, pause=2); o.move(610, 300, pause=2); o.shot('c-05-painel')
    o.click(1072, 570, pause=.1); time.sleep(4); o.shot('c-06-enviado'); t = json.loads(scr(a)).get('output', ''); print(t[-2500:])
    ok('o agente recebeu os dois comentários numa mensagem só', 'README.md:3' in t and '2. README.md:3' in t or 'README.md:6 (linha removida)' in t and 'sem negrito' in t, t); ok('foi enviado, não ficou no campo', t.count('Pronto, terminei') == 2)
    o.move(700,700); time.sleep(.5); o.shot('c-07-aviso'); o.key('Escape')
    o.call('send_input', terminal=a, text='RUN agora', enter=True); time.sleep(4); o.call('focus', terminal=shell); o.key('ctrl+shift+g'); time.sleep(2.5); o.click(515, 215, pause=1); o.type('isto não pode responder'); o.key('Return', pause=1); o.click(1072, 641, pause=1.5); o.shot('c-08-pergunta')
    ok('não responde à pergunta aberta', not pathlib.Path('/tmp/lab-proof').exists() and waits_dialog()); 
    # agente novo numa pasta em que o Claude ainda não confia
    q = project('/tmp/loja2'); o.key('Escape'); o.call('create_group', path=str(q), name='Outra'); o.call('focus', group='Outra'); time.sleep(1); o.key('ctrl+shift+g'); time.sleep(3); o.click(515, 215, pause=1); o.type('troque o nome da loja'); o.key('Return', pause=1); o.shot('c-09-novo'); o.click(1072, 641, pause=8); o.shot('c-10-confiar')
    new = [x for x in o.call('list_agents')['open'] if x['folder'] == '/tmp/loja2']; ok('abre um agente novo na pasta', len(new) == 1, new); b = new[0]['terminal']; time.sleep(6); t = json.loads(scr(b))['output']; ok('espera a confirmação da pasta', 'trust' in t.lower() and 'nome da loja' not in t, t[-600:])
    o.call('send_input', terminal=b, text='', enter=True) if '❯ 1. Yes' in t else o.call('send_input', terminal=b, keys=['up', 'enter']); ok('manda depois da confirmação', until(lambda: 'nome da loja' in scr(b) and 'Pronto, terminei' in scr(b), 20), scr(b)[-700:]); o.shot('c-11-depois')
    summary('comentários'); o.stop()

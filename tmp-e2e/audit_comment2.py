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
    o.cmd('OpenGitArea'); time.sleep(3); o.click(150, 98, pause=2); o.click(963, 117, pause=1.5)
    o.click(690, 212, pause=1); o.type('left side'); o.key('Return', pause=.6); o.click(985, 280, pause=1); o.type('right side'); o.key('Return', pause=1); o.shot('s-01-split')
    o.click(150, 128, pause=2); o.click(700, 180, pause=3); o.shot('s-02-hist'); o.stop()

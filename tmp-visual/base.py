import json, time, os
from orbitlab import *
TEMA = os.environ.get('TEMA', 'dark'); W, H = map(int, open('TELA').read().strip().split('x'))
home = pathlib.Path('/tmp/casa'); shutil.rmtree(home, ignore_errors=True); (home / '.claude').mkdir(parents=True); shutil.rmtree(CFG, ignore_errors=True); CFG.mkdir(parents=True)
(home / '.claude/settings.json').write_text(json.dumps({'permissions': {'defaultMode': 'default', 'allow': ['Write', 'Edit']}}))
loja = project(home / 'loja'); api = project(home / 'pagamentos-api'); site = project(home / 'site-institucional')
key = 'fake-key-for-local-mock'
(home / '.claude.json').write_text(json.dumps({'hasCompletedOnboarding': True, 'hasSeenAutoDefaultNudge': True, 'theme': 'dark' if TEMA == 'dark' else 'light', 'customApiKeyResponses': {'approved': [key[-20:]], 'rejected': []}, 'projects': {str(p): {'hasTrustDialogAccepted': True, 'hasCompletedProjectOnboarding': True} for p in (loja, api, site)}}))
os.environ['LAB'] = str(loja); os.environ['LABSITE'] = str(site)
mock = subprocess.Popen([sys.executable, '-I', 'mock_api.py', '8899'], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
notas = vault(home / 'Notas')
CONF = 'api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\n' + os.environ.get('EXTRA', '')
def config(extra=''): (CFG / 'config.toml').write_text(CONF + extra)
env = {'HOME': str(home), 'IS_SANDBOX': '1', 'ANTHROPIC_BASE_URL': 'http://127.0.0.1:8899', 'ANTHROPIC_API_KEY': key, 'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC': '1', 'DISABLE_AUTOUPDATER': '1'}
for k in list(os.environ):
    if k.startswith(('CLAUDE', 'CCR_', 'ANTHROPIC')): os.environ.pop(k)
class App(Orbit):
    n = 0
    def look(self, name, wait=1.0): time.sleep(wait); self.n += 1; self.shot(f'{self.n:02d}-{name}'); print('foto', name, flush=True); return self
    def run(self, id, wait=1.2):
        r = self.cmd(id)
        if 'error' in str(r)[:12]: print('cmd', id, r)
        time.sleep(wait); return r
    def esc(self, n=2): self.key(*['Escape'] * n)
    def info(self, x): return next((a for a in self.call('list_agents').get('open', []) if a.get('terminal', a.get('id')) == x), {})
    def waits(self, x): return self.info(x).get('agent_waits_for')
    def agent(self, group, prompt, focus=False): r = self.call('start_agent', group=group, agent='claude', prompt=prompt, focus=focus); return r.get('terminal')
    def until(self, f, s=20):
        e = time.time() + s
        while time.time() < e:
            if f(): return True
            time.sleep(.3)
        return False

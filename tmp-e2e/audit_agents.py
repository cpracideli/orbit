"""Agent features with the real Claude Code CLI talking to a local fake API."""
import json, time, re, subprocess
from orbitlab import *
home = pathlib.Path('/tmp/home'); (home / '.claude').mkdir(parents=True, exist_ok=True)
CFG.mkdir(parents=True, exist_ok=True); p = project('/tmp/loja')
(home / '.claude.json').write_text(json.dumps({'hasCompletedOnboarding': True, 'theme': 'dark', 'customApiKeyResponses': {'approved': ['fake-key-for-local-mock'[-20:]], 'rejected': []}, 'projects': {str(p): {'hasTrustDialogAccepted': True, 'hasCompletedProjectOnboarding': True}}}))
(home / '.gitconfig').write_text('[user]\nname=Ana\nemail=ana@example.com\n')
subprocess.Popen([sys.executable, '-I', 'mock_api.py', '8899'])
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\nagent_flow_panel = true\n')
env = {'HOME': str(home), 'ANTHROPIC_BASE_URL': 'http://127.0.0.1:8899', 'ANTHROPIC_API_KEY': 'fake-key-for-local-mock', 'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC': '1', 'DISABLE_AUTOUPDATER': '1'}
o = Orbit(env=env).start(); o.call('create_group', path=str(p), name='Loja'); o.call('focus', group='Loja')
print(o.call('list_agents'))
r = o.call('start_agent', group='Loja', agent='claude', prompt='ola', focus=True); print(r); t = r.get('terminal'); time.sleep(6); o.shot('g-01-agente')
scr = lambda x=None: json.dumps(o.call('read_terminal', terminal=x or t), ensure_ascii=False)
if 'API key' in scr(): o.key('Up', 'Return'); time.sleep(4)
if 'Pronto, terminei' not in scr(): o.type('ola'); o.key('Return'); time.sleep(5)
ok('primeira tarefa chega ao Claude', 'Pronto, terminei' in scr(), scr()[-900:]); o.shot('g-02-resposta')
time.sleep(3); print(o.call('list_agents')); print(o.call('agent_usage')); o.shot('g-03-fluxo')
for c in ['ShowAgentRun', 'ShowCosts', 'AgentOptions', 'ToggleAgentInbox', 'OpenAgentPicker']:
    o.cmd(c); time.sleep(1.2); o.shot('g-cmd-' + c); o.key('Escape', 'Escape')
o.call('focus', terminal=t)
r2 = o.call('start_agent', group='Loja', agent='claude', prompt='RUN segunda', focus=True); time.sleep(8); o.shot('g-04-permissao'); print(json.dumps(o.call('list_agents'), ensure_ascii=False)[:1500]); print(scr(r2.get('terminal'))[-900:])
o.cmd('AgentGrid'); time.sleep(1.5); o.shot('g-05-lado-a-lado')
r = o.call('orchestrator_start', group='Loja', task='Organize o projeto'); print(r)
for i in range(30):
    time.sleep(2); s = o.call('orchestrator_status')
    if s.get('phase') not in ('planning', 'running'): break
print(json.dumps(s, ensure_ascii=False)[:2500]); ok('orquestrador termina', i < 29 and 'fail' not in json.dumps(s).lower(), s)
g = [c for c in o.call('list_app_commands', query='orquestrador')['commands']]; print(g)
o.click(24, 300); time.sleep(1); o.shot('g-06-lateral')
o.stop(); o.start(); time.sleep(5); o.call('focus', terminal=t); time.sleep(1); ok('conversa volta depois de reabrir', 'Pronto, terminei' in scr(), scr()[-600:]); o.shot('g-07-reaberto')
print(open('/tmp/mock-log.jsonl').read()[:1500])
summary('agentes'); o.stop()

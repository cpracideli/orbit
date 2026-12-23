"""New worktrees: files and command from Orbit's own window (real CLI, fake API)."""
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
(CFG / 'config.toml').write_text((CFG / 'config.toml').read_text() + '\n[worktree_setup."/tmp/loja"]\ncommand = "echo preparado > .pronto"\n')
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
    import glob
    for d in glob.glob('/tmp/loja-orbit-*'): shutil.rmtree(d)
    (p / 'web').mkdir(exist_ok=True); (p / 'web/a.txt').write_text('a'); sh('git add web && git commit -qm web', cwd=p); (p / 'web/.env.local').write_text('WEB=1\n')
    o.cmd('OpenAgentPicker'); time.sleep(1.5); o.key('w', pause=2.5); o.shot('w-01-iniciador'); o.key('Return', pause=1)
    find = lambda: glob.glob('/tmp/loja-orbit-claude-*'); ok('cria a worktree', until(lambda: find(), 15)); d = pathlib.Path((find() or ['/tmp/x'])[0])
    ok('copia .env e web/.env.local', until(lambda: (d / '.env').exists() and (d / 'web/.env.local').exists(), 5)); ok('roda o comando', until(lambda: (d / '.pronto').exists(), 20)); time.sleep(6); o.move(700, 500, pause=2); o.shot('w-02-agente')
    print(json.dumps(o.call('list_groups'), ensure_ascii=False)[:900]); ok('git da worktree fica limpo', sh('git status --porcelain', cwd=d).strip() in ('', '?? .pronto'), sh('git status --porcelain', cwd=d))
    o.cmd('OpenAgentPicker'); time.sleep(4); o.shot('w-03-iniciador'); o.click(872, 461, pause=5); o.click(700, 300, pause=1); o.shot('w-04-config')
    summary('worktree'); o.stop()

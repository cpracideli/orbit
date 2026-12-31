# TELA 2160 1350 1.5
from orbitlab import *
reports(); vault(); config(f'vault_paths = ["{VAULT}"]\n')
o = Orbit().start(); o.key('Escape'); o.shot('home0')
o.call('create_group', path=str(REPO), name='reports-api'); print(json.dumps(o.call('list_groups'))[:900]); print(json.dumps(o.call('list_app_commands'))[:3000])
o.call('focus', group='reports-api'); o.shot('focus')
tid = o.call('create_terminal', group='reports-api', focus=True).get('terminal'); time.sleep(2)
for c in ('git log --oneline -3', 'cat sales.json', 'cargo test'): print(str(o.call('run_command', terminal=tid, command=c))[:200]); time.sleep(1)
o.shot('term'); o.cmd('ToggleExplorer'); o.shot('term-explorer')
o.cmd('OpenGitArea', 3); o.shot('git'); o.key('ctrl+k'); o.shot('palette'); o.type('theme:'); o.shot('themes'); o.key('Escape', 'Escape')
o.key('ctrl+shift+n'); o.shot('notes', 3); o.key('ctrl+comma'); o.shot('settings', 2); o.key('Escape')
o.cmd('OpenOrchestrator'); o.shot('flow', 2); o.stop()

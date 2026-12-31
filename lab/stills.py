# TELA 2160 1350 1.5
from orbitlab import *
reports(); vault(); config(f'vaults = ["{VAULT}"]\n')
o = Orbit().start(); o.key('Escape'); o.put(700, 890)
t = o.call('create_terminal', group='reports-api', focus=True).get('terminal'); time.sleep(2)
for c in ('git log --oneline -3', 'cat sales.json', 'cargo test'): o.call('run_command', terminal=t, command=c); time.sleep(.8)
o.cmd('ToggleExplorer'); o.shot('term'); o.cmd('OpenGitArea', 3); o.click(500, 505); time.sleep(1); o.click(449, 562); o.put(700, 893); o.shot('git', 2)
o.click(210, 320, 3); o.put(330, 420); o.shot('gitmenu'); o.key('Escape'); o.click(125, 164); o.put(700, 893); o.shot('stats', 3)
o.key('ctrl+shift+n'); time.sleep(3); o.click(137, 301); time.sleep(1); o.shot('notes1'); o.click(150, 391); o.put(700, 893); o.shot('notes', 2); print(o.call('list_notes')); o.stop()

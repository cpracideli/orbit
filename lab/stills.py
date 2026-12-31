# TELA 2160 1350 1.5
from orbitlab import *
reports(); vault(); config(f'vaults = ["{VAULT}"]\n')
o = Orbit().start(); o.key('Escape'); o.put(700, 890)
t = o.call('create_terminal', group='reports-api', focus=True).get('terminal'); time.sleep(2)
o.cmd('OpenGitArea', 3); o.click(500, 505); time.sleep(1); o.click(449, 562); o.click(170, 319, 3); o.put(420, 377); o.shot('gitmenu'); o.key('Escape'); o.click(125, 164); o.put(700, 893); o.shot('stats', 3)
o.stop()

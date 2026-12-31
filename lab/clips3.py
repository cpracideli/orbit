# TELA 1600 1000 1.25
from orbitlab import *
reports(); config('')
o = Orbit().start(); o.key('Escape'); t = o.call('create_terminal', group='reports-api', focus=True).get('terminal'); time.sleep(3); sh('cargo test -q', cwd=REPO); o.put(760, 640); o.shot('z0')
o.record('blocos'); time.sleep(.5)
for c, w in (('git log --oneline -3', .9), ('cat sales.json', 1.6), ('cargo test', 4.2)): o.type(c, 45, .15); o.key('Return'); time.sleep(w)
o.cut(); o.shot('z1'); o.stop()

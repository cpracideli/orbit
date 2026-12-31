# TELA 2160 1350 1.5
from orbitlab import *
reports(csv=False); mock = claude_home(REPO); config('')
o = Orbit().start(); o.key('Escape'); o.call('create_group', path=str(REPO), name='reports-api'); o.call('focus', group='reports-api')
print(o.call('orchestrator_start', group='reports-api', task='Add a CSV export to the report, test it and explain it in the README')); o.cmd('OpenOrchestrator'); time.sleep(12); o.shot('flow1'); print(str(o.call('orchestrator_status'))[:1500])
o.until(lambda: not o.call('orchestrator_status').get('active'), 90); time.sleep(3); o.shot('flow2'); print(str(o.call('orchestrator_status'))[:1500]); o.stop(); print(open(OUT / 'mock.log').read()[-5000:]); mock.kill()

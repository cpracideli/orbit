# TELA 2160 1350 1.5
from orbitlab import *
reports(csv=False); other(BILL, 'Billing service', ['Refund rules', 'Invoice job', 'Card webhooks']); other(SITE, 'Landing page', ['Home page', 'Footer']); mock = claude_home(REPO, BILL, SITE); config('')
o = Orbit().start(); o.key('Escape')
for p in (REPO, BILL, SITE): o.call('create_group', path=str(p), name=p.name)
a = o.agent('reports-api', 'Add a CSV export to the report and cover it with a test', focus=True); time.sleep(6); o.shot('run1')
o.until(lambda: o.info(a).get('agent_waits_for') == 'next_task', 70); print(o.info(a)); o.shot('run2', 3)
o.cmd('ToggleAgentFlow', 2); o.shot('live'); o.cmd('ToggleAgentFlow'); o.cmd('ShowAgentRun', 2); o.shot('flow'); o.key('Escape')
b = o.agent('reports-api', 'Compare the totals with the sample'); c = o.agent('reports-api', 'Choose where to store the reports'); d = o.agent('billing-service', 'Explain the refund rules'); e = o.agent('billing-service', 'Review the invoice job'); f = o.agent('landing-page', 'Build the pricing page')
o.until(lambda: o.info(b).get('agent_waits_for') and o.info(c).get('agent_waits_for') and o.info(d).get('agent_waits_for'), 60); time.sleep(5); print(json.dumps(o.call('list_agents'))[:3000])
o.shot('corner'); o.cmd('OpenAgentMap', 3); o.shot('map'); o.cmd('ToggleSidebar', 2); o.shot('map2'); o.cmd('ToggleSidebar')
o.call('focus', terminal=a); o.shot('split0'); o.stop(); print(open(OUT / 'mock.log').read()[-6000:]); mock.kill()

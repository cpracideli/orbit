section('agente cadastrado'); o.front(); print(o.cmd('OpenAgentPicker')); o.typed('w'); o.key('Up'); o.shot('1-iniciador'); o.key('Return', 7); o.shot('1-isolado')
wt = lambda: [p for p in out.iterdir() if 'revisor' in p.name.lower()]
ok('worktree com o nome', until(lambda: len(wt()) == 1, 10), os.listdir(out)); w = (wt() or [out])[0]; ok('.env copiado', (w / '.env').exists()); ok('comando rodou na worktree', until(lambda: (w / 'preparo.txt').exists(), 15), os.listdir(w)); print(g('branch'))
section('orquestrador'); print(call('orchestrator_start', group='Loja', task='Cria a tela')); ok('terminou', until(lambda: call('orchestrator_status').get('phase') == 'finished', 25), call('orchestrator_status'))
r = list((out / '.orbit-worktrees').glob('*/1')); ok('subtarefa preparada', r and (r[0] / '.env').exists() and (r[0] / 'preparo.txt').exists(), r and os.listdir(r[0])); ok('o agente veio depois do comando', r and 'pronto' in (r[0] / 'visto.txt').read_text(), r)

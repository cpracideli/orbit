section('limite'); a = start('oi'); ok('oi', until(lambda: any(x.get('agent_waits_for') == 'next_task' for x in agents()), 15), agents()); b = start('ola'); time.sleep(4)
call('focus', terminal=shell); o.front(); o.cmd('OpenQueue'); o.typed('limite um'); o.key('Return'); o.typed('dois'); o.key('Return'); o.typed('tres'); o.key('Return')
time.sleep(3); o.shot('1-limite'); ok('segura os pedidos no limite', 'limite um' in prompts() and not {'dois', 'tres'} & set(prompts()), prompts())
ok('continua sozinha', until(lambda: {'dois', 'tres'} <= set(prompts()), 25) and any(e.get('resumed_limit') for e in log()), prompts()); time.sleep(3); o.shot('1-fim'); print(call('list_agents'))

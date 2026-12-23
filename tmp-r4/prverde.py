reads = lambda: (out / 'prs.json.log').read_text().count('@me') if (out / 'prs.json.log').exists() else 0
section('testes do pr'); a = start('oi'); call('focus', terminal=shell); ok('le sozinho', until(lambda: reads() >= 1, 45), reads()); time.sleep(3); put(test='FAILURE', windows='FAILURE', lint='SUCCESS'); n = reads()
ok('le de novo', until(lambda: reads() >= n + 2, 75), reads()); time.sleep(3); o.front(); o.shot('1-cartao')
o.click(938, 242); ok('pedido ao agente', until(lambda: any('#41' in x for x in prompts()), 12), prompts()); o.shot('1-pedido'); print(prompts())
T = lambda s: print(time.strftime('%T'), s, reads(), flush=True)
put(test='SUCCESS', windows='', lint='SUCCESS'); n = reads(); T('rodando'); until(lambda: reads() >= n + 1, 200); time.sleep(1); T('visto')
put(test='SUCCESS', windows='SUCCESS', lint='SUCCESS'); n = reads(); T('verde'); until(lambda: reads() >= n + 2, 80); T('fim'); time.sleep(5); o.shot('2-verde'); time.sleep(35); T('mais'); o.shot('3-verde'); print((out / 'prs.json.log').read_text())

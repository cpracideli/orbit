reads = lambda: (out / 'prs.json.log').read_text().count('@me') if (out / 'prs.json.log').exists() else 0
section('testes do pr'); a = start('oi'); call('focus', terminal=shell); ok('le sozinho', until(lambda: reads() >= 1, 45), reads()); time.sleep(3); put(test='FAILURE', windows='FAILURE', lint='SUCCESS'); n = reads()
ok('le de novo', until(lambda: reads() >= n + 2, 75), reads()); time.sleep(3); o.front(); o.shot('1-cartao')
o.click(938, 242); ok('pedido ao agente', until(lambda: any('#41' in x for x in prompts()), 12), prompts()); o.shot('1-pedido'); print(prompts())

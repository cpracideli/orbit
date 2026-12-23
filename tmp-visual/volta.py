from base import *
config(); o = App(env=env).start(); sh(f'xdotool windowsize {o.win} {W} {H}', check=False); time.sleep(2); o.esc(1)
if TEMA == 'light': print(o.run('SelectTheme("orbit-light")'))
def mexe(): o.move(700, 940); o.move(705, 945)
def outro():
    import ctypes; x = ctypes.CDLL('libX11.so.6'); x.XOpenDisplay.restype = ctypes.c_void_p; d = ctypes.c_void_p(x.XOpenDisplay(None)); x.XDefaultRootWindow.restype = ctypes.c_ulong
    x.XSetInputFocus(d, ctypes.c_ulong(x.XDefaultRootWindow(d)), 1, 0); x.XSync(d, 0)
def abas(): return [(g['name'], [('*' if t.get('selected') else '') + t['title'] for t in g['tabs']]) for g in o.call('list_groups').get('groups', [])]
o.call('create_group', path=str(loja), name='Loja'); o.call('create_group', path=str(api), name='Pagamentos API'); o.call('create_group', path=str(site), name='Site')
o.run('OpenAwaySummary'); o.look('sem-resumo')
z = o.agent('Loja', 'Escrever o changelog'); time.sleep(8); mexe(); print('curta', abas())
a = o.agent('Loja', 'Conferir os totais por cliente'); o.until(lambda: o.waits(a) == 'permission', 40)
b = o.agent('Loja', 'Escolher o banco dos pedidos'); c = o.agent('Pagamentos API', 'Resumo do projeto'); d = o.agent('Site', 'Novo cabeçalho do site'); e = o.agent('Site', 'Fazer a página inicial nova')
if 'mais' in open('PASSOS').read(): o.agent('Loja', 'Limpar as imagens antigas'); o.agent('Pagamentos API', 'Revisar o webhook')
o.call('focus', group='Loja')
print('pedidos', o.until(lambda: o.waits(a) == 'permission' and o.waits(b) == 'answer' and o.waits(d) == 'next_task', 60)); time.sleep(24)
print('antes', abas()); mexe(); time.sleep(3); print('voltou', abas()); o.look('voltou', 3)
print(json.dumps(o.call('list_agents'), ensure_ascii=False)[:1500])
for step in json.loads(open('PASSOS').read()):
    kind, *args = step
    if kind == 'click': o.click(*args)
    elif kind == 'key': o.key(args[0])
    elif kind == 'run': o.run(args[0])
    elif kind == 'fora': time.sleep(args[0]); mexe(); time.sleep(2)
    elif kind == 'mexe': mexe()
    elif kind == 'outro': outro(); time.sleep(args[0]); mexe(); time.sleep(1); print('mouse por cima', abas()); o.focus(); time.sleep(3)
    elif kind == 'pede': o.agent('Loja', args[0]); time.sleep(8)
    elif kind == 'abas': print('abas', abas())
    elif kind == 'look': o.look(args[0], 1.5)
    elif kind == 'size': sh(f'xdotool windowsize {o.win} {args[0]} {args[1]}', check=False); time.sleep(1)
    elif kind == 'state': print({n: (o.info(x).get('state'), o.waits(x)) for n, x in zip('abcde', (a, b, c, d, e))}, 'prova', os.path.exists('/tmp/lab-proof'))
print('vivo', o.alive()); o.stop(); mock.kill()

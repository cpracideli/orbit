section('nomes e estados'); T = {n: start(p) for n, p in [('fim', 'atualize o relatorio'), ('titulo', 'titulo qualquer'), ('p1', 'pergunte um'), ('p2', 'pergunte dois')]}
title = lambda n: next((x.get('title') for x in agents() if x['terminal'] == T[n]), None)
ok('pedidos chegaram', until(lambda: sum(x.get('agent_waits_for') == 'permission' for x in agents()) == 2 and sum(x.get('agent_waits_for') == 'next_task' for x in agents()) == 2, 25), agents())
ok('nome pelo pedido', title('fim') == 'atualize o relatorio', agents()); ok('nome pelo titulo da CLI', until(lambda: title('titulo') == 'Corrigir o login da loja', 5), agents())
call('focus', terminal=shell); o.front(); o.click(26, 62); o.shot('1-estados'); o.cmd('ToggleAgentInbox'); o.shot('2-lista'); o.key('Escape')
section('atalho')
def chord(ch):
    if WIN:
        for v in (0x11, 0x10, ord(ch.upper())): u.keybd_event(v, 0, 0, 0)
        for v in (ord(ch.upper()), 0x10, 0x11): u.keybd_event(v, 0, 2, 0)
    else: subprocess.run(['xdotool', 'key', 'ctrl+shift+' + ch])
    time.sleep(1.2)
def focused():
    r = call('list_terminals') or {}; s = json.dumps(r); return r
seen = []
for i in range(4):
    chord('j'); o.shot(f'3-atalho-{i}')
section('muitas abas')
for _ in range(14): call('create_terminal', group='Loja', focus=True)
time.sleep(4); o.shot('4-muitas-abas'); call('focus', terminal=shell); time.sleep(1.5); o.shot('5-primeira')
section('configuracoes'); o.cmd('OpenSettings'); time.sleep(.5); o.shot('6-config'); o.click(270, 125); o.typed('desfazer'); o.key('Return', 1.5); o.shot('7-busca')

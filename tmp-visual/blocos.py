import pathlib
REAL = pathlib.Path.home()
from base import *
env.update({'RUSTUP_HOME': str(REAL / '.rustup'), 'CARGO_HOME': str(REAL / '.cargo'), 'PS1': '$ '})
W1 = lambda f, t: (loja / f).write_text(t)
ok_tests = '\n'.join(f'    #[test]\n    fn caso_{i:02d}() {{ assert_eq!({i} + 1, {i + 1}); }}' for i in range(34))
(loja / 'src/main.rs').unlink()
W1('src/lib.rs', 'pub mod totais;\npub mod cupom;\n#[cfg(test)]\nmod tests {\n' + ok_tests + '\n}\n')
W1('src/totais.rs', 'pub fn media(v: &[f64]) -> f64 { v.iter().sum::<f64>() / v.len() as f64 }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn soma_por_cliente_vazia() {\n        assert_eq!(media(&[]), 0.0);\n    }\n}\n')
W1('src/cupom.rs', 'pub fn desconto(total: f64, cupom: f64) -> f64 { let _ = total; cupom }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn desconto_nao_passa_do_total() {\n        assert_eq!(desconto(90.0, 110.0), 90.0, "o desconto passou do total");\n    }\n}\n')
W1('pedidos.json', json.dumps([{'id': 81, 'cliente': 'Ana Souza', 'total': 129.9, 'pago': True, 'criado_em': '2026-12-23 13:58'}, {'id': 82, 'cliente': 'Bia Lima', 'total': 58.0, 'pago': False, 'criado_em': '2026-12-23 14:11'}, {'id': 83, 'cliente': 'Caio Reis', 'total': 310.45, 'pago': True, 'criado_em': '2026-12-23 14:40'}]))
W1('muitos.json', json.dumps([{'id': i, 'nome': f'Cliente {i}', 'itens': [1, 2], 'nota': None} for i in range(300)], indent=1))
print(sh('cargo test --no-run 2>&1 | tail -3', cwd=loja, check=False))
config(); o = App(env=env).start(); sh(f'xdotool windowsize {o.win} {W} {H}', check=False); time.sleep(2); o.esc(1)
if TEMA == 'light': print(o.run('SelectTheme("orbit-light")'))
o.call('create_group', path=str(loja), name='Loja')
t = o.call('create_terminal', group='Loja'); print(t); tid = t.get('terminal') or t.get('id'); o.call('focus', terminal=tid); time.sleep(2)
def cmd(c, wait=2.5): o.type(c); o.key('Return'); time.sleep(wait)
def sent():
    try: return open('/tmp/mock-log.jsonl').read().count('"nmsg"')
    except OSError: return 0
import re
for i, step in enumerate(json.loads(os.environ.get('PASSOS') or open('PASSOS').read())):
    kind, *a = step
    if kind == 'cmd': cmd(*a)
    elif kind == 'click': o.click(*a)
    elif kind == 'wheel':
        for _ in range(abs(a[0])): o.click(800, 500, 4 if a[0] > 0 else 5, .05)
        time.sleep(.5)
    elif kind == 'mexe': o.move(700, 640); o.move(705, 645); time.sleep(3)
    elif kind == 'move': o.move(*a)
    elif kind == 'key': o.key(*a)
    elif kind == 'wait': time.sleep(a[0])
    elif kind == 'look': o.look(a[0], 1.2)
    elif kind == 'size': sh(f'xdotool windowsize {o.win} {a[0]} {a[1]}', check=False); time.sleep(1.5)
    elif kind == 'focus': o.call('focus', terminal=tid); time.sleep(1)
    elif kind == 'agent': ag = o.agent('Loja', a[0]); o.until(lambda: o.info(ag).get('state') is not None, 30); time.sleep(8); print('agente', o.info(ag)); o.call('focus', terminal=tid); time.sleep(1)
    elif kind == 'agents': print('agentes', json.dumps(o.call('list_agents'), ensure_ascii=False)[:1500])
    elif kind == 'read': print('LIDO', json.dumps(o.call('read_terminal', terminal=ag if a and a[0] == 'agent' else tid), ensure_ascii=False)[:3500])
    elif kind == 'prompt': print('PEDIDOS', sent())
    elif kind == 'run': o.run(a[0])
    elif kind == 'cpu':
        r = sh(f'ps -o time=,rss= -p {o.p.pid}', check=False); print('cpu', a, r.strip())
print('vivo', o.alive()); o.stop(); mock.kill()

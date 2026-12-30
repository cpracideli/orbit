from base import *
bin_ = home / 'bin'; bin_.mkdir(); URLS = home / 'urls.txt'; (bin_ / 'xdg-open').write_text(f'#!/bin/sh\necho "$1" >> {URLS}\n'); (bin_ / 'xdg-open').chmod(0o755)
env['PATH'] = f"{bin_}:{os.environ['PATH']}"
g = lambda c, cwd=loja: sh('git ' + c, cwd=cwd).strip()
rev = lambda r: g('rev-parse ' + r)
bare = home / 'servidor.git'; sh(f'git init -q --bare {bare}'); g(f'remote add origin {bare}')
g('checkout -q -- .'); (loja / 'novo.txt').unlink(); (loja / 'README.md').write_text('# Loja\n\n' + ''.join(f'linha {i}\n' for i in range(12))); g('add .'); g('commit -qm "Texto da loja"'); g('push -q -u origin main'); g('branch -D fix/total')
def commit(f, t, m): (loja / f).write_text(t); g('add .'); g(f'commit -qm "{m}"')
R = (loja / 'README.md').read_text()
g('checkout -q -b dev'); commit('dev.txt', 'dev\n', 'Tela de pedidos'); g('push -q -u origin dev'); commit('dev2.txt', 'dev\n', 'Filtro por cliente')
g('checkout -q -b chore/dependencias main'); commit('README.md', R.replace('linha 11', 'linha 11 nova'), 'Atualiza dependencias'); g('push -q -u origin chore/dependencias')
g('checkout -q -b feat/relatorio main'); commit('rel.txt', '1\n', 'Relatorio de vendas')
g('checkout -q main'); commit('main.txt', '1\n', 'Corrige o total'); g('push -q'); g('reset -q --hard HEAD~1')
g('checkout -q dev')
Y = {'chore': 261, 'feat': 313, 'login': 365, 'dev': 391, 'main': 417, 'o/chore': 523, 'o/dev': 549, 'o/main': 575}
LOCAL = ['Checkout', None, 'FF', 'Push', 'PR', None, 'Merge', 'Rebase', 'IRebase', None, 'NB', 'NT', None, 'Track', 'Rename', 'Delete', None, 'Copy']
NOUP = [x for x in LOCAL if x != 'FF']
ATUAL = ['Checkout', None, 'FF', 'Pull', 'Push', 'PR', None, 'NB', 'NT', None, 'Track', 'Rename', 'Delete', None, 'Copy']
REMOTA = ['Checkout', None, 'Pull', None, 'Merge', 'Rebase', 'IRebase', None, 'PR', 'NB', 'NT', None, 'Delete', None, 'Copy']
def linha(menu, item, y):
    alt = sum(7 if x is None else 28 for x in menu) + 10; topo = min(y, H - alt - 8) + 5
    for x in menu:
        if x == item: return topo + 14
        topo += 7 if x is None else 28
def abre(extra=''):
    config(extra); o = App(env=env).start(); sh(f'xdotool windowsize {o.win} {W} {H}'); time.sleep(1.5); o.esc(1)
    o.call('create_group', path=str(loja), name='Loja'); o.call('focus', group='Loja'); o.run('OpenGitArea', 3); return o
def direito(o, b, x=150): o.click(x, Y[b], 3, .6)
def escolhe(o, b, menu, item, espera=1.2): direito(o, b); o.click(260, linha(menu, item, Y[b])); time.sleep(espera)

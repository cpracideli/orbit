from base import *
config(f'vaults = ["{notas}"]\n'); o = App(env=env).start(); sh(f'xdotool windowsize {o.win} {W} {H}', check=False); time.sleep(1.5); o.esc(1)
o.call('create_group', path=str(loja), name='Loja'); o.call('create_group', path=str(api), name='Pagamentos API'); o.call('focus', group='Loja')
if TEMA == 'light': o.run('SelectTheme("orbit-light")')
s1 = o.call('create_terminal', group='Loja', focus=True).get('terminal')
for c in ('git status', 'printf "%s\\n" um dois tres', 'ls nao-existe'): o.call('run_command', terminal=s1, command=c, timeout_seconds=20)
print(o.call('open_file', path='src/main.rs', group='Loja')); o.look('editor'); print(o.call('open_file', path='README.md', group='Loja')); o.look('editor-md'); print(o.call('open_file', path='dados.csv', group='Loja')); o.look('csv')
print(o.call('open_file', path='icon.svg', group='Loja')); o.look('svg'); o.run('FindInFile'); o.look('buscar-no-arquivo'); o.esc()
o.run('ToggleNotes'); o.look('notas', 2); o.run('OpenDailyNote'); o.look('nota-do-dia', 2)
o.run('OpenGitArea'); o.look('git-area', 3)
o.call('focus', terminal=s1); o.run('OpenSettings'); o.look('conf-aparencia')
import itertools
x = 0
for n in range(1, 9): o.key('ctrl+Tab') if False else None
o.run('AgentOptions'); o.look('agente-opcoes'); o.esc(); o.run('ToggleFloatingPanel'); o.look('flutuante', 1.5); o.run('ToggleFloatingPanel')
o.key('ctrl+f'); o.type('dois'); o.look('busca-terminal'); o.esc()
o.key('ctrl+shift+i'); o.type('Texto longo no compositor'); o.look('compositor'); o.esc()
o.key('ctrl+shift+space'); o.look('selecao-rapida'); o.esc()
o.key('ctrl+Tab'); o.look('alternador'); o.esc()
o.run('OpenQueue'); o.type('Atualize o changelog'); o.key('Return'); o.type('Rode os testes de novo e me diga o que falhou, com o nome de cada um e um resumo do motivo'); o.key('Return'); o.look('fila-cheia'); o.esc()
o.key('ctrl+shift+f'); o.type('total'); o.look('busca-global', 2); o.esc()
o.key('ctrl+p'); o.type('main'); o.look('abrir-arquivo'); o.esc()
print(json.dumps(o.call('create_worktree', group='Loja', branch='conserta-login'), ensure_ascii=False)); o.run('OpenWorktrees'); o.look('worktrees', 3); o.esc()
o.run('ToggleBlockBookmark'); o.look('bloco-selecionado'); o.stop()

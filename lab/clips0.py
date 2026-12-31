# TELA 1600 1000 1.25
from orbitlab import *
reports(); config('')
o = Orbit().start(); o.key('Escape'); o.put(700, 795)
t = o.call('create_terminal', group='reports-api', focus=True).get('terminal'); time.sleep(2); o.cmd('ToggleExplorer')
o.call('run_command', terminal=t, command='cargo test'); time.sleep(1); o.shot('a-term'); o.call('open_file', group='reports-api', path='src/csv.rs', line=6); o.shot('b-csv', 2)
o.key('ctrl+p'); o.type('report'); o.shot('c-quick'); o.key('Return'); o.shot('d-report', 1.5); o.key('ctrl+f'); o.type('rows'); o.shot('e-find'); o.key('Escape'); o.cmd('OpenGitArea', 3); o.shot('f-git')
o.click(500, 395); time.sleep(1); o.shot('g-commit'); o.click(210, 320, 3); o.shot('h-menu'); o.key('Escape'); o.key('ctrl+k'); o.shot('i-pal'); o.type('git'); o.shot('j-pal'); o.key('ctrl+a'); o.type('@csv'); o.shot('k-pal'); o.key('ctrl+a'); o.type('theme:'); o.shot('l-themes'); o.stop()

# TELA 1600 1000 1.25
from orbitlab import *
reports(); config('')
o = Orbit().start(); o.key('Escape')
t = o.call('create_terminal', group='reports-api', focus=True).get('terminal'); time.sleep(2); o.cmd('ToggleExplorer')
o.call('run_command', terminal=t, command='cargo test'); time.sleep(1)
o.call('open_file', group='reports-api', path='src/csv.rs', line=6); time.sleep(2); o.click(1233, 104); o.shot('x0'); o.key('Home'); sh(f'xdotool key --window {o.win} --repeat 32 --delay 25 Right'); time.sleep(.5); o.shot('x1')
o.click(251, 23); o.put(700, 420); o.shot('x2', 3)
o.record('hero'); time.sleep(1.6); o.tap(368, 23, .8); time.sleep(.9); o.type(':?', 180); time.sleep(.6); o.key('ctrl+s'); time.sleep(.8); o.tap(251, 23, .8); time.sleep(.8); o.tap(606, 191, .8); o.glide(760, 560, .6); time.sleep(3.4); o.cut(); o.shot('x3')
# palette and themes over the terminal
o.put(840, 560); o.record('paleta'); time.sleep(.9); o.key('ctrl+k'); time.sleep(1.1); o.type('git', 150); time.sleep(1.1); o.key('ctrl+a'); o.type('@csv', 130); time.sleep(.9); o.key('Down'); time.sleep(.5); o.key('Return'); time.sleep(1.6); o.cut(); o.shot('x4')
o.click(251, 23); o.put(840, 600); time.sleep(1); o.record('temas'); time.sleep(.8); o.key('ctrl+k'); time.sleep(.4); o.type('theme:', 90); time.sleep(.8)
for y in (278, 320, 361, 404, 488): o.glide(445, y, .35); time.sleep(.95)
o.key('Escape'); o.key('Escape'); o.glide(840, 600, .5); time.sleep(1); o.cut(); o.shot('x5'); o.stop()

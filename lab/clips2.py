# TELA 1600 1000 1.25
from orbitlab import *
reports(); config('')
o = Orbit().start(); o.key('Escape')
o.call('open_file', group='reports-api', path='README.md'); time.sleep(1.5); o.shot('y0'); o.call('open_file', group='reports-api', path='src/csv.rs'); time.sleep(2); o.cmd('ToggleExplorer'); o.click(1233, 104); o.put(800, 560); o.shot('y1')
o.record('editor'); time.sleep(1); o.key('ctrl+p'); time.sleep(.5); o.type('report', 110); time.sleep(.7); o.key('Return'); time.sleep(1.1); o.key('ctrl+f'); time.sleep(.3); o.type('rows', 130); time.sleep(.5); o.key('Return'); time.sleep(.5); o.key('Return'); time.sleep(.5); o.key('Escape'); o.tap(143, 270, .7); time.sleep(.6); o.tap(1068, 63, .8); time.sleep(1.8); o.cut(); o.shot('y2')
o.cmd('ToggleExplorer'); o.cmd('OpenGitArea', 3); o.put(760, 330); o.shot('y3')
o.record('git'); time.sleep(1.1); o.tap(500, 429, .7); time.sleep(.6); o.tap(450, 504, .6); time.sleep(1.2); o.glide(159, 319, .8); sh('xdotool click 3'); time.sleep(.7); o.glide(420, 374, .5); time.sleep(.3); o.glide(420, 466, .6); time.sleep(.5); o.key('Escape'); o.tap(125, 165, .8); o.glide(700, 640, .6); time.sleep(2.2); o.cut(); o.shot('y4'); o.stop()

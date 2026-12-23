"""Commands whose screen lives in the sidebar, with the sidebar collapsed or focus mode on."""
from orbitlab import *
shutil.rmtree(CFG, ignore_errors=True); CFG.mkdir(parents=True); p = project('/tmp/loja2'); v = vault('/tmp/cofre2')
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\nvaults = ["/tmp/cofre2"]\n')
o = Orbit().start(); o.call('create_group', path=str(p), name='Loja'); o.call('focus', group='Loja'); time.sleep(1)
import re
def width():  # the sidebar paints its panel over x=60..300; collapsed shows terminal/editor
    f = o.shot('tmp'); return f
def step(name, cmd, focus):
    if focus: o.cmd('ToggleFocusMode'); time.sleep(.5)
    r = o.cmd(cmd); time.sleep(1); o.shot(name); print(name, r)
    o.key('Escape', 'Escape'); o.cmd('ToggleSidebar'); time.sleep(.4)
for f in (False, True):
    for c in ['CreateNote', 'RenameTag', 'ToggleNotes', 'NewWorkspace', 'ToggleExplorer']: step(('foco-' if f else 'recolhida-') + c, c, f)
o.stop()

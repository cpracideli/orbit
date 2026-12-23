from orbitlab import *
shutil.rmtree(CFG, ignore_errors=True); CFG.mkdir(parents=True); p = project('/tmp/loja2'); v = vault('/tmp/cofre2')
(CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "pt"\nglobal_hotkey = false\nvaults = ["/tmp/cofre2"]\n')
o = Orbit().start(); o.call('create_group', path=str(p), name='Loja'); o.call('focus', group='Loja'); time.sleep(1)
o.cmd('NewWorkspace'); time.sleep(1); o.shot('a'); o.key('Escape','Escape'); o.cmd('ToggleSidebar'); time.sleep(.5); o.shot('b')
o.cmd('ToggleNotes'); time.sleep(1); o.shot('c'); o.key('Escape','Escape'); o.cmd('ToggleSidebar'); time.sleep(.5); o.shot('d'); o.cmd('NewWorkspace'); time.sleep(1); o.shot('e'); time.sleep(2); o.shot('f'); o.stop()

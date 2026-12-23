import json, time, sys, os, re
from orbitlab import *
part, parts = int(sys.argv[1]), int(sys.argv[2])
CFG.mkdir(parents=True, exist_ok=True); v = vault('/tmp/cofre'); p = project('/tmp/loja')
(CFG / 'config.toml').write_text(f'api_access = "full"\nlanguage = "pt"\nvaults = ["{v}"]\nglobal_hotkey = false\n[panels]\nnotes = true\ndocker = true\nazure = true\n')
(CFG / 'snippets.toml').write_text('[[snippet]]\nname = "Ola"\ncommand = "echo ola {{nome:mundo}}"\n')
(CFG / 'layouts.toml').write_text('[[layout]]\nname = "Backend"\n[[layout.tab]]\ntitle = "API"\n[[layout.tab.pane]]\ncommands = ["echo painel um"]\n[[layout.tab.pane]]\ncwd = "src"\n')
o = Orbit().start(); print('win', o.win, o.call('app_status'))
o.shot('00-inicio')
g = o.call('create_group', path=str(p), name='Loja'); print(g); o.call('focus', group='Loja')
def fresh():
    t = o.call('create_terminal', group='Loja', command='echo ola; ls'); o.call('focus', terminal=t.get('terminal')); return t
fresh(); time.sleep(1); o.shot('01-terminal')
cmds = o.call('list_app_commands')['commands']; print(len(cmds)); (OUT / 'commands.json').write_text(json.dumps(cmds, ensure_ascii=False, indent=1))
skip = re.compile(r'^(ClosePane|MoveTabToWindow|OpenFileDialog|ThemeFromImage|CheckForUpdates|OpenProjectLink |NewWorkspace)')
mine = [c for i, c in enumerate(cmds) if i % parts == part and not skip.search(c['id'])]
for i, c in enumerate(mine):
    try:
        r = o.cmd(c['id']); time.sleep(.9)
        ok('cmd ' + c['title'], not (r or {}).get('error') and o.alive(), r); print('      ', c['id'], '->', (r or {}).get('notice'))
        o.shot(f"c{i:03d}-" + re.sub(r'\W+', '_', c['title'])[:50])
        o.key('Escape', pause=.15); o.key('Escape', pause=.15)
        if i % 12 == 11: fresh()
    except Exception as e:
        ok('cmd ' + c['title'], False, repr(e))
        if not o.alive(): print('CRASH'); o.start(); o.call('focus', group='Loja')
summary('comandos'); o.stop()

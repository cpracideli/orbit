from base import *
config(f'vaults = ["{notas}"]\n'); o = App(env=env).start(); sh(f'xdotool windowsize {o.win} {W} {H}', check=False); time.sleep(1.5); o.esc(1)
if TEMA == 'light': o.run('SelectTheme("orbit-light")')
o.run('OpenSettings'); o.look('conf-0')
# menu lateral das configuracoes: desce item a item
for i in range(1, 9): o.click(int(os.environ.get('CX', 90)), 118 + 0 + i * 36); o.look(f'conf-{i}', .8)
o.stop()

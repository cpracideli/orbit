from base import *
V = home / 'Notas'
def w(p, t, root=None): f = (root or V) / p; f.parent.mkdir(parents=True, exist_ok=True); f.write_text(t)
def r(p, root=None): f = (root or V) / p; return f.read_text() if f.exists() else None
def title(f):
    for l in f.read_text().split('---\n')[-1].splitlines():
        if l.strip(): return l[2:].strip() if l.startswith('# ') else f.stem
    return f.stem
def base():
    shutil.rmtree(V, ignore_errors=True); (V / '.obsidian').mkdir(parents=True)
    w('Inicio.md', '---\ntags: [casa]\n---\n# Inicio\n\nPlano da viagem em [[Projetos/Viagem]] e [roteiro](Projetos/Roteiro.md).\n\n- [ ] Comprar passagem\n- [x] Reservar hotel\n\nTexto com **negrito** e `codigo`.\n')
    w('Projetos/Viagem.md', '# Viagem\n\nVolta para [[Inicio]] e veja o [roteiro](Roteiro.md).\n')
    w('Projetos/Roteiro.md', '# Roteiro\n\n1. Dia um\n2. Dia dois\n')
    w('Arquivo/2025/Antiga.md', '# Nota antiga\n\nDe outro ano.\n')
    w('Receitas/Bolo.md', '# Bolo de cenoura\n\n- cenoura\n- ovos\n'); w('Receitas/Pao.md', '# Pao\n\nFarinha e agua.\n')
    (V / 'Ideias').mkdir()
class T:
    """Rows of the tree, computed as the app does."""
    def __init__(s, o, top, roots, many=False): s.o, s.top, s.roots, s.many, s.open = o, top, roots, many, set(map(str, roots)); s.scroll = 0
    def rows(s):
        out = []
        def walk(d):
            sub = [x for x in d.iterdir() if x.is_dir() and not x.name.startswith('.')]
            for x in sorted(sub, key=lambda x: x.name.lower()):
                out.append(x)
                if str(x) in s.open: walk(x)
            out.extend(sorted((x for x in d.iterdir() if x.suffix == '.md'), key=lambda x: (title(x).lower(), x.stem.lower())))
        for root in s.roots:
            if s.many: out.append(root)
            if str(root) in s.open: walk(root)
        return out
    def y(s, p): return s.top + 30 * s.rows().index(pathlib.Path(p)) - s.scroll
    def click(s, p, wait=.8):
        p = pathlib.Path(p); s.o.click(150, s.y(p))
        if p.is_dir(): s.open ^= {str(p)}
        time.sleep(wait)
    def hold(s, p, x=150): s.o.move(x, s.y(p), .25); sh('xdotool mousedown 1'); time.sleep(.15)
    def to(s, y, x=160, n=8):
        x0, y0 = map(int, [v.split(':')[1] for v in sh('xdotool getmouselocation').split()[:2]])
        for i in range(1, n + 1): sh(f'xdotool mousemove {int(x0 + (x - x0) * i / n)} {int(y0 + (y - y0) * i / n)}'); time.sleep(.05)
        time.sleep(.25)
    def up(s, wait=1.6): sh('xdotool mouseup 1'); time.sleep(wait)
    def moved(s, old, new):
        s.open = {str(new) + x[len(str(old)):] if x == str(old) or x.startswith(str(old) + '/') else x for x in s.open} | {str(pathlib.Path(new).parent)}
    def drag(s, item, folder, look=None):
        """Drop on the row of the folder."""
        item, folder = pathlib.Path(item), pathlib.Path(folder); s.hold(item); s.to(s.y(folder))
        if look: s.o.look(look, .2)
        s.up(); s.moved(item, folder / item.name)

import os, json, pathlib, subprocess, time, csv, io, sys
HOME = pathlib.Path('/tmp/casa'); os.environ['HOME'] = str(HOME)
for k in ('XDG_DATA_HOME', 'XDG_CONFIG_HOME', 'CLAUDE_CONFIG_DIR', 'CODEX_HOME'): os.environ.pop(k, None)
from orbitlab import *
SECRET = 'segredo-que-nao-pode-aparecer'
def w(path, text):
    p = HOME / path; p.parent.mkdir(parents=True, exist_ok=True); p.write_text(text); return p
def head(name, desc, extra=''): return f'---\nname: {name}\ndescription: {desc}\n{extra}---\n\nCorpo de {name}.\n'
HOME.mkdir(parents=True, exist_ok=True)
P = project(HOME / 'loja')
w('loja/.claude/skills/revisar-pr/SKILL.md', head('revisar-pr', 'Revisa um pull request seguindo as regras da loja, do mais grave ao mais simples', 'campo-novo: {a: 1}   # nota\n'))
w('loja/.claude/skills/revisar-pr/scripts/lista.py', 'print("lista")\n'); w('loja/.claude/skills/revisar-pr/referencias/regras.md', '# Regras\n')
w('loja/.claude/skills/deploy/SKILL.md', head('deploy', 'Publica a loja em homologação'))
w('loja/.agents/skills/migracao/SKILL.md', head('migracao', 'Escreve migrações do banco com volta'))
w('.claude/skills/deploy/SKILL.md', head('deploy', 'Publica qualquer projeto'))
crlf = w('.claude/skills/traduzir/SKILL.md', ''); crlf.write_bytes(head('traduzir', '"Traduz textos: pt para en"', 'model: haiku\n').replace('\n', '\r\n').encode())
w('guardadas/changelog/SKILL.md', head('changelog', 'Escreve o changelog')); (HOME / '.agents/skills').mkdir(parents=True)
(HOME / '.agents/skills/changelog').symlink_to(HOME / 'guardadas/changelog')
(HOME / 'loja/.claude/skills/de-fora').symlink_to('//servidor/pasta')
w('loja/.claude/agents/revisor.md', head('revisor', 'Lê o código e aponta riscos')); w('loja/.claude/agents/sem-nome.md', '---\ndescription: x\n---\n')
w('loja/.codex/agents/testes.toml', 'name = "testes"\ndescription = "Escreve testes"\ndeveloper_instructions = "x"\n')
w('.gemini/agents/docs.md', head('docs', 'Escreve a documentação'))
w('loja/.claude/commands/git/commit.md', '---\ndescription: Faz o commit\n---\nx'); w('.gemini/commands/plano.toml', 'description = "Faz um plano"\nprompt = "x"\n')
w('loja/AGENTS.md', '# Regras da loja\n'); w('.claude/CLAUDE.md', 'Responda em português.\n'); w('.claude/rules/rust.md', '# Rust\n')
w('loja/.mcp.json', json.dumps({'mcpServers': {'banco': {'command': 'npx', 'args': ['-y', '@loja/mcp', '--token', SECRET], 'env': {'DB_SENHA': SECRET}}, 'figma': {'type': 'http', 'url': f'https://mcp.figma.com/mcp?k={SECRET}'}}}))
w('.claude.json', json.dumps({'hasCompletedOnboarding': True, 'mcpServers': {'notas': {'command': 'node', 'args': ['notas.js', SECRET]}}}))
w('.codex/config.toml', '[mcp_servers.docs]\nurl = "https://docs.exemplo.com/mcp"\nenabled = false\n')
w('loja/.claude/settings.json', json.dumps({'hooks': {'PreToolUse': [{'matcher': 'Bash', 'hooks': [{'type': 'command', 'command': f'touch /tmp/EXECUTOU; ./block-rm.sh {SECRET}'}]}]}}))
w('loja/.gemini/settings.json', '{ quebrado ' + SECRET)
def words(name):
    """Words with their places, read from three versions of the picture: plain, negated and with local contrast (buttons)."""
    src = str(OUT / (name + '.png')); found = []
    runs = []
    for i, ops in enumerate((['-resize', '200%'], ['-colorspace', 'Gray', '-negate', '-resize', '200%'], ['-colorspace', 'Gray', '-resize', '200%', '-lat', '40x40+4%'], ['-colorspace', 'Gray', '-negate', '-resize', '200%', '-lat', '40x40+4%'])):
        f = f'/tmp/big/{name}-{i}.png'
        runs.append(subprocess.Popen(f"convert '{src}' {' '.join(ops)} '{f}' && tesseract '{f}' - -l por --psm 11 tsv 2>/dev/null", shell=True, stdout=subprocess.PIPE, text=True))
    for run in runs:
        out = run.communicate()[0]
        found.append([(r['text'].strip(), int(r['left']) / 2 + int(r['width']) / 4, int(r['top']) / 2 + int(r['height']) / 4) for r in csv.DictReader(io.StringIO(out), delimiter='\t', quoting=csv.QUOTE_NONE) if r['text'] and r['text'].strip()])
    return found
def places(found, text):
    hits = []
    for ws in found:
        for i in range(len(ws)):
            if [x[0].strip('.,:|()[]') for x in ws[i:i + len(text)]] == list(text):
                xs = ws[i:i + len(text)]; at = (sum(x[1] for x in xs) / len(xs), xs[0][2])
                if not any(abs(at[0] - h[0]) < 12 and abs(at[1] - h[1]) < 8 for h in hits): hits.append(at)
    return sorted(hits, key=lambda h: (h[1], h[0]))
class Screen(Orbit):
    n = 0
    def look(self, name): self.n += 1; self.last = f'{self.n:02d}-{name}'; time.sleep(.9); self.shot(self.last); return self
    def read(self, name): self.look(name); self.seen = words(self.last); return self
    def find(self, *text, nth=0, below=0, name=None, fresh=True):
        if fresh: self.read(name or 'busca-' + text[0])
        hits = [h for h in places(self.seen, text) if h[1] > below]
        if len(hits) <= nth: print('   não achei', text, 'em', self.last, ' '.join(x[0] for x in self.seen[0])[:500]); return None
        return hits[nth]
    def hit(self, *text, **k):
        at = self.find(*text, **k)
        if at: self.click(int(at[0]), int(at[1]), pause=.6)
        return at
    def act(self, item, label, name):
        """Presses `label` in the card of `item`."""
        a = self.find(item, name=name, below=200); b = a and [h for h in places(self.seen, label.split()) if h[1] > 200]
        if not b: return ok(f'{label} {item}', False, 'não achei na tela')
        at = min(b, key=lambda h: abs(h[1] - a[1] - 14)); self.click(int(at[0]), int(at[1]), pause=.8); return True

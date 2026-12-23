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
    out = subprocess.run(['tesseract', str(OUT / (name + '.png')), '-', '-l', 'por', '--psm', '11', 'tsv'], capture_output=True, text=True).stdout
    return [(r['text'], int(r['left']), int(r['top']), int(r['width']), int(r['height'])) for r in csv.DictReader(io.StringIO(out), delimiter='\t', quoting=csv.QUOTE_NONE) if r['text'] and r['text'].strip()]
class Screen(Orbit):
    n = 0
    def look(self, name): self.n += 1; self.last = f'{self.n:02d}-{name}'; time.sleep(1.2); self.shot(self.last); subprocess.run(['mogrify', '-path', '/tmp/big', '-resize', '200%', str(OUT / (self.last + '.png'))]); return self
    def find(self, *text, nth=0, below=0, right=0, name=None):
        """Centre of the nth place where the words follow one another."""
        self.look(name or 'busca-' + text[0]); big = OUT / (self.last + '.png'); keep = big.read_bytes(); big.write_bytes(pathlib.Path('/tmp/big', self.last + '.png').read_bytes()); ws = words(self.last); big.write_bytes(keep)
        hits = [(ws[i][1] / 2 + ws[i][3] / 4, ws[i][2] / 2 + ws[i][4] / 4) for i in range(len(ws)) if [x[0].strip('.,:') for x in ws[i:i + len(text)]] == list(text)]
        hits = sorted((h for h in hits if h[1] > below and h[0] > right), key=lambda h: h[1])
        if len(hits) <= nth: print('   não achei', text, 'em', self.last, [x[0] for x in ws][:140]); return None
        return hits[nth]
    def hit(self, *text, **k):
        at = self.find(*text, **k)
        if at: self.click(int(at[0]), int(at[1]), pause=.6)
        return at
    def text(self, name): self.look(name); return ' '.join(x[0] for x in words(self.last))

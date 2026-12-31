# TELA 1280 800 1
import os, subprocess, pathlib, json
OUT = pathlib.Path('/tmp/out'); OUT.mkdir(exist_ok=True)
(OUT / 'orbit.log').write_text('')
def run(c, **k): r = subprocess.run(c, shell=True, text=True, capture_output=True, **k); print('$', c[:80], r.returncode, (r.stdout + r.stderr)[-6000:])
os.makedirs('/tmp/s', exist_ok=True)
run('npm init -y >/dev/null; npm i --silent playwright; true', cwd='/tmp/s')
md = pathlib.Path('repo/README.md').read_text(); p = subprocess.run(['gh', 'api', 'markdown', '-f', 'mode=gfm', '-f', 'context=cpracideli/orbit', '--input', '-'] if 0 else ['gh', 'api', '-X', 'POST', 'markdown', '-f', f'text={md}', '-f', 'mode=markdown'], text=True, capture_output=True); print(p.stderr)
run('npm i --silent github-markdown-css', cwd='/tmp/s'); css = pathlib.Path('/tmp/s/node_modules/github-markdown-css/github-markdown-dark.css').read_text()
pathlib.Path('repo/_readme.html').write_text(f'<!doctype html><meta charset=utf-8><style>{css} body{{background:#0d1117;margin:0}} .markdown-body{{max-width:900px;margin:0 auto;padding:32px}}</style><article class="markdown-body">{p.stdout}</article>')
srv = subprocess.Popen(['python3', '-m', 'http.server', '8080'], cwd='repo', stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
import shutil; shutil.copy('site.mjs', '/tmp/s/site.mjs'); run('timeout 240 node site.mjs', cwd='/tmp/s'); srv.kill()

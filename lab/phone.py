# TELA 1280 800 1
from orbitlab import *
env0 = {**os.environ, 'HOME': REAL_HOME}
def run0(c, cwd=None): r = subprocess.run(c, shell=True, cwd=cwd, env=env0, text=True, capture_output=True); print('$', c[:90], r.returncode, (r.stdout + r.stderr)[-300:] if r.returncode else '')
run0('git clone -q --depth 1 -b v0.132.0 https://github.com/cpracideli/orbit /tmp/src'); run0('gh release download v0.132.0 -R cpracideli/orbit -p orbit-relay-linux-x86_64 -O /tmp/orbit-relay; chmod +x /tmp/orbit-relay')
E2E = '/tmp/src/crates/orbit-relay/web/tests/e2e'; run0('npm ci --silent && npx playwright install --with-deps chromium', E2E); shutil.copy('phone.mjs', E2E)
reports(csv=False); mock = claude_home(REPO)
s = json.loads((HOME / '.claude/settings.json').read_text()); s['permissions']['allow'] = [x for x in s['permissions']['allow'] if 'cargo' not in x]; (HOME / '.claude/settings.json').write_text(json.dumps(s))
ids = json.loads(subprocess.run(['node', '--input-type=module', '-e', "import {createIdentity as c} from '/tmp/src/crates/orbit-relay/web/crypto.js'; console.log(JSON.stringify([c(),c()]))"], text=True, capture_output=True, check=True, env=env0).stdout); me, dev = ids
config('[remote]\nrelay_url = "http://localhost:8787"\ndesktop_name = "Dana’s laptop"\n')
f = CFG / 'remote.json'; f.write_text(json.dumps({'identity': {'version': 1, 'secret_key': me['secret']}, 'devices': [{'device_id': dev['id'], 'public_key_b64': dev['publicKey'], 'name': 'Phone', 'paired_at': dt.datetime.now(dt.timezone.utc).isoformat()}]})); f.chmod(0o600)
relay = subprocess.Popen(['/tmp/orbit-relay'], env={**env0, 'ORBIT_RELAY_BIND': '127.0.0.1:8787', 'ORBIT_RELAY_PUBLIC_URL': 'http://localhost:8787', 'ORBIT_RELAY_WEB_DIR': '/tmp/src/crates/orbit-relay/web', 'ORBIT_RELAY_DISABLE_UPDATE_CHECK': '1'}, stdout=open(OUT / 'relay.log', 'w'), stderr=subprocess.STDOUT); time.sleep(1)
o = Orbit().start(); o.key('Escape')
a = o.agent('reports-api', 'Read src/report.rs and tell me in one sentence where the CSV export should go. Don’t change anything yet.', focus=True)
o.until(lambda: o.info(a).get('agent_waits_for') == 'next_task', 40); print(o.info(a))
r = subprocess.run(['node', 'phone.mjs', json.dumps({'device': dev, 'desktop': {'id': me['id'], 'publicKey': me['publicKey'], 'relayUrl': 'http://localhost:8787', 'name': 'localhost:8787', 'readOnly': False}})], cwd=E2E, env=env0, text=True, capture_output=True); print(r.stdout[-6000:], r.stderr[-3000:]); o.shot('desktop'); o.stop(); relay.kill(); mock.kill()

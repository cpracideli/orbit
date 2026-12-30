"""Fake dev.azure.com and github.com: git smart HTTP over TLS with Basic auth, slowed down, and the Azure REST list."""
import base64, http.server, json, os, ssl, subprocess, sys, threading, time
ROOT = '/tmp/remotos'; TOKENS = {'dev.azure.com': 'azpat-valido', 'github.com': 'gh-valido'}; LOG = open('/tmp/server.log', 'a')
def slow(): 
    try: return float(open('/tmp/lento').read())
    except Exception: return 0
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def auth(self, host):
        h = self.headers.get('Authorization', '')
        try: user, _, pw = base64.b64decode(h.split(' ', 1)[1]).decode().partition(':')
        except Exception: user = pw = ''
        good = pw == TOKENS.get(host)
        print(time.strftime('%X'), self.command, host, self.path.split('?')[0], 'user=' + user, 'ok' if good else ('sem-senha' if not pw else 'senha-errada'), 'url-com-token' if TOKENS.get(host, '#') in self.path else '', file=LOG, flush=True)
        return good
    def deny(self, code=401):
        self.send_response(code)
        if code == 401: self.send_header('WWW-Authenticate', 'Basic realm="x"')
        self.send_header('Content-Length', '0'); self.end_headers()
    def do_POST(self): self.do_GET()
    def do_GET(self):
        host = self.headers.get('Host', '').split(':')[0]
        path, _, query = self.path.partition('?')
        if self.server.api:
            if not self.auth('dev.azure.com'): return self.deny()
            if path.startswith('/andritz/_apis/git/repositories'):
                body = json.dumps({'value': [{'name': n, 'project': {'name': p}, 'isDisabled': d} for p, n, d in [('Vendas', 'portal', False), ('Vendas', 'loja', False), ('Vendas', 'velho', True), ('Gestão de Turbinas', 'Medições de campo', False), ('Gestão de Turbinas', 'api-turbinas', False), ('Infra', 'argo-manifests', False)]]}).encode()
                self.send_response(200); self.send_header('Content-Type', 'application/json; charset=utf-8'); self.send_header('Content-Length', str(len(body))); self.end_headers(); self.wfile.write(body); return
            return self.deny(404)
        if '/publico/' not in path and not self.auth(host): return self.deny()
        env = {**os.environ, 'GIT_PROJECT_ROOT': f'{ROOT}/{host}', 'GIT_HTTP_EXPORT_ALL': '1', 'PATH_INFO': __import__('urllib.parse').parse.unquote(path), 'QUERY_STRING': query, 'REQUEST_METHOD': self.command, 'CONTENT_TYPE': self.headers.get('Content-Type', ''), 'REMOTE_ADDR': '127.0.0.1', 'GIT_PROTOCOL': self.headers.get('Git-Protocol', ''), 'HTTP_CONTENT_ENCODING': self.headers.get('Content-Encoding', '')}
        n = int(self.headers.get('Content-Length') or 0); data = self.rfile.read(n)
        p = subprocess.Popen(['git', 'http-backend'], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        threading.Thread(target=lambda: (p.stdin.write(data), p.stdin.close()), daemon=True).start()
        head = b''
        while b'\r\n\r\n' not in head:
            c = p.stdout.read(1)
            if not c: break
            head += c
        status = 200; hs = []
        for l in head.decode().split('\r\n'):
            if l.lower().startswith('status:'): status = int(l.split()[1])
            elif ':' in l: hs.append(l.split(':', 1))
        self.send_response(status); [self.send_header(k, v.strip()) for k, v in hs]; self.send_header('Transfer-Encoding', 'chunked'); self.end_headers()
        sent = 0
        while True:
            chunk = p.stdout.read1(16384)
            if not chunk: self.wfile.write(b'0\r\n\r\n'); break
            try: self.wfile.write(b'%x\r\n' % len(chunk) + chunk + b'\r\n'); self.wfile.flush()
            except OSError: p.kill(); print('cliente saiu', file=LOG, flush=True); return
            sent += len(chunk)
            if os.path.exists('/tmp/cai') and sent > 200000: print('caiu', file=LOG, flush=True); p.kill(); self.close_connection = True; return
            if slow() and len(chunk) > 4000: time.sleep(slow())
def serve(port, api, tls):
    s = http.server.ThreadingHTTPServer(('127.0.0.1', port), H); s.api = api
    if tls: c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain('/tmp/tls/cert.pem', '/tmp/tls/key.pem'); s.socket = c.wrap_socket(s.socket, server_side=True)
    s.serve_forever()
threading.Thread(target=serve, args=(8901, True, False), daemon=True).start(); serve(8443, False, True)

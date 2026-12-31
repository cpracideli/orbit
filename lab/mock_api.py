"""Fake Anthropic Messages API: scripted answers so the real Claude Code runs offline."""
import json, sys, time, re
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
R = '/home/dev/code/reports-api/'; B = '/home/dev/code/billing-service/'; L = '/home/dev/code/landing-page/'
CSV = 'use crate::report::Report;\n\npub fn to_csv(report: &Report) -> String {\n    let mut out = String::from("region,cents\\n");\n    for row in &report.rows {\n        out.push_str(&format!("{:?},{}\\n", row.region, row.cents));\n    }\n    out\n}\n'
TEST = 'use reports_api::csv::to_csv;\nuse reports_api::report::{Report, Row};\n\n#[test]\nfn csv_has_a_header() {\n    assert!(to_csv(&Report::default()).starts_with("region,cents"));\n}\n\n#[test]\nfn csv_quotes_commas() {\n    let r = Report { rows: vec![Row { region: "South, East".into(), cents: 1250 }] };\n    assert!(to_csv(&r).contains("\\"South, East\\",1250"));\n}\n'
t = lambda s: ('text', s); u = lambda n, **k: ('tool', n, k)
plan = lambda: json.dumps({'subtasks': [dict(id=i, title=a, prompt=f'[[STEP {i}]] {a}', tier=ti, reason='', depends_on=d, changes_code=c, context=[]) for i, a, ti, d, c in [
    ('1', 'Map how reports are built', 'light', [], False), ('2', 'Export the report as CSV', 'standard', ['1'], True), ('3', 'Describe the export in the README', 'light', ['1'], True), ('4', 'Test names with a comma', 'standard', ['2'], True), ('5', 'Review everything and answer', 'heavy', ['3', '4'], False)]]})
SCENES = [ # (words of the request, [(delay, blocks), ...]) ; one entry per turn
 ('You are the planner of a coding agent orchestrator', [(3, [('plan',)])]),
 ('Find where reports are rendered', [(1.2, [u('Read', file_path=R + 'src/main.rs'), u('Bash', command='rg -n "Report" src', description='Search for Report')]), (1.6, [u('Read', file_path=R + 'tests/report.rs')]), (1.4, [t('Reports are rendered only in `src/main.rs`, from `Report::rows`.')])]),
 ('Add a CSV export', [(1.5, [t('I’ll look at how reports are built first.'), u('Read', file_path=R + 'src/report.rs'), u('Read', file_path=R + 'src/lib.rs'), u('Bash', command='ls src tests', description='List the sources')]),
    (1.5, [u('Agent', description='Map where reports are rendered', prompt='Find where reports are rendered and answer in one sentence.', subagent_type='Explore')]),
    (2, [t('Reports only leave through `Report::rows`, so the export fits in its own module.'), u('Write', file_path=R + 'src/csv.rs', content=CSV), u('Write', file_path=R + 'src/lib.rs', content='pub mod csv;\npub mod report;\n')]),
    (1.6, [u('Write', file_path=R + 'tests/csv.rs', content=TEST)]), (1.2, [u('Bash', command='cargo test', description='Run the tests')]),
    (1.5, [t('The CSV export is in place and `cargo test` passes.\n\n- `src/csv.rs` writes the `region,cents` header and one line per row\n- Names with a comma are quoted, so `South, East` stays in one column\n- `tests/csv.rs` covers the header and the quotes\n\nAmounts stay in cents, as in the model. I haven’t committed anything.')])]),
 ('tell me in one sentence where', [(1, [u('Read', file_path=R + 'src/report.rs')]), (1, [t('Put it in its own module, `src/csv.rs`, next to `Report`, because the data (`Report::rows`) is already public.\n\nI haven’t changed any files.')])]),
 ('Go ahead. Include a test', [(1.6, [u('Read', file_path=R + 'src/lib.rs')]), (1.4, [u('Write', file_path=R + 'src/csv.rs', content=CSV), u('Write', file_path=R + 'src/lib.rs', content='pub mod csv;\npub mod report;\n'), u('Write', file_path=R + 'tests/csv.rs', content=TEST)]), (1.2, [u('Bash', command='cargo test', description='Run the tests')]), (1.8, [t('The CSV export is in place and `cargo test` passes.\n\n- `to_csv` writes the `region,cents` header and one line per row\n- Names with a comma are quoted, so `South, East` stays in one column\n- `tests/csv.rs` covers both cases\n\nAmounts stay in cents. I haven’t committed anything.')])]),
 ('Now add a line about it', [(1.4, [u('Read', file_path=R + 'README.md')]), (1.2, [u('Write', file_path=R + 'README.md', content='# reports-api\n\nAdds up sales by region and exports them as CSV.\n')]), (1.2, [t('Done. The README now says that the report can be exported as CSV.')])]),
 ('Compare the totals', [(1.2, [t('I’ll check the numbers against the sample.'), u('Read', file_path=R + 'sales.json')]), (1, [u('Bash', command='cargo run --release -- --check sales.json', description='Compare the totals with the sample')]), (1, [t('They match.')])]),
 ('Choose where to store', [(1.2, [u('Read', file_path=R + 'src/report.rs')]), (1, [u('AskUserQuestion', questions=[{'question': 'Where should the reports be stored?', 'header': 'Storage', 'multiSelect': False, 'options': [{'label': 'SQLite', 'description': 'One file, nothing to install'}, {'label': 'Postgres', 'description': 'Shared by the whole team'}]}])]), (1, [t('Done.')])]),
 ('Explain the refund rules', [(1.5, [u('Read', file_path=B + 'README.md')]), (1.2, [t('Refunds go back to the card used in the payment, in up to 7 days. Above 500, a second person approves them.')])]),
 ('Review the invoice job', [(1.5, [u('Read', file_path=B + 'src/index.ts'), u('Bash', command='ls docs', description='List the docs')]), (1.5, [u('Read', file_path=B + 'docs/1.md')]), (400, [t('Done.')])]),
 ('Build the pricing page', [(1.5, [t('I’ll start from the home page.'), u('Read', file_path=L + 'src/index.ts'), u('Read', file_path=L + 'README.md')]), (1.5, [u('Write', file_path=L + 'src/pricing.ts', content='export const plans = ["Free", "Team"];\n')]), (400, [t('Done.')])]),
]
STEP = {'1': (2, 'Reports are built in `src/report.rs` and only leave through `Report::rows`.'), '2': (3, 'The export is in `src/csv.rs`.'), '3': (3, 'The README explains the export.'), '4': (3, 'The tests cover the header and names with a comma.'), '5': (3, 'The CSV export is ready: one line per region, amounts in cents, and names with a comma stay in one column. The tests pass and the README explains it.')}
FILES = {'2': ('src/csv.rs', CSV), '3': ('docs/csv.md', '# CSV export\n\nOne line per region.\n'), '4': ('tests/csv.rs', TEST)}
def text(c): return c if isinstance(c, str) else '\n'.join(b.get('text', '') for b in c or [] if b.get('type') == 'text')
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def js(self, d, code=200): o = json.dumps(d).encode(); self.send_response(code); self.send_header('content-type', 'application/json'); self.send_header('content-length', str(len(o))); self.end_headers(); self.wfile.write(o)
    def do_GET(self): self.js({})
    do_HEAD = do_GET
    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get('content-length', 0))); body = json.loads(raw or b'{}')
        if 'count_tokens' in self.path: return self.js({'input_tokens': 10})
        msgs = body.get('messages', []); names = {x.get('name') for x in body.get('tools', [])}
        asks = [i for i, m in enumerate(msgs) if m.get('role') == 'user' and not (isinstance(m.get('content'), list) and any(b.get('type') == 'tool_result' for b in m['content']))]
        last = asks[-1] if asks else 0; ask = ''; delay, blocks = .5, [t('Done.')]
        for i in reversed(asks):
            ask = text(msgs[i].get('content')); hit = next((s for s in SCENES if s[0] in ask), None)
            st = re.search(r'\[\[STEP (\d)\]\]', ask)
            if hit or st: last = i; break
        turn = sum(1 for m in msgs[last + 1:] if m.get('role') == 'assistant')
        if body.get('tools') or 'planner' in ask or 'STEP' in ask:
            if hit: delay, blocks = hit[1][min(turn, len(hit[1]) - 1)]
            elif st:
                n = st[1]; wd = re.search(r'[Ww]orking directory: ([^\s\\"]+)', raw.decode('utf-8', 'replace')); wd = wd[1] if wd else '/tmp'; delay = STEP[n][0]
                blocks = [('tool', 'Write', {'file_path': f'{wd}/{FILES[n][0]}', 'content': FILES[n][1]})] if n in FILES and turn == 0 else [t(STEP[n][1])]
        else: blocks = [t('Reports')]
        print(json.dumps({'ask': ask[:80], 'turn': turn, 'tools': sorted(names)[:40] if turn == 0 else 0, 'blocks': [b[:2] for b in blocks]})[:900], flush=True)
        time.sleep(delay)
        self.send_response(200); self.send_header('content-type', 'text/event-stream'); self.end_headers()
        def ev(k, d): self.wfile.write(f'event: {k}\ndata: {json.dumps({"type": k, **d})}\n\n'.encode()); self.wfile.flush()
        ev('message_start', {'message': {'id': 'msg_%d' % time.time_ns(), 'type': 'message', 'role': 'assistant', 'model': body.get('model', 'x'), 'content': [], 'stop_reason': None, 'stop_sequence': None, 'usage': {'input_tokens': 2100, 'output_tokens': 1, 'cache_read_input_tokens': 18000, 'cache_creation_input_tokens': 900}}})
        stop = 'end_turn'
        for i, b in enumerate(blocks):
            if b[0] == 'plan': b = t(plan())
            if b[0] == 'text': ev('content_block_start', {'index': i, 'content_block': {'type': 'text', 'text': ''}}); ev('content_block_delta', {'index': i, 'delta': {'type': 'text_delta', 'text': b[1]}})
            else:
                stop = 'tool_use'; nm = b[1] if b[1] in names or b[1] != 'Agent' else 'Task'
                ev('content_block_start', {'index': i, 'content_block': {'type': 'tool_use', 'id': 'toolu_%d%d' % (time.time_ns(), i), 'name': nm, 'input': {}}}); ev('content_block_delta', {'index': i, 'delta': {'type': 'input_json_delta', 'partial_json': json.dumps(b[2])}})
            ev('content_block_stop', {'index': i})
        ev('message_delta', {'delta': {'stop_reason': stop, 'stop_sequence': None}, 'usage': {'output_tokens': 180}}); ev('message_stop', {})
ThreadingHTTPServer(('127.0.0.1', int(sys.argv[1])), H).serve_forever()

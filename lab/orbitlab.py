"""Drives a real Orbit window under Xvfb. Coordinates are logical (before the scale)."""
import json, os, subprocess, sys, time, urllib.request, urllib.error, pathlib, shutil, textwrap, math, datetime as dt
OUT = pathlib.Path(os.environ['LAB_OUT']); OUT.mkdir(parents=True, exist_ok=True)
W, H, Z = int(os.environ['W']), int(os.environ['H']), float(os.environ['Z'])
HOME = pathlib.Path('/home/dev'); CFG = HOME / '.config/orbit'; REPO = HOME / 'code/reports-api'; BILL = HOME / 'code/billing-service'; SITE = HOME / 'code/landing-page'; VAULT = HOME / 'Notes'
def sh(cmd, cwd=None, check=False, **k):
    r = subprocess.run(cmd, shell=True, cwd=cwd, text=True, capture_output=True, **k)
    if r.returncode and check: print('!!', cmd[:100], r.stderr[-600:]); raise SystemExit(1)
    return r.stdout
REAL_HOME = os.environ['HOME']
sh(f'sudo mkdir -p {HOME} && sudo chown $(id -u):$(id -g) {HOME}'); shutil.rmtree(HOME, ignore_errors=True) if False else None
CFG.mkdir(parents=True, exist_ok=True); (HOME / '.claude').mkdir(exist_ok=True)
os.environ.update(HOME=str(HOME), CARGO_HOME=REAL_HOME + '/.cargo', RUSTUP_HOME=REAL_HOME + '/.rustup')
sh('git config --global init.defaultBranch main; git config --global user.name "Dana Reis"; git config --global user.email dana@reports.example; git config --global advice.detachedHead false')
(HOME / '.bashrc').write_text("export PS1='\\[\\e[1;34m\\]\\W\\[\\e[0m\\] $ '\nexport CARGO_TERM_COLOR=always\nalias ls='ls --color=auto'\n")
def W_(p, f, t): x = p / f; x.parent.mkdir(parents=True, exist_ok=True); x.write_text(textwrap.dedent(t).lstrip('\n'))
NOW = dt.datetime.now().replace(minute=12, second=0, microsecond=0)
PEOPLE = {'d': ('Dana Reis', 'dana@reports.example'), 'm': ('Milo Hart', 'milo@reports.example'), 'i': ('Ines Calado', 'ines@reports.example'), 'k': ('Kofi Mensah', 'kofi@reports.example')}
def commit(p, who, hours, msg, extra=''):
    n, e = PEOPLE[who]; t = (NOW - dt.timedelta(hours=hours)).strftime('%Y-%m-%dT%H:%M:%S')
    env = {**os.environ, 'GIT_AUTHOR_NAME': n, 'GIT_AUTHOR_EMAIL': e, 'GIT_COMMITTER_NAME': n, 'GIT_COMMITTER_EMAIL': e, 'GIT_AUTHOR_DATE': t, 'GIT_COMMITTER_DATE': t}
    if extra: subprocess.run('git ' + extra, shell=True, cwd=p, env=env, check=True, capture_output=True)
    else: sh('git add -A', cwd=p); subprocess.run(['git', 'commit', '-qm', msg], cwd=p, env=env, check=True)
PAST = ['Read the sales file', 'Group sales by region', 'Skip empty rows', 'Speed up the parser', 'Cover empty files', 'Rename the store module', 'Handle negative amounts', 'Update dependencies', 'Fix the total of refunds', 'Split the parser', 'Add an example file', 'Trim the region names']
def history(p, days=330):
    import random
    r = random.Random(5); hrs = sorted((r.random() ** 1.25 * days * 24 + 230 for _ in range(190)), reverse=True)
    for i, h in enumerate(hrs): commit(p, r.choices('dmik', [9, 6, 5, 3])[0], round(h + r.choice([0, 0, 1, 2])), '', f'commit -q --allow-empty -m "{PAST[i % len(PAST)]}"')
REPORT = '''
    #[derive(Debug, Clone)]
    pub struct Row {
        pub region: String,
        pub cents: i64,
    }

    #[derive(Debug, Default)]
    pub struct Report {
        pub rows: Vec<Row>,
    }

    impl Report {
        pub fn total(&self) -> i64 {
            self.rows.iter().map(|r| r.cents).sum()
        }
    }
'''
SORT = '''
    impl Report {
        pub fn sort_by_region(&mut self) {
            self.rows.sort_by(|a, b| a.region.cmp(&b.region));
        }
    }
'''
CSV = '''
    use crate::report::Report;

    pub fn to_csv(report: &Report) -> String {
        let mut out = String::from("region,cents\\n");
        for row in &report.rows {
            out.push_str(&format!("{},{}\\n", row.region, row.cents));
        }
        out
    }
'''
T_CSV = '''
    use reports_api::csv::to_csv;
    use reports_api::report::{Report, Row};

    #[test]
    fn csv_has_a_header() {
        assert!(to_csv(&Report::default()).starts_with("region,cents"));
    }

    #[test]
    fn csv_quotes_commas() {
        let r = Report { rows: vec![Row { region: "South, East".into(), cents: 1250 }] };
        assert_eq!(to_csv(&r), "region,cents\\n\\"South, East\\",1250\\n");
    }
'''
T_REPORT = '''
    use reports_api::report::{Report, Row};

    fn sample() -> Report {
        let row = |region: &str, cents| Row { region: region.into(), cents };
        Report { rows: vec![row("South", 1250), row("North", 750)] }
    }

    #[test]
    fn total_sums_every_row() {
        assert_eq!(sample().total(), 2000);
    }
'''
def reports(p=REPO, csv=True, dirty=True):
    shutil.rmtree(p, ignore_errors=True); p.mkdir(parents=True); g = lambda c: sh('git ' + c, cwd=p, check=True); g('init -q')
    W_(p, 'Cargo.toml', '[package]\nname = "reports-api"\nversion = "0.3.0"\nedition = "2021"\n\n[lib]\ntest = false\ndoctest = false\n\n[[bin]]\nname = "reports-api"\npath = "src/main.rs"\ntest = false\n'); W_(p, '.gitignore', 'target/\n.env\n'); W_(p, 'src/lib.rs', 'pub mod report;\n'); W_(p, 'src/report.rs', REPORT)
    W_(p, 'src/main.rs', 'use reports_api::report::Report;\n\nfn main() {\n    println!("total: {}", Report::default().total());\n}\n'); history(p); commit(p, 'd', 214, 'Model the report rows')
    W_(p, 'tests/report.rs', T_REPORT); commit(p, 'd', 209, 'Test the report total')
    W_(p, 'README.md', '# reports-api\n\nAdds up sales by region.\n\n## Run\n\n```bash\ncargo test\n```\n'); commit(p, 'm', 190, 'Explain how to run it'); g('tag v0.3.0')
    g('checkout -q -b feature/regions'); W_(p, 'src/report.rs', textwrap.dedent(REPORT) + textwrap.dedent(SORT)); commit(p, 'i', 168, 'Sort the rows by region')
    W_(p, 'tests/report.rs', textwrap.dedent(T_REPORT) + '\n#[test]\nfn sorts_by_region() {\n    let mut r = sample();\n    r.sort_by_region();\n    assert_eq!(r.rows[0].region, "North");\n}\n'); commit(p, 'i', 163, 'Test sorting by region')
    g('checkout -q main'); W_(p, 'docs/versions.md', '# Versions\n\nWe use semantic versioning.\n'); commit(p, 'm', 150, 'Document the versions'); commit(p, 'd', 142, '', 'merge -q --no-ff feature/regions -m "Merge feature/regions"')
    W_(p, 'Cargo.toml', '[package]\nname = "reports-api"\nversion = "0.4.0"\nedition = "2021"\n\n[lib]\ntest = false\ndoctest = false\n\n[[bin]]\nname = "reports-api"\npath = "src/main.rs"\ntest = false\n'); commit(p, 'd', 120, 'Version 0.4.0'); g('tag v0.4.0')
    g('checkout -q -b fix/rounding'); W_(p, 'docs/money.md', '# Money\n\nTotals stay in cents. Round only on screen.\n'); commit(p, 'k', 96, 'Keep totals in cents, no rounding'); g('checkout -q main')
    W_(p, 'sales.json', '[{"region":"South","orders":42,"cents":125000},{"region":"North","orders":17,"cents":75000},{"region":"Southeast","orders":88,"cents":310500}]\n'); commit(p, 'k', 74, 'Add sample sales'); commit(p, 'd', 70, '', 'merge -q --no-ff fix/rounding -m "Merge fix/rounding"')
    g('checkout -q -b feature/pdf-export'); W_(p, 'docs/pdf.md', '# PDF export\n\nOne page per region.\n'); commit(p, 'i', 52, 'Sketch the PDF export'); g('checkout -q main')
    W_(p, 'rustfmt.toml', 'max_width = 100\n'); commit(p, 'm', 47, 'Format with 100 columns')
    if csv:
        g('checkout -q -b feature/csv-export'); W_(p, 'src/lib.rs', 'pub mod csv;\npub mod report;\n'); W_(p, 'src/csv.rs', CSV); commit(p, 'd', 26, 'Export the report as CSV')
        W_(p, 'tests/csv.rs', T_CSV); commit(p, 'd', 22, 'Test the CSV with a comma in the name')
        if dirty: W_(p, 'README.md', '# reports-api\n\nAdds up sales by region and exports them as CSV.\n\n## Run\n\n```bash\ncargo test\n```\n')
    sh('cargo build -q --tests 2>&1; cargo generate-lockfile -q', cwd=p); 
    if csv: sh('git add Cargo.lock && git commit -q --amend --no-edit --no-verify Cargo.lock', cwd=p)
    return p
def other(p, name, lines):
    shutil.rmtree(p, ignore_errors=True); p.mkdir(parents=True); sh('git init -q', cwd=p)
    W_(p, 'README.md', f'# {name}\n'); W_(p, 'src/index.ts', 'export const version = "1.0.0";\n'); W_(p, 'package.json', '{"name":"%s","scripts":{"test":"node --test","build":"tsc"}}\n' % p.name)
    for i, l in enumerate(lines): W_(p, f'docs/{i}.md', f'# {l}\n'); commit(p, 'dmik'[i % 4], 90 - i * 9, l)
    return p
def vault():
    v = VAULT; shutil.rmtree(v, ignore_errors=True); (v / '.obsidian').mkdir(parents=True)
    W_(v, 'Projects/Reports API.md', '''
        ---
        status: in progress
        tags: [reports, release]
        ---
        # Reports API

        Adds up sales by region. The next version exports them as **CSV**, see [[CSV export]].

        ## Before the release

        - [x] Header with the column names
        - [x] Quote names with a comma
        - [ ] Totals by month
        - [ ] Update the [[Release checklist]]

        > [!tip] Money stays in cents
        > Round only on screen, never in the file.

        | Region | Orders | Total |
        | --- | ---: | ---: |
        | South | 42 | 1,250.00 |
        | North | 17 | 750.00 |

        ```bash
        cargo test
        ```
        ''')
    W_(v, 'Projects/CSV export.md', '# CSV export\n\nPart of [[Reports API]].\n'); W_(v, 'Projects/Release checklist.md', '# Release checklist\n\n- [ ] Tests\n- [ ] Changelog\n')
    W_(v, 'Ideas/PDF export.md', '# PDF export\n\nOne page per region.\n'); W_(v, 'Ideas/Shared filters.md', '# Shared filters\n'); W_(v, 'Meetings/Weekly sync.md', '# Weekly sync\n\nSee [[Reports API]].\n'); W_(v, 'Inbox.md', '# Inbox\n\n- Ask about totals by month\n')
KEY = 'fake-key-for-local-mock-only'
def claude_home(*dirs):
    (HOME / '.claude/settings.json').write_text(json.dumps({'permissions': {'defaultMode': 'default', 'allow': ['Write', 'Edit', 'Read', 'Bash(cargo test:*)', 'Bash(ls:*)', 'Bash(rg:*)', 'Bash(grep:*)']}, 'spinnerTipsEnabled': False}))
    (HOME / '.claude.json').write_text(json.dumps({'hasCompletedOnboarding': True, 'hasSeenAutoDefaultNudge': True, 'lspRecommendationDisabled': True, 'lspRecommendationIgnoredCount': 9, 'theme': 'dark', 'customApiKeyResponses': {'approved': [KEY[-20:]], 'rejected': []}, 'projects': {str(p): {'hasTrustDialogAccepted': True, 'hasCompletedProjectOnboarding': True} for p in dirs}}))
    return subprocess.Popen([sys.executable, 'mock_api.py', '8899'], stdout=open(OUT / 'mock.log', 'w'), stderr=subprocess.STDOUT)
def config(extra='', group='reports-api'):
    (CFG / 'config.toml').write_text('api_access = "full"\nlanguage = "en"\nglobal_hotkey = false\n' + extra)
class Orbit:
    def __init__(self):
        e = {k: v for k, v in os.environ.items() if not k.startswith(('CLAUDE', 'ANTHROPIC', 'GITHUB', 'RUNNER', 'ACTIONS')) and k not in ('CI', 'WAYLAND_DISPLAY')}
        self.env = {**e, 'ICED_BACKEND': 'wgpu', 'WGPU_BACKEND': 'vulkan', 'ORBIT_NO_UPDATE_CHECK': '1', 'WINIT_UNIX_BACKEND': 'x11', 'SHELL': '/bin/bash', 'IS_SANDBOX': '1', 'ANTHROPIC_BASE_URL': 'http://127.0.0.1:8899', 'ANTHROPIC_API_KEY': KEY, 'CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC': '1', 'DISABLE_AUTOUPDATER': '1', 'XCURSOR_SIZE': str(int(24 * Z)), 'ORBIT_CONFIG_DIR': str(CFG)}
        self.n = 0; self.at = (W / Z / 2, H / Z / 2); self.rec = None
    def start(self):
        (CFG / 'api.json').unlink(missing_ok=True); self.log = open(OUT / 'orbit.log', 'a')
        self.p = subprocess.Popen([os.environ['ORBIT_EXE']], env=self.env, stdout=self.log, stderr=self.log, cwd=REPO)
        for _ in range(150):
            if (CFG / 'api.json').exists(): break
            time.sleep(.2)
        for _ in range(50):
            ids = sh(f'xdotool search --pid {self.p.pid} || xdotool search --name Orbit').split()
            if ids: self.win = ids[-1]; break
            time.sleep(.2)
        time.sleep(1); sh(f'xdotool windowmove {self.win} 0 0 windowsize {self.win} {W} {H}'); time.sleep(2); sh(f'xdotool windowfocus {self.win}'); return self
    def call(self, tool, **a):
        i = json.loads((CFG / 'api.json').read_text()); r = urllib.request.Request(i['url'] + '/v1/call', json.dumps({'tool': tool, 'arguments': a}).encode(), {'Authorization': 'Bearer ' + i['token'], 'Content-Type': 'application/json'})
        try: d = json.load(urllib.request.urlopen(r, timeout=60))
        except urllib.error.HTTPError as e: d = json.load(e)
        if not d.get('ok'): print('call', tool, a, d.get('error')); return {}
        return d.get('result') or {}
    def cmd(self, id, wait=1): r = self.call('run_app_command', id=id); time.sleep(wait); return r
    def key(self, *ks, pause=.25):
        for k in ks: sh(f'xdotool key --window {self.win} --clearmodifiers {k}'); time.sleep(pause)
    def type(self, t, delay=12, pause=.3): subprocess.run(['xdotool', 'type', '--window', self.win, '--delay', str(delay), t]); time.sleep(pause)
    def put(self, x, y): sh(f'xdotool mousemove {int(x * Z)} {int(y * Z)}'); self.at = (x, y)
    def glide(self, x, y, secs=.6):
        x0, y0 = self.at; n = max(2, int(secs * 50)); c = []
        for i in range(1, n + 1): k = i / n; k = k * k * (3 - 2 * k); c.append(f'mousemove {int((x0 + (x - x0) * k) * Z)} {int((y0 + (y - y0) * k) * Z)} sleep 0.017')
        sh('xdotool ' + ' '.join(c)); self.at = (x, y)
    def click(self, x, y, b=1, pause=.4): self.put(x - 2, y); time.sleep(.15); self.put(x, y); time.sleep(.2); sh(f'xdotool mousedown {b}'); time.sleep(.12); sh(f'xdotool mouseup {b}'); time.sleep(pause)
    def tap(self, x, y, secs=.6, pause=.4): self.glide(x, y, secs); time.sleep(.2); sh('xdotool mousedown 1'); time.sleep(.1); sh('xdotool mouseup 1'); time.sleep(pause)
    def shot(self, name, wait=1.2, hide=True):
        time.sleep(wait); self.n += 1
        sh(f'import -window root -define png:compression-level=9 {OUT}/{name}.png'); print('shot', name, flush=True)
    def record(self, name): self.name = name; self.rec = subprocess.Popen(f'exec ffmpeg -v error -y -f x11grab -framerate 30 -draw_mouse 1 -video_size {W}x{H} -i {os.environ["DISPLAY"]} -c:v libx264 -preset ultrafast -crf 6 -pix_fmt yuv420p {OUT}/{name}.raw.mkv', shell=True, stdin=subprocess.PIPE); time.sleep(.8)
    def cut(self):
        self.rec.stdin.write(b'q'); self.rec.stdin.flush(); self.rec.wait(20)
        sh(f'ffmpeg -v error -y -ss 0.4 -i {OUT}/{self.name}.raw.mkv -c:v libx264 -preset veryslow -crf 21 -profile:v high -pix_fmt yuv420p -movflags +faststart -an {OUT}/{self.name}.mp4', check=True); print('clip', self.name, sh(f'ffprobe -v error -show_entries format=duration,size -of csv=p=0 {OUT}/{self.name}.mp4').strip(), flush=True)
    def agent(self, group, prompt, focus=False): return self.call('start_agent', group=group, agent='claude', prompt=prompt, focus=focus).get('terminal')
    def info(self, t): return next((a for a in self.call('list_agents').get('open', []) if a.get('terminal', a.get('id')) == t), {})
    def until(self, f, s=40):
        e = time.time() + s
        while time.time() < e:
            if f(): return True
            time.sleep(.4)
        print('timeout'); return False
    def stop(self): self.p.terminate()

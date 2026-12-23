prs = out / 'prs.json'
def pr(n, branch, title, checks): return dict(number=n, title=title, url=f'https://github.com/acme/loja/pull/{n}', state='OPEN', isDraft=False, headRefName=branch, headRefOid='a' * 40, isCrossRepository=False, statusCheckRollup=[dict(name=k, conclusion=v) for k, v in checks.items()])
put = lambda **c: prs.write_text(json.dumps([pr(41, 'main', 'Tela de login', c)]))
put(test='', lint='SUCCESS'); g('remote', 'add', 'origin', 'https://github.com/acme/loja.git'); env['FAKE_GH'] = str(prs)
if WIN:
    src = 'using System;using System.IO;class P{static int Main(string[] a){string f=Environment.GetEnvironmentVariable("FAKE_GH");File.AppendAllText(f+".log",string.Join(" ",a)+"\\n");Console.Write(File.ReadAllText(f));return 0;}}'
    print(subprocess.run(['powershell', '-NoProfile', '-Command', "Add-Type -TypeDefinition '%s' -OutputAssembly '%s' -OutputType ConsoleApplication" % (src, bins / 'gh.exe')], capture_output=True, text=True))
else: (bins / 'gh').write_text('#!/bin/sh\necho "$(date +%T) $@" >> "$FAKE_GH.log"\ncat "$FAKE_GH"\n'); os.chmod(bins / 'gh', 0o755)

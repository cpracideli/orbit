"""Fictitious repositories for the statistics screen, written with git fast-import."""
import random, subprocess, pathlib, shutil, datetime as dt
PEOPLE = [ # name, email, weight, first day ago, last day ago, zone
 ('Marina Teles','marina@loja.exemplo',30,480,0,'-0300'),('Otávio Brandão','otavio@loja.exemplo',22,420,20,'-0300'),
 ('Ines Calado','ines@loja.exemplo',16,300,0,'+0100'),('Rui Peixoto','rui@loja.exemplo',10,260,90,'+0000'),
 ('Lia Monteiro','lia@loja.exemplo',9,200,0,'-0300'),('Teo Vasques','teo@loja.exemplo',7,150,5,'-0300'),
 ('robo-de-versao','noreply@loja.exemplo',6,400,0,'+0000'),('Vera Lins','vera@loja.exemplo',5,350,200,'-0300'),
 ('Caetano Mota','caetano@loja.exemplo',3,100,30,'-0300'),('Nilo Prates','nilo@loja.exemplo',2,60,2,'-0300'),
 ('Dora Falcão','dora@loja.exemplo',1,45,40,'-0300')]
ALIASES = {'Marina Teles': ('Teles, Marina','marina.teles@casa.exemplo'), 'Lia Monteiro': ('lia','lia@loja.exemplo')}
HOURS = [0]*7+[2,9,18,16,11,5,12,20,18,14,9,4,2,2,3,2,1]
def write(path, days=500, scale=1.0, people=PEOPLE, seed=7, fixed=None):
    p = pathlib.Path(path); shutil.rmtree(p, ignore_errors=True); p.mkdir(parents=True)
    subprocess.run(['git','init','-q','-b','main'], cwd=p, check=True)
    r = random.Random(seed); now = dt.datetime.now(dt.timezone.utc); rows = []
    for ago in range(days, -1, -1):
        day = (now - dt.timedelta(days=ago)).date()
        week = [.15,1.2,1.5,1.3,1.4,.8,.1][(day.weekday()+1)%7]
        for name, email, weight, first, last, zone in people:
            if not last <= ago*480/days*1.0 <= first+20 and fixed is None: continue
            n = r.random()*weight/14*week*scale; n = int(n) + (r.random() < n-int(n))
            for _ in range(n):
                hour = r.choices(range(24), HOURS)[0]; off = int(zone[:3])
                ts = int(dt.datetime(day.year,day.month,day.day,hour,r.randrange(60),tzinfo=dt.timezone.utc).timestamp()) - off*3600
                who = (name, email)
                if name in ALIASES and r.random() < .2: who = ALIASES[name]
                rows.append((ts, who, zone))
    rows.sort(key=lambda x: x[0])
    f = subprocess.Popen(['git','fast-import','--quiet'], cwd=p, stdin=subprocess.PIPE)
    out = []
    for i, (ts, (n, e), z) in enumerate(rows):
        ref = 'refs/heads/nova-vitrine' if i > len(rows)-12 else 'refs/heads/main'
        body = f'file{i%400}: ajusta {i}'.encode()
        out.append(f'commit {ref}\nmark :{i+1}\nauthor {n} <{e}> {ts} {z}\ncommitter {n} <{e}> {ts} {z}\ndata {len(body)}\n'.encode()+body+b'\n'+(f'from :{i}\n'.encode() if i else b'')+f'M 100644 inline f{i%400}.txt\ndata 2\nx\n'.encode()+b'\n')
    f.stdin.write(b''.join(out)); f.stdin.close(); f.wait()
    subprocess.run(['git','reset','-q','--hard','main'], cwd=p, check=True)
    print(path, len(rows), 'commits'); return p
if __name__ == '__main__':
    import sys; write(sys.argv[1], scale=float(sys.argv[2]) if len(sys.argv)>2 else 1.0)

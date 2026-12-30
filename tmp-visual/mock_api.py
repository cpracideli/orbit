"""Fake Anthropic Messages API + hook receiver, for testing the real Claude Code TUI offline."""
import json,sys,time,threading
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
LOG=open('/tmp/mock-log.jsonl','a',buffering=1)
DECIDE='/tmp/mock-decision.json'
import os
class H(BaseHTTPRequestHandler):
    def log_message(self,*a):pass
    def do_GET(self):
        self.send_response(200);self.send_header('content-type','application/json');self.end_headers();self.wfile.write(b'{}')
    do_HEAD=do_GET
    def do_POST(self):
        n=int(self.headers.get('content-length',0)); raw=self.rfile.read(n)
        try: body=json.loads(raw)
        except Exception: body={}
        if self.path.startswith('/hook'):
            LOG.write(json.dumps({'t':time.time(),'hook':self.path,'hdr':dict(self.headers),'body':body})+'\n')
            out=b'{}'
            if body.get('hook_event_name')=='PermissionRequest':
                t0=time.time()
                while time.time()-t0<120:
                    if os.path.exists(DECIDE):
                        out=open(DECIDE,'rb').read(); os.unlink(DECIDE); break
                    # detect disconnect
                    import select,socket
                    r,_,_=select.select([self.connection],[],[],0.2)
                    if r and self.connection.recv(1,socket.MSG_PEEK)==b'':
                        LOG.write(json.dumps({'t':time.time(),'hook':'client-gone'})+'\n'); return
            self.send_response(200);self.send_header('content-type','application/json');self.send_header('content-length',str(len(out)));self.end_headers();self.wfile.write(out);return
        LOG.write(json.dumps({'t':time.time(),'api':self.path,'model':body.get('model'),'nmsg':len(body.get('messages',[])),'tools':len(body.get('tools',[]))})+'\n')
        if 'count_tokens' in self.path:
            self.send_response(200);self.send_header('content-type','application/json');self.end_headers();self.wfile.write(b'{"input_tokens":10}');return
        msgs=body.get('messages',[])
        tail=[]
        for m in reversed(msgs):
            if m.get('role')=='assistant': break
            mc=m.get('content'); tail+= [{'type':'text','text':mc}] if isinstance(mc,str) else (mc or [])
        c=tail
        texts=c if isinstance(c,str) else ' '.join(b.get('text','') for b in c or [] if b.get('type')=='text')
        has_result=isinstance(c,list) and any(b.get('type')=='tool_result' for b in c)
        blocks=[]
        import re
        dump=json.dumps(c)
        miss=re.search(r'no file at (\S+?\.md)',dump)
        if has_result and miss:
            blocks=[('tool','Write',{'file_path':miss[1],'content':'# Plano\n1. Criar o arquivo\n2. Testar\n'})]
        elif has_result and 'plans/' in dump and 'created' in dump:
            blocks=[('tool','ExitPlanMode',{})]
        elif body.get('tools') and not has_result and 'imagens antigas' in texts:
            blocks=[('tool','Bash',{'command':'cd imagens\nfind . -name "*.tmp" -mtime +30 -print > /tmp/antigas.txt\nxargs rm < /tmp/antigas.txt','description':'Limpa'})]
        elif body.get('tools') and not has_result and ('RUN' in texts or 'totais' in texts):
            blocks=[('text','Vou rodar.'),('tool','Bash',{'command':'npm test && touch /tmp/lab-proof','description':'Compila o projeto'})]
        elif body.get('tools') and not has_result and 'cabe\u00e7alho' in texts:
            blocks=[('tool','Write',{'file_path':os.environ.get('LABSITE','/tmp')+'/src/cabecalho.ts','content':'\n'.join('linha %d'%i for i in range(40))+'\n'}),('tool','Write',{'file_path':os.environ.get('LABSITE','/tmp')+'/data.json','content':'{}\n'})]
        elif body.get('tools') and not has_result and 'EDIT' in texts:
            blocks=[('tool','Write',{'file_path':os.environ.get('LAB','/tmp')+'/novo.txt','content':'ola\nmundo\n'})]
        elif body.get('tools') and not has_result and 'PLANEJE' in texts:
            blocks=[('tool','ExitPlanMode',{'plan':'# Plano\n1. Criar o arquivo\n2. Testar'})]
        elif body.get('tools') and not has_result and ('ASK' in texts or 'banco' in texts):
            blocks=[('tool','AskUserQuestion',{'questions':[{'question':'Qual banco usar para os pedidos?','header':'Banco','multiSelect':False,'options':[{'label':'SQLite','description':'simples'},{'label':'Postgres','description':'robusto'}]}]})]
        elif 'planejador de um orquestrador' in texts:
            blocks=[('text',json.dumps({'subtasks':[{'id':'1','title':'Ler o projeto','prompt':'Leia o README','tier':'light','reason':'leitura','depends_on':[],'changes_code':False},{'id':'2','title':'Criar arquivo','prompt':'EDITAR arquivo','tier':'standard','reason':'codigo','depends_on':['1'],'changes_code':True}]}))]
        elif body.get('tools') and ('DEMORA' in json.dumps(msgs) or 'inicial nova' in json.dumps(msgs)):
            lab=os.environ.get('LAB','/tmp')
            blocks=[('wait',''),('text','Pronto.')] if has_result else [('text','Vou ler antes de mudar.'),('tool','Read',{'file_path':os.environ.get('LABSITE',lab)+'/README.md'}),('tool','Read',{'file_path':os.environ.get('LABSITE',lab)+'/src/main.rs'}),('tool','Bash',{'command':'ls src','description':'Lista'})]
        elif body.get('tools') and not has_result and 'LEIA' in texts:
            blocks=[('text','Vou ler os arquivos principais primeiro.'),('tool','Read',{'file_path':os.environ.get('LAB','/tmp')+'/README.md'}),('tool','Read',{'file_path':os.environ.get('LAB','/tmp')+'/src/main.rs'})]
        else:
            time.sleep(1)
            blocks=[('text','Pronto. **O total agora soma por cliente** e o teste cobre lista vazia.\n\n- `src/main.rs`: a soma usa o valor em centavos\n- `src/app.ts`: sem mudança\n\nFalta rodar `cargo test` no CI.')]
        planner='You are the planner of a coding agent orchestrator' in texts
        if planner:
            time.sleep(4)
            S=lambda i,t,tier,dep,code,ctx: {'id':i,'title':t,'prompt':'[[ETAPA %s]] %s'%(i,t),'tier':tier,'reason':'x','depends_on':dep,'changes_code':code,'context':ctx}
            if 'DIRETO' in texts: plan=[]
            elif 'This request was sent to a single agent' in texts: plan=[S('1','Ler o módulo de pedidos','light',[],False,['src/main.rs']),S('2','Criar a exportação em CSV','standard',['1'],True,['src/main.rs']),S('3','Atualizar o guia','light',['1'],True,['docs/guia.md']),S('4','Escrever os testes da exportação','standard',['2'],True,['src']),S('5','Revisar tudo e responder','heavy',['2','3','4'],False,[])]
            else: plan=[S('1','Ler o projeto','light',[],False,[]),S('2','Criar arquivo','standard',['1'],True,[])]
            blocks=[('text','isto não é um plano' if 'RUIM' in texts else json.dumps({'subtasks':plan},ensure_ascii=False))]
        etapa=re.search(r'\[\[ETAPA (\d)\]\]',texts)
        etapa_all=re.search(r'\[\[ETAPA (\d)\]\]',json.dumps(msgs))
        if etapa_all and not planner:
            n=etapa_all[1]; wd=re.search(r'[Ww]orking directory: ([^\s\\"]+)',raw.decode('utf-8','replace')); wd=wd[1] if wd else '/tmp'
            files={'2':'src/exporta.rs','3':'docs/exportar.md','4':'src/exporta_test.rs'}
            LOG.write(json.dumps({'etapa':n,'model':body.get('model'),'wd':wd,'prompt':texts[:3000],'result':has_result})+'\n')
            if n in files and not has_result: time.sleep(3); blocks=[('tool','Write',{'file_path':wd+'/'+files[n],'content':'// etapa %s\n'%n})]
            else: time.sleep(3); blocks=[('text',{'1':'Os pedidos ficam em `src/main.rs`, somados por cliente.','5':'A exportação em CSV está pronta: `src/exporta.rs` gera um arquivo com nome e total por cliente, os testes cobrem lista vazia e nomes com vírgula, e o guia explica como usar.\n\nNão rodei os testes neste computador.'}.get(n,'Feito.'))]
        elif 'dividiu este pedido em tasks' in texts or 'CSV' in texts: blocks=[('text','Entendi. Sigo daqui.')] if not planner else blocks
        refuse=open('/tmp/mock-refuse').read().strip() if os.path.exists('/tmp/mock-refuse') else ''
        if refuse and refuse in str(body.get('model')):
            out=json.dumps({'type':'error','error':{'type':'not_found_error','message':'model: '+str(body.get('model'))}}).encode(); self.send_response(404);self.send_header('content-type','application/json');self.send_header('content-length',str(len(out)));self.end_headers();self.wfile.write(out);return
        if 'webhook' in json.dumps(msgs):
            out=b'{"type":"error","error":{"type":"invalid_request_error","message":"Limite de contexto passado"}}'; self.send_response(400);self.send_header('content-type','application/json');self.send_header('content-length',str(len(out)));self.end_headers();self.wfile.write(out);return
        self.send_response(200);self.send_header('content-type','text/event-stream');self.end_headers()
        def ev(t,d):
            d['type']=t; self.wfile.write(f'event: {t}\ndata: {json.dumps(d)}\n\n'.encode()); self.wfile.flush()
        ev('message_start',{'message':{'id':'msg_%d'%time.time_ns(),'type':'message','role':'assistant','model':body.get('model','x'),'content':[],'stop_reason':None,'stop_sequence':None,'usage':{'input_tokens':100,'output_tokens':1,'cache_read_input_tokens':0,'cache_creation_input_tokens':0}}})
        stop='end_turn'
        for i,b in enumerate(blocks):
            if b[0]=='wait':
                time.sleep(240); continue
            if b[0]=='text':
                ev('content_block_start',{'index':i,'content_block':{'type':'text','text':''}})
                ev('content_block_delta',{'index':i,'delta':{'type':'text_delta','text':b[1]}})
            else:
                stop='tool_use'
                ev('content_block_start',{'index':i,'content_block':{'type':'tool_use','id':'toolu_%d'%time.time_ns(),'name':b[1],'input':{}}})
                ev('content_block_delta',{'index':i,'delta':{'type':'input_json_delta','partial_json':json.dumps(b[2])}})
            ev('content_block_stop',{'index':i})
        ev('message_delta',{'delta':{'stop_reason':stop,'stop_sequence':None},'usage':{'output_tokens':20}})
        ev('message_stop',{})
ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()

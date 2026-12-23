# Comentar o diff e mandar ao agente

Depois que um agente muda o código, você revisa o diff no Orbit e escreve o que quer mudar em
cada linha. No fim, todos os comentários vão numa mensagem só, sem copiar nome de arquivo nem
número de linha.

## Como usar

1. Abra o painel Git (`Ctrl+Shift+G`) ou a área de Git, no arquivo que quer revisar.
2. Clique no **número da linha**, escreva o comentário e aperte Enter. Clicar noutra linha
   guarda o que já estava escrito.
3. Na barra de baixo, escolha para quem mandar e clique em **Enviar ao agente**.

A lista de destinos traz os agentes abertos na pasta desse repositório (ou dessa worktree) e um
agente novo. O agente novo abre na raiz do repositório e recebe os comentários quando termina de
iniciar.

O diff de um commit no histórico também aceita comentários; a mensagem diz de que commit é a
linha.

## Pelo celular

1. No projeto, abra **Git** e o arquivo.
2. Toque na linha, escreva e toque em **Guardar**. Tocar fora da folha também guarda. Tocar num
   comentário já feito permite corrigir ou apagar.
3. Em **Ver e enviar**, confira a mensagem inteira, escolha o agente e toque em **Enviar**.

Os comentários entram na fila do projeto (`docs/QUEUE.md`): saem quando o agente está livre e não
respondem a uma pergunta que ele tenha aberta. Se o computador não aceitar a mensagem, eles voltam
para o diff. Ficam na memória do celular, à parte dos comentários feitos no computador, e somem se
o app for fechado antes do envio.

Funciona com um computador que mostra a fila no celular. O `orbit-server` ainda não tem fila, então
lá o diff continua só para leitura.

## O que o agente recebe

```text
Revisei o código e deixei comentários. Faça os ajustes pedidos em cada ponto:

1. src/login.rs:12
> let token = read_token();
trate o erro aqui

2. src/login.rs:30 (linha removida)
> log::debug!("ok");
por que tirou este log?
```

Quando o agente está aberto noutra pasta, a mensagem diz de onde partem os caminhos.

## Bom saber

- O painel e a área de Git mostram os mesmos comentários. Eles ficam por repositório, na
  memória, e somem quando o Orbit fecha ou quando são enviados.
- Se o arquivo muda, o comentário acompanha a linha pelo texto. Se a linha some, ele continua na
  lista da barra e vai na mensagem.
- Com uma pergunta aberta na tela do agente (uma permissão, por exemplo), o Orbit não manda
  nada: o Enter responderia à pergunta no seu lugar. Os comentários ficam guardados.
- O mesmo cuidado vale para todo texto que espera um agente abrir, como em "Corrigir com
  agente": se ele pergunta antes se você confia na pasta, o Orbit espera a sua resposta.

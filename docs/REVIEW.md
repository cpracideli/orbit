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

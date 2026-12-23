# Fila de pedidos para os agentes

Escreva o que vem depois enquanto os agentes trabalham. O Orbit manda um pedido por vez, quando
um agente do projeto termina o que estava fazendo.

## Como usar

1. Abra a fila pela paleta (**Fila de pedidos**), pelo botão **Fila** na lista de agentes ou
   pelo aviso `2 na fila` na barra de status.
2. Escreva o pedido e aperte Enter. Shift+Enter quebra a linha.
3. Em **Para**, escolha uma aba ou deixe em **Primeiro agente livre**. Com vários agentes no
   mesmo projeto, cada um pega o próximo quando fica livre.

Na lista dá para mudar a ordem, editar e apagar o que ainda não saiu. O que está rodando e o que
terminou mostram em que aba e por quanto tempo.

## Pelo celular

Na tela do projeto, abaixo das abas abertas, o app do celular mostra a mesma fila: o que está
rodando, o que espera e o que terminou. Dá para pôr um pedido, escolher o agente, tirar um que
ainda não saiu, pausar e retomar. Na tela larga do navegador ela fica no painel **Fila**. Mudar a
ordem e editar continuam só no computador.

- Um pedido mostra o texto inteiro. Se a fila for grande demais para o relay, o app diz qual texto
  foi cortado; no computador ele está inteiro.
- Um pedido feito sem conexão aparece como "Enviando ao computador…" e vai quando ela voltar.
  Tocar duas vezes, ou cair no meio do envio, não põe o pedido duas vezes.
- Convidados de um link de compartilhamento não veem a fila.
- Precisa do Orbit do computador e do relay atualizados. Com um dos dois antigo, a fila só não
  aparece no celular. O `orbit-server` ainda não tem fila.

## Quando um pedido sai

O agente precisa estar aberto no projeto da fila, parado e com o campo dele vazio. O Orbit
espera quando:

- há uma permissão ou uma pergunta aberta: o Enter responderia no seu lugar;
- você está escrevendo no agente: o pedido entraria no meio do seu texto.

A tela da fila diz qual é o motivo.

## Quando a fila pausa sozinha

- **Um agente parou no meio de um pedido**, por Esc, erro ou limite de uso. O que vinha depois
  podia depender desse pedido, então a fila espera você olhar e clicar em **Retomar**.
- **O Orbit foi reaberto.** Os pedidos que não saíram ficam guardados em `agent_queue.json`, na
  pasta de configuração, e voltam pausados. O que já tinha saído está na conversa do agente.

## Bom saber

- O Claude Code avisa quando termina. Nos outros agentes, o Orbit entende que o pedido acabou
  quando a tela fica parada.
- Comandos do agente também entram na fila: `/compact` ou `/clear` entre dois pedidos, por
  exemplo.
- A fila não abre agentes sozinha. Sem nenhum aberto, a tela oferece **Abrir agente**.

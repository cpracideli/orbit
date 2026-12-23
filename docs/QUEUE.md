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

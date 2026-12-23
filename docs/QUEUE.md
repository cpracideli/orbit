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
  aparece no celular.

## No Orbit Server

O `orbit-server` tem a fila dele, com as mesmas regras, e ela anda com o seu computador desligado.
Quem a mostra é o app do celular, ou o navegador, conectado ao servidor: abra um agente no projeto
e escreva os pedidos. O app do computador ainda não mostra a fila de um servidor.

- **Depois de um reinício** a fila volta pausada, até você tocar em **Retomar**. Para ela seguir
  sozinha, ponha `resume_queue_after_restart = true` no `config.toml` do servidor.
- Mesmo com essa opção, ela espera por você em dois casos: se você tinha pausado, ou se um pedido
  estava no meio. O Orbit não manda esse pedido de novo, porque parte dele pode já estar feita.
- **Um pedido que parou no meio** continua na lista, marcado, mesmo depois de um reinício. Veja na
  aba o que ficou pronto e então apague o pedido, ou toque em **Copiar para o campo** para mudar o
  texto e mandar de novo.
- **Perdeu um celular?** `orbit-server revoke` tira o acesso dele e pausa a fila, para você conferir
  o que ele deixou esperando.
- Se o servidor não conseguir gravar a fila, como com o disco cheio, nenhum pedido sai até ele
  conseguir.
- `orbit-server status` diz quantos pedidos esperam e se a fila está pausada.
- O registro de acessos anota quando um pedido entra, sai para um agente ou é apagado, nunca o
  texto dele.

## Quando um pedido sai

O agente precisa estar aberto no projeto da fila, parado e com o campo dele vazio. O Orbit
espera quando:

- há uma permissão ou uma pergunta aberta: o Enter responderia no seu lugar;
- você está escrevendo no agente: o pedido entraria no meio do seu texto.

A tela da fila diz qual é o motivo.

## Quando a fila pausa sozinha

- **Um agente parou no meio de um pedido**, por Esc ou erro. O que vinha depois
  podia depender desse pedido, então a fila espera você olhar e clicar em **Retomar**.
- **O Orbit foi reaberto.** Os pedidos que não saíram ficam guardados em `agent_queue.json`, na
  pasta de configuração, e voltam pausados. O que já tinha saído está na conversa do agente.

## Limite de uso

Quando o Claude Code chega ao limite de uso da assinatura, a fila espera e continua sozinha:

1. O pedido que estava rodando fica com o mesmo agente. O próprio Claude Code continua o trabalho
   alguns minutos depois que o limite volta.
2. Os outros agentes do Claude Code não recebem pedidos novos até lá, porque o limite é da conta.
   Codex, Gemini e Antigravity seguem normalmente.
3. Quando ele termina, sai o próximo pedido.

A tela e a barra de status mostram o horário da volta, quando a conta o informa. Deixe o Orbit aberto e o computador
ligado.

A espera é do Claude Code, da versão 2.1.234 em diante. Esc no agente cancela, e **Continue
automatically at usage limit** em `/config` desliga. Se o limite volta e o agente não continua em
10 minutos, a fila pausa e avisa. Num limite que só volta em mais de um dia, como pode ser o da
semana, o Claude Code pergunta o que fazer, e a fila espera a sua resposta.

## Bom saber

- O Claude Code avisa quando termina. Nos outros agentes, o Orbit entende que o pedido acabou
  quando a tela fica parada.
- Comandos do agente também entram na fila: `/compact` ou `/clear` entre dois pedidos, por
  exemplo.
- A fila não abre agentes sozinha. Sem nenhum aberto, a tela oferece **Abrir agente**.

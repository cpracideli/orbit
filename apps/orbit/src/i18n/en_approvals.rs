//! Inglês: pedidos dos agentes respondidos pelo Orbit (cartão, lista de agentes e avisos).

pub const ENTRIES: &[(&str, &str)] = &[
    ("Pede permissão", "Asks for permission"),
    ("Fez uma pergunta", "Asked a question"),
    ("Quer aprovação do plano", "Wants the plan approved"),
    ("Terminou", "Finished"),
    ("Permitir", "Allow"),
    ("Negar", "Deny"),
    ("Responder na aba", "Answer in the tab"),
    ("Ver o pedido", "See the request"),
    ("Role para ver o pedido inteiro.", "Scroll to see the whole request."),
    ("O pedido é maior do que cabe aqui. Veja inteiro na aba.", "The request is too long to show here. See all of it in the tab."),
    ("{what} em {workspace}", "{what} in {workspace}"),
    ("Agente pede permissão", "Agent asks for permission"),
    ("Agente fez uma pergunta", "Agent asked a question"),
    ("Agente quer aprovação do plano", "Agent wants the plan approved"),
    ("Agente terminou", "Agent finished"),
    ("Pedidos dos agentes", "Agent requests"),
    ("Auto-aprovadas", "Auto-approved"),
    ("Abas novas do Claude avisam o Orbit quando pedem permissão, fazem uma pergunta ou terminam. O pedido aparece num cartão e no celular, com botões para responder. Funciona com o Claude Code 2.1.80 ou mais novo. O GitHub Copilot e o OpenCode só avisam: a resposta é na aba.", "New Claude tabs tell Orbit when they ask for permission, ask a question or finish. The request shows up on a card and on your phone, with buttons to answer. Works with Claude Code 2.1.80 or newer. GitHub Copilot and OpenCode only tell Orbit: you answer in the tab."),
];

//! Comentários nas linhas do diff.

pub const ENTRIES: &[(&str, &str)] = &[
    ("{at} (linha removida)", "{at} (removed line)"),
    ("{at} (commit {rev})", "{at} (in commit {rev})"),
    (
        "{at} (linha removida no commit {rev})",
        "{at} (line removed in commit {rev})",
    ),
    (
        "Revisei o código e deixei um comentário. Faça o ajuste pedido:",
        "I reviewed the code and left a comment. Please make the change it asks for:",
    ),
    (
        "Revisei o código e deixei comentários. Faça os ajustes pedidos em cada ponto:",
        "I reviewed the code and left comments. Please make the change each one asks for:",
    ),
    (
        "Os caminhos partem de {root}.",
        "Paths are relative to {root}.",
    ),
    ("1 comentário", "1 comment"),
    ("{n} comentários", "{n} comments"),
    ("Apagar todos", "Delete all"),
    ("Enviar ao agente", "Send to agent"),
    (
        "O que mudar nesta linha?",
        "What should change on this line?",
    ),
    ("Comentar", "Comment"),
    (
        "Clique no número de uma linha para comentar e mandar ao agente.",
        "Click a line number to comment on it and send it to the agent.",
    ),
    ("Novo agente ({name})", "New agent ({name})"),
    (
        "{name} está com uma pergunta aberta. Responda a ela e mande os comentários depois.",
        "{name} is asking you something. Answer it first, then send the comments.",
    ),
    ("Comentário enviado: {name}", "Comment sent: {name}"),
    (
        "{n} comentários enviados: {name}",
        "{n} comments sent: {name}",
    ),
];

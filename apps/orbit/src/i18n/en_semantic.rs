//! English: semantic context (Settings > Agents, status strip and Flow steps).

pub const ENTRIES: &[(&str, &str)] = &[
    ("Contexto semântico", "Semantic context"),
    ("Assinaturas, usos e erros do código no lugar de arquivos inteiros.", "Signatures, uses and errors of the code in place of whole files."),
    ("Mensagens do compositor, da fila e do Flow levam as assinaturas, as definições e os usos do código que citam. Um arquivo citado com @ e sem mudanças no Git vai só com as assinaturas, em vez de inteiro. Sem servidor de linguagem, o Orbit lê o próprio texto.", "Messages from the composer, the queue and Flow carry the signatures, definitions and uses of the code they mention. A file mentioned with @ and unchanged in Git goes as signatures only instead of whole. Without a language server, Orbit reads the text itself."),
    ("Injetar diagnósticos do LSP automaticamente", "Inject LSP diagnostics automatically"),
    ("Inclui os erros e avisos do compilador nos arquivos citados. Vale nos projetos com um arquivo aberto no editor e o servidor de linguagem ligado.", "Includes the compiler errors and warnings of the files mentioned. Works in projects with a file open in the editor and the language server running."),
    ("Enviado só com as assinaturas de {files}: cerca de {n} tokens a menos", "Sent with only the signatures of {files}: about {n} fewer tokens"),
    ("Contexto semântico: ~{n} tokens a menos", "Semantic context: ~{n} fewer tokens"),
    ("Contexto semântico: {files} em assinaturas, cerca de {saved} tokens a menos", "Semantic context: {files} sent as signatures, about {saved} tokens less"),
    ("Contexto semântico: cerca de {added} tokens a mais", "Semantic context: about {added} tokens added"),
];

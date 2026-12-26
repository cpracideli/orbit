//! Conversas antigas dos agentes ([`crate::agent_conversations`]) vistas e retomadas por um
//! aparelho pareado.
//!
//! O aparelho nunca manda um caminho nem o id que a CLI usa: manda o `id` que recebeu na lista, e
//! aqui os arquivos são lidos de novo para achar a conversa.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::agent::AgentKind;
use crate::agent_conversations::{self as conversations, Conversation, Sources};
use crate::remote::{RemoteConversation, RemoteMessage};
use crate::remote_library::{bytes, digest};
use crate::text_fold::fold;

/// Conversas numa resposta; refinar a busca mostra o resto.
const MAX_ITEMS: usize = 100;
/// Parte da mensagem que elas podem ocupar.
const MAX_LIST_JSON: usize = 150 * 1024;
/// Letras a partir das quais a busca entra no texto das conversas.
const MIN_TEXT_QUERY: usize = 3;
const MAX_QUERY_CHARS: usize = 200;
/// Tempo máximo lendo o texto das conversas numa busca.
const TEXT_BUDGET: Duration = Duration::from_secs(8);

/// O que cada computador tem de seu ao responder a um aparelho.
#[derive(Debug, Clone)]
pub struct Access {
    /// Pasta do projeto.
    pub cwd: PathBuf,
    pub sources: Sources,
    /// Conversas em abas com o agente rodando.
    pub open: Vec<(AgentKind, String)>,
    /// Só as conversas dentro destas pastas; `None` mostra todas.
    pub roots: Option<Vec<PathBuf>>,
}

/// A pergunta de [`RemoteMessage::ListConversations`].
#[derive(Debug, Clone, Default)]
pub struct Search {
    pub workspace_id: String,
    pub query: String,
    pub everywhere: bool,
}

/// A busca mais nova de cada aparelho: a cada letra digitada chega outra, e a anterior para.
#[derive(Debug, Clone, Default)]
pub struct Searches(Arc<Mutex<HashMap<String, u64>>>);

impl Searches {
    /// Começa uma busca de `device`. O que volta diz se já há outra mais nova.
    pub fn begin(&self, device: &str) -> impl Fn() -> bool + Send + 'static {
        let device = device.to_string();
        let mut latest = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mine = latest.entry(device.clone()).or_default();
        *mine += 1;
        let mine = *mine;
        drop(latest);
        let all = Arc::clone(&self.0);
        move || {
            let latest = all.lock().unwrap_or_else(|e| e.into_inner());
            latest.get(&device) != Some(&mine)
        }
    }
}

/// Muda se a conversa muda de pasta: continua a que a pessoa viu.
fn remote_id(conversation: &Conversation) -> String {
    digest(&[
        conversation.agent.id().as_bytes(),
        conversation.id.as_bytes(),
        bytes(&conversation.cwd),
    ])
}

fn is_inside(path: &Path, keys: &[String]) -> bool {
    let path = conversations::same_dir_key(path);
    keys.iter().any(|root| {
        path.strip_prefix(root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn keys(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| conversations::same_dir_key(p))
        .collect()
}

/// As conversas que este computador mostra a um aparelho.
fn visible(access: &Access) -> Vec<Conversation> {
    let mut all = conversations::list(&access.sources);
    if let Some(roots) = &access.roots {
        let roots = keys(roots);
        all.retain(|c| is_inside(&c.cwd, &roots));
    }
    all
}

/// Acha de novo a conversa de um `id` da lista. Lê arquivos: chame fora da thread da interface.
pub fn find(access: &Access, id: &str) -> Option<Conversation> {
    visible(access).into_iter().find(|c| remote_id(c) == id)
}

/// Responde a uma busca; `None` quando `stale` diz que já há outra. Lê arquivos: chame fora da
/// thread da interface.
pub fn list(access: &Access, search: Search, stale: &dyn Fn() -> bool) -> Option<RemoteMessage> {
    list_within(access, search, stale, TEXT_BUDGET)
}

fn list_within(
    access: &Access,
    search: Search,
    stale: &dyn Fn() -> bool,
    budget: Duration,
) -> Option<RemoteMessage> {
    let mut all = visible(access);
    if !search.everywhere {
        let project = keys(std::slice::from_ref(&access.cwd));
        all.retain(|c| is_inside(&c.cwd, &project));
    }
    let query: String = search.query.trim().chars().take(MAX_QUERY_CHARS).collect();
    let terms: Vec<String> = fold(&query)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let (quick, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|c| {
        let key = conversations::search_key(c);
        terms.iter().all(|t| key.contains(t.as_str()))
    });

    let mut items = Vec::new();
    let mut used = 0;
    // `false` quando não cabe mais nada.
    let mut push = |conversation: &Conversation, snippet: Option<String>| {
        let item = summary(access, conversation, snippet);
        used += serde_json::to_vec(&item).map_or(0, |json| json.len());
        if items.len() >= MAX_ITEMS || used > MAX_LIST_JSON {
            return false;
        }
        items.push(item);
        true
    };
    let mut truncated = !quick.iter().all(|c| push(c, None));
    let mut partial = false;
    if !truncated && query.chars().count() >= MIN_TEXT_QUERY {
        let started = Instant::now();
        let stop = || stale() || started.elapsed() > budget;
        for conversation in &rest {
            if stop() {
                partial = true;
                break;
            }
            let Some(snippet) = conversations::find_text(conversation, &terms, &stop) else {
                continue;
            };
            if !push(conversation, Some(snippet)) {
                truncated = true;
                break;
            }
        }
        // O tempo pode ter acabado no meio da última.
        partial |= !truncated && stop();
    }
    if stale() {
        return None;
    }
    Some(RemoteMessage::Conversations {
        workspace_id: search.workspace_id,
        query: search.query,
        everywhere: search.everywhere,
        items,
        truncated,
        partial,
    })
}

fn summary(
    access: &Access,
    conversation: &Conversation,
    snippet: Option<String>,
) -> RemoteConversation {
    RemoteConversation {
        id: remote_id(conversation),
        agent: conversation.agent.id().to_string(),
        title: conversation.title.clone(),
        last_prompt: conversation.last_prompt.clone(),
        snippet,
        path: conversation.cwd.display().to_string(),
        branch: conversation.branch.clone(),
        updated: conversation.updated.timestamp(),
        open: access
            .open
            .iter()
            .any(|(kind, id)| *kind == conversation.agent && *id == conversation.id),
        missing: !conversation.cwd.is_dir(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PIX: &str = "11111111-2222-4333-8444-555555555555";
    const SITE: &str = "22222222-2222-4333-8444-555555555555";
    const GONE: &str = "33333333-2222-4333-8444-555555555555";

    struct Lab {
        base: PathBuf,
        access: Access,
    }

    impl Lab {
        /// Duas conversas no disco, `loja` e `site`, e uma de pasta apagada.
        fn new(name: &str) -> Self {
            let base =
                std::env::temp_dir().join(format!("orbit-rconv-{name}-{}", uuid::Uuid::new_v4()));
            for dir in ["loja/api", "site", "claude/projects/p"] {
                fs::create_dir_all(base.join(dir)).unwrap();
            }
            let base = dunce::canonicalize(base).unwrap();
            let lab = Self {
                access: Access {
                    cwd: base.join("loja"),
                    sources: Sources {
                        claude: Some(base.join("claude")),
                        ..Sources::default()
                    },
                    open: Vec::new(),
                    roots: None,
                },
                base,
            };
            lab.talk(
                PIX,
                "loja/api",
                "Arrume o checkout",
                "O erro era o fuso do Pix",
            );
            lab.talk(SITE, "site", "Troque a cor do botão", "Feito");
            lab.talk(GONE, "apagada", "Suba o deploy", "Pronto");
            lab
        }

        fn talk(&self, id: &str, cwd: &str, prompt: &str, answer: &str) {
            let line = |kind: &str, text: &str| {
                serde_json::json!({
                    "type": kind,
                    "cwd": self.base.join(cwd),
                    "gitBranch": "main",
                    "message": { "role": kind, "content": text },
                })
            };
            let text = format!("{}\n{}\n", line("user", prompt), line("assistant", answer));
            let file = format!("claude/projects/p/{id}.jsonl");
            fs::write(self.base.join(file), text).unwrap();
        }

        fn ask(&self, query: &str, everywhere: bool) -> (Vec<RemoteConversation>, bool) {
            let search = Search {
                workspace_id: "w".into(),
                query: query.into(),
                everywhere,
            };
            let Some(RemoteMessage::Conversations { items, partial, .. }) =
                list(&self.access, search, &|| false)
            else {
                panic!("expected Conversations");
            };
            (items, partial)
        }

        fn titles(&self, query: &str, everywhere: bool) -> Vec<String> {
            let mut titles: Vec<_> = self
                .ask(query, everywhere)
                .0
                .into_iter()
                .map(|c| c.title)
                .collect();
            titles.sort();
            titles
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn lists_the_project_or_every_folder_and_searches_the_text() {
        let lab = Lab::new("list");
        assert_eq!(lab.titles("", false), ["Arrume o checkout"]);
        assert_eq!(
            lab.titles("", true),
            [
                "Arrume o checkout",
                "Suba o deploy",
                "Troque a cor do botão"
            ]
        );
        assert_eq!(lab.titles("BOTAO", true), ["Troque a cor do botão"]);
        assert!(lab.titles("botao", false).is_empty());

        let (found, partial) = lab.ask("fuso pix", false);
        assert!(!partial);
        assert_eq!(
            found[0].snippet.as_deref(),
            Some("O erro era o fuso do Pix")
        );
        assert_eq!(found[0].branch.as_deref(), Some("main"));
        let all = lab.ask("", true).0;
        let missing: Vec<_> = all.iter().filter(|c| c.missing).map(|c| &c.title).collect();
        assert_eq!(missing, ["Suba o deploy"]);
    }

    #[test]
    fn an_id_finds_its_conversation_and_nothing_else() {
        let mut lab = Lab::new("find");
        let (items, _) = lab.ask("", true);
        for item in &items {
            assert!(![PIX, SITE, GONE].contains(&item.id.as_str()));
            assert_eq!(find(&lab.access, &item.id).unwrap().title, item.title);
        }
        for made_up in ["", PIX, "../../etc/passwd"] {
            assert!(find(&lab.access, made_up).is_none());
        }
        // Fora das pastas permitidas a conversa nem aparece, e o id dela não serve.
        let site = items.iter().find(|c| c.path.ends_with("site")).unwrap();
        lab.access.roots = Some(vec![lab.base.join("loja")]);
        assert_eq!(lab.titles("", true), ["Arrume o checkout"]);
        assert!(find(&lab.access, &site.id).is_none());
        // `loja-antiga` não fica dentro de `loja`.
        assert!(!is_inside(
            &lab.base.join("loja-antiga"),
            &keys(&[lab.base.join("loja")])
        ));
    }

    #[test]
    fn says_which_ones_are_open_in_a_tab() {
        let mut lab = Lab::new("open");
        lab.access.open = vec![
            (AgentKind::Claude, PIX.to_string()),
            (AgentKind::Codex, SITE.to_string()),
        ];
        let open: Vec<_> = lab.ask("", true).0.into_iter().filter(|c| c.open).collect();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].title, "Arrume o checkout");
    }

    #[test]
    fn a_newer_search_stops_the_older_and_time_out_says_so() {
        let lab = Lab::new("stale");
        let searches = Searches::default();
        let first = searches.begin("a");
        let other = searches.begin("b");
        assert!(!first() && !other());
        let second = searches.begin("a");
        assert!(first() && !second() && !other());
        let search = || Search {
            workspace_id: "w".into(),
            query: "fuso pix".into(),
            everywhere: true,
        };
        assert!(list(&lab.access, search(), &first).is_none());
        let reply = list_within(&lab.access, search(), &second, Duration::ZERO);
        assert!(matches!(
            reply,
            Some(RemoteMessage::Conversations { partial: true, items, .. }) if items.is_empty()
        ));
    }
}

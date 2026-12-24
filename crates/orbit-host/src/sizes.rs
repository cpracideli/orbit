//! Quem ajustou o terminal ao tamanho da propria tela.
//!
//! Um PTY tem um tamanho so. Vale o do ultimo aparelho que pediu; quando ele sai,
//! volta o do aparelho anterior e, sem nenhum, o do host. Cada mudanca fica marcada ate o host
//! aplicar ([`SizeClaims::take_changed`]).

use std::collections::{BTreeSet, HashMap};

/// Colunas e linhas.
pub type Size = (u16, u16);

#[derive(Debug, Default)]
pub struct SizeClaims {
    /// Por sessao, `(aparelho, tamanho)` do mais antigo ao que vale agora.
    claims: HashMap<String, Vec<(String, Size)>>,
    changed: BTreeSet<String>,
}

impl SizeClaims {
    /// O host acabou de aplicar `size`, a pedido de `device`.
    pub fn claim(&mut self, session: &str, device: &str, size: Size) {
        let claims = self.claims.entry(session.to_string()).or_default();
        claims.retain(|(owner, _)| owner != device);
        claims.push((device.to_string(), size));
        self.changed.remove(session);
    }

    /// `device` nao mostra mais a sessao.
    pub fn release(&mut self, session: &str, device: &str) {
        let Some(claims) = self.claims.get_mut(session) else {
            return;
        };
        let held = claims.last().is_some_and(|(owner, _)| owner == device);
        claims.retain(|(owner, _)| owner != device);
        if claims.is_empty() {
            self.claims.remove(session);
        }
        if held {
            self.changed.insert(session.to_string());
        }
    }

    /// `device` desconectou.
    pub fn release_device(&mut self, device: &str) {
        let sessions: Vec<String> = self.claims.keys().cloned().collect();
        for session in sessions {
            self.release(&session, device);
        }
    }

    /// Alguem voltou a usar a sessao no proprio host: os pedidos dos aparelhos nao valem mais.
    pub fn take_back(&mut self, session: &str) {
        if self.claims.remove(session).is_some() {
            self.changed.insert(session.to_string());
        }
    }

    /// A conexao com o relay caiu.
    pub fn release_all(&mut self) {
        self.changed.extend(self.claims.drain().map(|(id, _)| id));
    }

    /// A sessao acabou.
    pub fn forget(&mut self, session: &str) {
        self.claims.remove(session);
        self.changed.remove(session);
    }

    /// Sessoes que mudaram de dono, com o tamanho que passa a valer. `None` e o do host.
    pub fn take_changed(&mut self) -> Vec<(String, Option<Size>)> {
        std::mem::take(&mut self.changed)
            .into_iter()
            .map(|session| {
                let size = self
                    .claims
                    .get(&session)
                    .and_then(|claims| claims.last())
                    .map(|(_, size)| *size);
                (session, size)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: Size = (46, 38);
    const TABLET: Size = (90, 50);

    #[test]
    fn the_host_size_comes_back_when_the_phone_leaves() {
        let mut sizes = SizeClaims::default();
        sizes.claim("s", "phone", PHONE);
        assert!(sizes.take_changed().is_empty(), "ja aplicado");
        sizes.release("s", "phone");
        assert_eq!(sizes.take_changed(), [("s".to_string(), None)]);
        assert!(sizes.take_changed().is_empty(), "uma vez so");
        sizes.release("s", "phone");
        assert!(sizes.take_changed().is_empty(), "nao tinha mais nada");
    }

    #[test]
    fn the_last_device_wins_and_the_one_before_gets_it_back() {
        let mut sizes = SizeClaims::default();
        sizes.claim("s", "phone", PHONE);
        sizes.claim("s", "tablet", TABLET);
        sizes.release("s", "tablet");
        assert_eq!(sizes.take_changed(), [("s".to_string(), Some(PHONE))]);

        sizes.claim("s", "tablet", TABLET);
        sizes.release("s", "phone");
        assert!(sizes.take_changed().is_empty(), "o tablet continua valendo");
        sizes.release_device("tablet");
        assert_eq!(sizes.take_changed(), [("s".to_string(), None)]);
    }

    #[test]
    fn using_it_on_the_host_or_losing_the_relay_drops_every_claim() {
        let mut sizes = SizeClaims::default();
        sizes.claim("a", "phone", PHONE);
        sizes.claim("a", "tablet", TABLET);
        sizes.claim("b", "phone", PHONE);
        sizes.take_back("a");
        sizes.take_back("other");
        assert_eq!(sizes.take_changed(), [("a".to_string(), None)]);
        sizes.release("a", "phone");
        assert!(sizes.take_changed().is_empty());
        sizes.release_all();
        assert_eq!(sizes.take_changed(), [("b".to_string(), None)]);
    }

    #[test]
    fn a_new_claim_before_the_host_looks_keeps_the_new_size() {
        let mut sizes = SizeClaims::default();
        sizes.claim("s", "phone", PHONE);
        sizes.release("s", "phone");
        sizes.claim("s", "tablet", TABLET);
        assert!(sizes.take_changed().is_empty());
        sizes.release("s", "tablet");
        sizes.forget("s");
        assert!(sizes.take_changed().is_empty(), "a sessao acabou");
    }
}

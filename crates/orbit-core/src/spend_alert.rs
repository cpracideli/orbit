//! Aviso de gasto: compara o custo de cada aba de agente com o valor definido pelo usuário em
//! Configurações > Agentes > Custos e uso e diz quando avisar.
//!
//! O aviso sai em [`NEAR_FRACTION`] do valor, antes de ele ser atingido, de novo quando o custo
//! passa do valor e, se o agente continuar, a cada múltiplo dele. O custo só muda quando o
//! agente termina uma resposta, então uma resposta grande pode pular o primeiro aviso.
//!
//! Este módulo só decide: o custo vem de [`crate::agent_costs::UsageHistory::tab_cost`] e o
//! Orbit nunca para o agente por conta própria.

use std::collections::HashMap;

use uuid::Uuid;

/// Parte do valor em que o primeiro aviso sai.
pub const NEAR_FRACTION: f64 = 0.8;

/// Menor e maior valor aceitos, em dólares.
const MIN_USD: f64 = 0.01;
const MAX_USD: f64 = 1_000_000.0;

/// Onde o custo da aba está em relação ao valor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpendStage {
    #[default]
    Below,
    /// Chegou a 80% do valor.
    Near,
    /// Passou do valor; o número é quantas vezes o valor inteiro já foi gasto (1, 2, 3...).
    Over(u32),
}

/// Valor utilizável: finito e dentro da faixa aceita.
pub fn valid_amount(usd: f64) -> Option<f64> {
    (usd.is_finite() && (MIN_USD..=MAX_USD).contains(&usd)).then_some(usd)
}

/// Lê o valor digitado: `5`, `5,50`, `5.50`, `US$ 5` ou `$5`. Vazio é `Ok(None)` (desligado) e
/// texto que não é um valor positivo é `Err(())`.
#[allow(clippy::result_unit_err)]
pub fn parse_amount(text: &str) -> Result<Option<f64>, ()> {
    let text = text.trim();
    let digits = text
        .strip_prefix("US$")
        .or_else(|| text.strip_prefix("us$"))
        .or_else(|| text.strip_prefix('$'))
        .unwrap_or(text)
        .trim();
    if digits.is_empty() {
        return Ok(None);
    }
    if !digits
        .chars()
        .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
    {
        return Err(());
    }
    // Só um separador, sempre decimal: "1.500" vira 1,50 na mão de quem usa ponto de milhar,
    // então três casas depois do separador são recusadas em vez de adivinhadas.
    let normalized = digits.replace(',', ".");
    if normalized
        .split_once('.')
        .is_some_and(|(_, decimals)| decimals.len() > 2 || decimals.contains('.'))
    {
        return Err(());
    }
    normalized
        .parse::<f64>()
        .ok()
        .and_then(valid_amount)
        .map(Some)
        .ok_or(())
}

/// Etapa de um custo em relação ao valor.
pub fn stage(cost: f64, amount: f64) -> SpendStage {
    if !cost.is_finite() || amount <= 0.0 {
        return SpendStage::Below;
    }
    // Folga de um milésimo de centavo para somas como 0,1 + 0,2.
    let ratio = (cost + 0.000_01) / amount;
    if ratio >= 1.0 {
        SpendStage::Over(ratio.min(f64::from(u32::MAX)) as u32)
    } else if ratio >= NEAR_FRACTION {
        SpendStage::Near
    } else {
        SpendStage::Below
    }
}

/// Última etapa avisada de cada aba.
#[derive(Debug, Clone, Default)]
pub struct SpendWatch {
    amount: Option<f64>,
    seen: HashMap<Uuid, SpendStage>,
}

impl SpendWatch {
    /// Começa com as abas restauradas já na etapa em que pararam: reabrir o Orbit não repete o
    /// aviso de um gasto antigo.
    pub fn restored(
        amount: Option<f64>,
        tabs: impl IntoIterator<Item = (Uuid, Option<f64>)>,
    ) -> Self {
        let mut watch = Self {
            amount,
            seen: HashMap::new(),
        };
        if let Some(amount) = amount {
            for (tab, cost) in tabs {
                watch.seen.insert(tab, stage(cost.unwrap_or(0.0), amount));
            }
        }
        watch
    }

    /// Confere o custo da aba. Devolve a etapa quando é hora de avisar: uma vez por etapa.
    /// Mudar o valor recomeça a conta, então uma aba que já passou do valor novo avisa na hora.
    pub fn observe(&mut self, tab: Uuid, cost: f64, amount: Option<f64>) -> Option<SpendStage> {
        if self.amount != amount {
            self.amount = amount;
            self.seen.clear();
        }
        let now = stage(cost, amount?);
        let last = self.seen.insert(tab, now).unwrap_or_default();
        (now > last).then_some(now)
    }

    /// Esquece as abas fechadas.
    pub fn retain(&mut self, open: impl Fn(&Uuid) -> bool) {
        self.seen.retain(|tab, _| open(tab));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_amounts_as_people_type_them() {
        assert_eq!(parse_amount(""), Ok(None));
        assert_eq!(parse_amount("  US$ "), Ok(None));
        assert_eq!(parse_amount("5"), Ok(Some(5.0)));
        assert_eq!(parse_amount("5,50"), Ok(Some(5.5)));
        assert_eq!(parse_amount("5."), Ok(Some(5.0)));
        assert_eq!(parse_amount("US$ 12.25"), Ok(Some(12.25)));
        assert_eq!(parse_amount("$3"), Ok(Some(3.0)));
        for bad in ["0", "-5", "abc", "1.500", "1.500,00", "5 6", "1e3", ","] {
            assert_eq!(parse_amount(bad), Err(()), "{bad}");
        }
    }

    #[test]
    fn stages_follow_the_amount() {
        assert_eq!(stage(3.99, 5.0), SpendStage::Below);
        assert_eq!(stage(4.0, 5.0), SpendStage::Near);
        assert_eq!(stage(4.99, 5.0), SpendStage::Near);
        assert_eq!(stage(5.0, 5.0), SpendStage::Over(1));
        assert_eq!(stage(14.99, 5.0), SpendStage::Over(2));
        assert_eq!(stage(0.1 + 0.2, 0.3), SpendStage::Over(1));
        assert_eq!(stage(f64::NAN, 5.0), SpendStage::Below);
    }

    #[test]
    fn warns_once_before_once_over_and_at_each_multiple() {
        let tab = Uuid::new_v4();
        let mut watch = SpendWatch::default();
        let amount = Some(5.0);
        assert_eq!(watch.observe(tab, 1.0, amount), None);
        assert_eq!(watch.observe(tab, 4.2, amount), Some(SpendStage::Near));
        assert_eq!(watch.observe(tab, 4.8, amount), None);
        assert_eq!(watch.observe(tab, 5.1, amount), Some(SpendStage::Over(1)));
        assert_eq!(watch.observe(tab, 9.0, amount), None);
        assert_eq!(watch.observe(tab, 10.0, amount), Some(SpendStage::Over(2)));
        // Uma resposta grande pula o primeiro aviso, mas o segundo sai.
        let other = Uuid::new_v4();
        assert_eq!(watch.observe(other, 6.0, amount), Some(SpendStage::Over(1)));
    }

    #[test]
    fn off_never_warns_and_a_new_amount_starts_over() {
        let tab = Uuid::new_v4();
        let mut watch = SpendWatch::default();
        assert_eq!(watch.observe(tab, 100.0, None), None);
        assert_eq!(
            watch.observe(tab, 100.0, Some(200.0)),
            None,
            "metade do valor não avisa"
        );
        assert_eq!(
            watch.observe(tab, 100.0, Some(50.0)),
            Some(SpendStage::Over(2))
        );
        assert_eq!(watch.observe(tab, 100.0, Some(50.0)), None);
    }

    #[test]
    fn reopening_does_not_repeat_an_old_warning() {
        let (old, fresh) = (Uuid::new_v4(), Uuid::new_v4());
        let mut watch = SpendWatch::restored(Some(5.0), [(old, Some(6.0)), (fresh, None)]);
        assert_eq!(watch.observe(old, 6.0, Some(5.0)), None);
        assert_eq!(
            watch.observe(old, 10.5, Some(5.0)),
            Some(SpendStage::Over(2))
        );
        assert_eq!(watch.observe(fresh, 4.5, Some(5.0)), Some(SpendStage::Near));
        watch.retain(|tab| *tab != old);
        assert!(!watch.seen.contains_key(&old));
    }
}

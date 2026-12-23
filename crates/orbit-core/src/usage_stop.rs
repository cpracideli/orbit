//! Agentes parados pelo limite de uso da conta. O Claude Code espera o limite voltar e continua
//! sozinho; um texto novo nessa hora cancela a espera dele. Aqui fica quem está parado e até
//! quando a fila deve deixar cada um quieto.

use chrono::{DateTime, Days, Duration, NaiveTime, TimeZone, Utc};

use crate::SessionId;

/// Folga depois da volta do limite: o Claude Code não continua no segundo exato.
const RESUME_GRACE_MINUTES: i64 = 10;
/// Espera quando não dá para saber o horário da volta. O Claude Code não espera mais do que isso.
const UNKNOWN_RESET_HOURS: i64 = 24;

/// De quem é o limite que parou o agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitScope {
    /// Da conta: para todos os agentes dela.
    Account,
    /// De um modelo só: os outros agentes podem estar em outro.
    Model,
}

/// Lê a mensagem com que o Claude Code para no limite (`You've hit your session limit · resets
/// 3:45pm`). `None` para qualquer outro erro, como o de muitas chamadas por minuto na API.
pub fn limit_scope(message: &str) -> Option<LimitScope> {
    let message = message.to_lowercase();
    let (_, rest) = message.split_once("hit your ")?;
    let (which, _) = rest.split_once("limit")?;
    let of_model = ["opus", "sonnet", "haiku", "fable"]
        .iter()
        .any(|model| which.contains(model));
    Some(if of_model {
        LimitScope::Model
    } else {
        LimitScope::Account
    })
}

/// Horário da volta escrito na mensagem do limite (`resets 3:45pm`, `resets 5am (UTC)`), no fuso
/// de `now`: o próximo que ainda não passou. `None` se ela traz também um dia, como no limite da
/// semana, ou outro formato.
pub fn reset_in_message<Tz: TimeZone>(message: &str, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
    let (_, rest) = message.lines().next()?.rsplit_once("resets ")?;
    let (time, zone) = match rest.split_once('(') {
        Some((time, zone)) => (time, Some(zone.trim_end().trim_end_matches(')'))),
        None => (rest, None),
    };
    let time = time.trim().trim_end_matches('.').to_lowercase();
    let (clock, evening) = match (time.strip_suffix("am"), time.strip_suffix("pm")) {
        (Some(clock), _) => (clock.trim(), false),
        (_, Some(clock)) => (clock.trim(), true),
        _ => return None,
    };
    let (hour, minute) = clock.split_once(':').unwrap_or((clock, "0"));
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    if !(1..=12).contains(&hour) {
        return None;
    }
    let time = NaiveTime::from_hms_opt(hour % 12 + if evening { 12 } else { 0 }, minute, 0)?;
    fn next<Tz: TimeZone>(time: NaiveTime, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
        (0..=1)
            .find_map(|days| {
                let day = now.date_naive().checked_add_days(Days::new(days))?;
                let at = now.timezone().from_local_datetime(&day.and_time(time));
                at.earliest().filter(|at| at > now)
            })
            .map(|at| at.to_utc())
    }
    if zone == Some("UTC") {
        next(time, &now.to_utc())
    } else {
        next(time, now)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stop {
    session: SessionId,
    scope: LimitScope,
    at: DateTime<Utc>,
    until: Option<DateTime<Utc>>,
    /// O agente voltou a trabalhar; a parada só vale ainda para os outros da conta.
    resumed: bool,
    /// Outro agente da conta já trabalhou depois: esta parada só segura o próprio agente.
    lifted: bool,
}

impl Stop {
    fn reset(&self) -> DateTime<Utc> {
        self.until
            .unwrap_or(self.at + Duration::hours(UNKNOWN_RESET_HOURS))
    }

    /// Até quando esta parada segura `session`.
    fn holds(&self, session: SessionId) -> Option<DateTime<Utc>> {
        if self.session == session {
            (!self.resumed).then(|| self.reset() + Duration::minutes(RESUME_GRACE_MINUTES))
        } else {
            (self.scope == LimitScope::Account && !self.lifted).then(|| self.reset())
        }
    }
}

/// Um agente que não deve receber pedidos por causa do limite de uso.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    /// Quando o limite volta, se a conta informou.
    pub reset: Option<DateTime<Utc>>,
}

#[derive(Debug, Default)]
pub struct UsageStops(Vec<Stop>);

impl UsageStops {
    /// O agente parou no limite.
    pub fn stopped(&mut self, session: SessionId, scope: LimitScope, now: DateTime<Utc>) {
        self.0.retain(|s| s.session != session);
        self.0.push(Stop {
            session,
            scope,
            at: now,
            until: None,
            resumed: false,
            lifted: false,
        });
    }

    /// Horário em que o limite volta, quando a conta o informa. Só vale para paradas da conta.
    pub fn set_reset(&mut self, until: DateTime<Utc>) {
        for stop in &mut self.0 {
            if stop.scope == LimitScope::Account && until > stop.at {
                stop.until = Some(until);
            }
        }
    }

    /// Falta saber o horário da volta de alguma parada da conta.
    pub fn wants_reset(&self) -> bool {
        self.0
            .iter()
            .any(|s| s.scope == LimitScope::Account && s.until.is_none())
    }

    /// O agente recebeu um pedido: voltou sozinho ou a pessoa escreveu. Os outros da conta
    /// esperam até ele terminar algo, porque o pedido pode bater no limite de novo.
    pub fn resumed(&mut self, session: SessionId) {
        for stop in self.0.iter_mut().filter(|s| s.session == session) {
            stop.resumed = true;
        }
    }

    /// Um agente terminou de responder: a conta tem uso de novo. Quem ainda espera por conta
    /// própria continua quieto até voltar.
    pub fn worked(&mut self, session: SessionId) {
        self.forget(session);
        for stop in &mut self.0 {
            stop.lifted = true;
        }
    }

    pub fn forget(&mut self, session: SessionId) {
        self.0.retain(|s| s.session != session);
    }

    /// O que segura `session` agora.
    pub fn holding(&self, session: SessionId, now: DateTime<Utc>) -> Option<Held> {
        self.0
            .iter()
            .filter(|s| s.holds(session).is_some_and(|end| now < end))
            .max_by_key(|s| s.reset())
            .map(|s| Held { reset: s.until })
    }

    /// O agente parou no limite e ainda não voltou, mesmo que o horário já tenha passado.
    pub fn is_stopped(&self, session: SessionId) -> bool {
        self.0.iter().any(|s| s.session == session && !s.resumed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> SessionId {
        SessionId::from_u128(n)
    }

    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000, 0).unwrap() + Duration::minutes(minutes)
    }

    #[test]
    fn the_message_gives_the_next_reset() {
        let zone = chrono::FixedOffset::west_opt(3 * 3600).unwrap();
        let now = zone.with_ymd_and_hms(2026, 12, 23, 14, 30, 0).unwrap();
        let read = |text: &str| {
            reset_in_message(text, &now)
                .map(|at| at.with_timezone(&zone).format("%d %H:%M").to_string())
        };
        let says = |when: &str| read(&format!("You've hit your session limit · resets {when}"));
        assert_eq!(says("3:45pm").as_deref(), Some("23 15:45"));
        assert_eq!(says("2pm").as_deref(), Some("24 14:00"));
        assert_eq!(says("12:10am").as_deref(), Some("24 00:10"));
        assert_eq!(
            says("3:45pm (America/Sao_Paulo)").as_deref(),
            Some("23 15:45")
        );
        assert_eq!(says("6pm (UTC)").as_deref(), Some("23 15:00"));
        for other in ["Mon 12:00am", "Dec 30, 5am", "13pm", "3:75pm", "soon", ""] {
            assert_eq!(says(other), None, "{other}");
        }
        assert_eq!(read("Credit balance is too low"), None);
    }

    #[test]
    fn only_plan_limits_count() {
        use LimitScope::*;
        for (message, scope) in [
            (
                "You've hit your session limit · resets 3:45pm",
                Some(Account),
            ),
            (
                "You've hit your 5-hour limit · resets 5:11am (UTC)",
                Some(Account),
            ),
            (
                "You've hit your weekly limit · resets Mon 12:00am",
                Some(Account),
            ),
            ("You've hit your limit", Some(Account)),
            ("You've hit your Opus limit · resets 3:45pm", Some(Model)),
            ("API Error: Rate limit reached", None),
            ("API Error: 529 Overloaded", None),
            ("", None),
        ] {
            assert_eq!(limit_scope(message), scope, "{message}");
        }
    }

    #[test]
    fn everyone_on_the_account_waits_for_the_reset() {
        let mut stops = UsageStops::default();
        let reset = Some(Held {
            reset: Some(at(60)),
        });
        let unknown = Some(Held { reset: None });
        assert_eq!(stops.holding(id(1), at(0)), None);
        stops.stopped(id(1), LimitScope::Account, at(0));
        assert!(stops.wants_reset());
        // Sem horário, espera até um dia.
        assert_eq!(stops.holding(id(2), at(1)), unknown);
        stops.set_reset(at(60));
        assert!(!stops.wants_reset());
        assert_eq!(stops.holding(id(1), at(59)), reset);
        assert_eq!(stops.holding(id(2), at(59)), reset);
        // Quem parou tem uma folga para voltar sozinho; os outros já podem trabalhar.
        assert_eq!(stops.holding(id(1), at(65)), reset);
        assert_eq!(stops.holding(id(2), at(65)), None);
        assert_eq!(stops.holding(id(1), at(70)), None);
        assert!(stops.is_stopped(id(1)));
    }

    #[test]
    fn working_again_frees_the_account() {
        let mut stops = UsageStops::default();
        let reset = Some(Held {
            reset: Some(at(60)),
        });
        stops.stopped(id(1), LimitScope::Account, at(0));
        stops.set_reset(at(60));
        // Voltou antes (créditos, outro plano): os outros esperam a primeira resposta.
        stops.resumed(id(1));
        assert_eq!(stops.holding(id(1), at(5)), None);
        assert_eq!(stops.holding(id(2), at(5)), reset);
        // Bateu de novo.
        stops.stopped(id(1), LimitScope::Account, at(6));
        assert!(stops.is_stopped(id(1)));
        stops.stopped(id(3), LimitScope::Account, at(6));
        stops.set_reset(at(60));
        stops.resumed(id(1));
        stops.worked(id(1));
        assert_eq!(stops.holding(id(2), at(7)), None);
        assert_eq!(stops.holding(id(1), at(7)), None);
        // O terceiro ainda espera sozinho: um texto novo cancelaria a espera dele.
        assert_eq!(stops.holding(id(3), at(7)), reset);
    }

    #[test]
    fn a_model_limit_holds_only_that_agent() {
        let mut stops = UsageStops::default();
        let unknown = Some(Held { reset: None });
        stops.stopped(id(1), LimitScope::Model, at(0));
        stops.set_reset(at(60));
        assert_eq!(stops.holding(id(2), at(1)), None);
        assert_eq!(stops.holding(id(1), at(100)), unknown);
        // Outro agente trabalhar não diz nada sobre o modelo deste.
        stops.worked(id(2));
        assert!(stops.is_stopped(id(1)));
        stops.forget(id(1));
        assert!(!stops.is_stopped(id(1)));
    }
}

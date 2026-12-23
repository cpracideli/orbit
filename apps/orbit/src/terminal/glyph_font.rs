//! Fonte dos símbolos que a fonte do terminal não tem (ícones do Oh My Posh, emoji, o
//! indicador do Claude Code), procurada fora da interface.
//!
//! Sem isto, o cosmic-text procura na hora de desenhar e abre uma a uma as fontes instaladas:
//! no Windows, a tela parava de 0,2 a 0,4 s na primeira vez que um ícone aparecia. Aqui a busca
//! é de uma thread, o símbolo fica em branco até a resposta e a tela segue andando.

use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

use iced::advanced::graphics::text::{cosmic_text, font_system};
use iced::font::{Family, Stretch, Style, Weight};
use iced::futures::channel::mpsc::UnboundedSender;
use iced::widget::text::Shaping;
use iced::Font;

use cosmic_text::{fontdb, ttf_parser};

/// Onde procurar primeiro: a mesma ordem do cosmic-text no Windows.
const PREFERRED: [&str; 4] = [
    "Segoe UI",
    "Segoe UI Emoji",
    "Segoe UI Symbol",
    "Segoe UI Historic",
];

/// Bem mais símbolos do que se usa; só impede uma saída estranha de crescer a lista sem fim.
const MAX_KNOWN: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// A própria fonte do terminal desenha.
    Own,
    Other(Font),
    /// Nenhuma fonte instalada tem: sai o quadrado vazio, sem procurar de novo.
    Nowhere,
    Searching,
}

type Request = (Font, String);

#[derive(Default)]
struct State {
    known: HashMap<Font, HashMap<String, Found>>,
    /// Fontes do terminal já abertas, para saber na hora se elas têm o símbolo.
    own: HashMap<Font, Option<Arc<cosmic_text::Font>>>,
    search: Option<mpsc::Sender<Request>>,
    waker: Option<UnboundedSender<()>>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}

/// Com que fonte desenhar `glyph` (um símbolo e seus complementos) num texto que usa `base`.
/// `None` enquanto a busca não termina; o aviso de [`set_waker`] diz quando desenhar de novo.
pub fn for_glyph(glyph: &str, base: Font) -> Option<(Font, Shaping)> {
    let unchanged = Some((base, Shaping::Advanced));
    // Letras de outros alfabetos têm fonte certa no cosmic-text, sem passar por todas.
    let is_symbol = glyph.chars().next().is_some_and(|c| !c.is_alphabetic());
    let Family::Name(family) = base.family else {
        return unchanged;
    };
    if !cfg!(windows) || !is_symbol {
        return unchanged;
    }
    let Ok(mut state) = state().lock() else {
        return unchanged;
    };
    let found = match state.known.get(&base).and_then(|known| known.get(glyph)) {
        Some(found) => *found,
        None => {
            let own = state
                .own
                .entry(base)
                .or_insert_with(|| open_own_font(family, base));
            let found = if own.as_ref().is_some_and(|f| covers(f.rustybuzz(), glyph)) {
                Found::Own
            } else if state.request(base, glyph) {
                Found::Searching
            } else {
                Found::Own
            };
            let known = state.known.entry(base).or_default();
            if known.len() >= MAX_KNOWN {
                known.clear();
            }
            known.insert(glyph.to_string(), found);
            found
        }
    };
    match found {
        Found::Own => unchanged,
        Found::Other(font) => Some((font, Shaping::Advanced)),
        Found::Nowhere => Some((base, Shaping::Basic)),
        Found::Searching => None,
    }
}

/// `waker` é avisado sempre que uma busca termina.
pub fn set_waker(waker: UnboundedSender<()>) {
    if let Ok(mut state) = state().lock() {
        // O que terminou antes de haver a quem avisar.
        let _ = waker.unbounded_send(());
        state.waker = Some(waker);
    }
}

impl State {
    /// `false` quando não dá para procurar fora da interface.
    fn request(&mut self, base: Font, glyph: &str) -> bool {
        if self.search.is_none() {
            let Ok(db) = font_system().write().map(|mut fs| fs.raw().db().clone()) else {
                return false;
            };
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("orbit-glyph-fonts".into())
                .spawn(move || search_loop(&db, &rx));
            if spawned.is_err() {
                return false;
            }
            self.search = Some(tx);
        }
        self.search
            .as_ref()
            .is_some_and(|tx| tx.send((base, glyph.to_string())).is_ok())
    }
}

fn open_own_font(family: &str, base: Font) -> Option<Arc<cosmic_text::Font>> {
    let mut fonts = font_system().write().ok()?;
    let fonts = fonts.raw();
    let id = fonts
        .db()
        .faces()
        .find(|face| {
            is_family(face, family) && as_font(face, "").is_some_and(|f| same_cut(f, base))
        })?
        .id;
    fonts.get_font(id)
}

fn is_family(face: &fontdb::FaceInfo, family: &str) -> bool {
    face.families.iter().any(|(name, _)| name == family)
}

fn same_cut(a: Font, b: Font) -> bool {
    (a.weight, a.stretch, a.style) == (b.weight, b.stretch, b.style)
}

fn search_loop(db: &fontdb::Database, requests: &mpsc::Receiver<Request>) {
    let mut names = HashSet::new();
    while let Ok(first) = requests.recv() {
        // Uma passada pelas fontes responde a tudo o que chegou junto.
        let batch: Vec<Request> = std::iter::once(first).chain(requests.try_iter()).collect();
        let found = search(db, &batch, &mut names);
        let Ok(mut state) = state().lock() else {
            return;
        };
        for ((base, glyph), found) in batch.into_iter().zip(found) {
            state.known.entry(base).or_default().insert(glyph, found);
        }
        if let Some(waker) = &state.waker {
            let _ = waker.unbounded_send(());
        }
    }
}

/// A primeira fonte que tem cada símbolo: a própria família em outro peso, as preferidas e
/// depois as demais, sempre com o peso e o estilo mais próximos do texto em volta.
fn search(
    db: &fontdb::Database,
    batch: &[Request],
    names: &mut HashSet<&'static str>,
) -> Vec<Found> {
    let mut found = vec![Found::Nowhere; batch.len()];
    let bases: HashSet<Font> = batch.iter().map(|(base, _)| *base).collect();
    for base in bases {
        let mut open: Vec<usize> = (0..batch.len()).filter(|&i| batch[i].0 == base).collect();
        for face in candidates(db, base) {
            if open.is_empty() {
                break;
            }
            let covered = db
                .with_face_data(face.id, |data, index| {
                    let Ok(parsed) = ttf_parser::Face::parse(data, index) else {
                        return Vec::new();
                    };
                    open.iter()
                        .copied()
                        .filter(|&i| covers(&parsed, &batch[i].1))
                        .collect()
                })
                .unwrap_or_default();
            if covered.is_empty() {
                continue;
            }
            let Some(font) = as_font(face, intern(names, &face.families[0].0)) else {
                continue;
            };
            open.retain(|i| !covered.contains(i));
            for i in covered {
                found[i] = Found::Other(font);
            }
        }
    }
    found
}

fn candidates(db: &fontdb::Database, base: Font) -> Vec<&fontdb::FaceInfo> {
    let weight = weight_number(base.weight);
    let rank = |face: &fontdb::FaceInfo| match base.family {
        Family::Name(own) if is_family(face, own) => 0,
        _ => PREFERRED
            .iter()
            .position(|name| is_family(face, name))
            .map_or(usize::MAX, |i| i + 1),
    };
    let mut faces: Vec<_> = db
        .faces()
        .filter(|face| !face.families.is_empty())
        .filter_map(|face| Some((as_font(face, "")?, face)))
        .collect();
    faces.sort_by_key(|(font, face)| {
        (
            rank(face),
            face.weight.0.abs_diff(weight),
            font.stretch != base.stretch,
            font.style != base.style,
        )
    });
    faces.into_iter().map(|(_, face)| face).collect()
}

/// Os complementos invisíveis (seletor de variação, junção de emoji) não precisam estar na fonte.
fn covers(face: &ttf_parser::Face<'_>, glyph: &str) -> bool {
    glyph
        .chars()
        .filter(|c| !matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}'))
        .all(|c| face.glyph_index(c).is_some())
}

/// `Family::Name` pede um texto que dure o programa todo; são no máximo as fontes instaladas.
fn intern(names: &mut HashSet<&'static str>, name: &str) -> &'static str {
    if let Some(known) = names.get(name) {
        return known;
    }
    let kept: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.insert(kept);
    kept
}

/// O `Font` que leva o cosmic-text exatamente a esta face, sem procurar. `None` quando o iced
/// não tem como dizer o peso dela.
fn as_font(face: &fontdb::FaceInfo, family: &'static str) -> Option<Font> {
    let weight = WEIGHTS
        .into_iter()
        .find(|weight| weight_number(*weight) == face.weight.0)?;
    Some(Font {
        family: Family::Name(family),
        weight,
        stretch: match face.stretch {
            fontdb::Stretch::UltraCondensed => Stretch::UltraCondensed,
            fontdb::Stretch::ExtraCondensed => Stretch::ExtraCondensed,
            fontdb::Stretch::Condensed => Stretch::Condensed,
            fontdb::Stretch::SemiCondensed => Stretch::SemiCondensed,
            fontdb::Stretch::Normal => Stretch::Normal,
            fontdb::Stretch::SemiExpanded => Stretch::SemiExpanded,
            fontdb::Stretch::Expanded => Stretch::Expanded,
            fontdb::Stretch::ExtraExpanded => Stretch::ExtraExpanded,
            fontdb::Stretch::UltraExpanded => Stretch::UltraExpanded,
        },
        style: match face.style {
            fontdb::Style::Normal => Style::Normal,
            fontdb::Style::Italic => Style::Italic,
            fontdb::Style::Oblique => Style::Oblique,
        },
    })
}

const WEIGHTS: [Weight; 9] = [
    Weight::Thin,
    Weight::ExtraLight,
    Weight::Light,
    Weight::Normal,
    Weight::Medium,
    Weight::Semibold,
    Weight::Bold,
    Weight::ExtraBold,
    Weight::Black,
];

fn weight_number(weight: Weight) -> u16 {
    match weight {
        Weight::Thin => 100,
        Weight::ExtraLight => 200,
        Weight::Light => 300,
        Weight::Normal => 400,
        Weight::Medium => 500,
        Weight::Semibold => 600,
        Weight::Bold => 700,
        Weight::ExtraBold => 800,
        Weight::Black => 900,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> fontdb::Database {
        let mut db = fontdb::Database::new();
        db.load_font_data(crate::theme::INTER_REGULAR.to_vec());
        db.load_font_data(crate::terminal::JETBRAINS_MONO_REGULAR.to_vec());
        db.load_font_data(crate::terminal::JETBRAINS_MONO_BOLD.to_vec());
        db
    }

    fn inter(weight: Weight) -> Font {
        Font {
            family: Family::Name("Inter"),
            weight,
            ..Font::DEFAULT
        }
    }

    #[test]
    fn finds_the_face_that_has_the_symbol_with_the_closest_weight() {
        let request = |weight| (inter(weight), "\u{2588}".to_string());
        let found = search(
            &db(),
            &[request(Weight::Normal), request(Weight::Bold)],
            &mut HashSet::new(),
        );
        let mono = |weight| {
            Found::Other(Font {
                family: Family::Name("JetBrains Mono"),
                weight,
                ..Font::DEFAULT
            })
        };
        assert_eq!(found, [mono(Weight::Normal), mono(Weight::Bold)]);
    }

    #[test]
    fn a_symbol_no_font_has_is_not_searched_forever() {
        let found = search(
            &db(),
            &[(inter(Weight::Normal), "\u{f0a0a}".to_string())],
            &mut HashSet::new(),
        );
        assert_eq!(found, [Found::Nowhere]);
    }

    #[test]
    fn invisible_marks_do_not_need_a_glyph() {
        let face = ttf_parser::Face::parse(crate::terminal::JETBRAINS_MONO_REGULAR, 0).unwrap();
        assert!(covers(&face, "\u{2714}\u{fe0f}") == covers(&face, "\u{2714}"));
        assert!(!covers(&face, "\u{1f680}"));
    }
}

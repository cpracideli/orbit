//! Desfazer e refazer dos editores de texto do Orbit (arquivos, notas e compositor).
//!
//! O editor do iced nao guarda historico. Aqui cada edicao vira um passo pequeno: onde
//! comecou, o que saiu e o que entrou. So as linhas em volta do cursor sao comparadas, entao
//! escrever num arquivo grande custa o mesmo que num pequeno.

use std::sync::Arc;

use iced::widget::text_editor::{Action, Content, Edit, Motion};

/// Passos guardados por texto.
const MAX_STEPS: usize = 1000;
/// Texto guardado por historico (substituir tudo num arquivo grande guarda o trecho inteiro).
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Passos do cursor para chegar ao trecho; mais que isso, o texto e montado de novo.
const MAX_WALK: usize = 20_000;

/// Linha e byte na linha.
type Place = (usize, usize);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Step {
    at: Place,
    removed: String,
    inserted: String,
    /// Veio de uma tecla: teclas seguidas viram um passo so, uma palavra por vez.
    typed: bool,
}

/// Historico de um texto.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// O proximo passo nao se junta ao anterior.
    sealed: bool,
}

impl History {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Aplica `action` e guarda o que ela mudou.
    pub fn perform(&mut self, content: &mut Content, action: Action) {
        let typed = matches!(
            action,
            Action::Edit(Edit::Insert(_) | Edit::Backspace | Edit::Delete)
        );
        if action.is_edit() {
            self.record(content, typed, |content| content.perform(action));
        } else {
            content.perform(action);
        }
    }

    /// Guarda o que `edit` mudar num trecho junto ao cursor ou na selecao.
    pub fn record(&mut self, content: &mut Content, typed: bool, edit: impl FnOnce(&mut Content)) {
        let cursor = content.cursor_position();
        // A selecao vai para cima ou para baixo do cursor, e apagar numa ponta da linha junta
        // a vizinha.
        let reach = 1 + content
            .selection()
            .map_or(0, |text| text.matches('\n').count());
        let first = cursor.0.saturating_sub(reach);
        let count = content.line_count();
        let last = (cursor.0 + reach).min(count.saturating_sub(1));
        let before = lines(content, first, last);
        edit(content);
        let last = (last + content.line_count()).saturating_sub(count);
        let after = lines(content, first, last);
        let start = cursor.min(content.cursor_position());
        let limit = offset_of(&before, (start.0.saturating_sub(first), start.1));
        if let Some(mut step) = diff(&before, &after, limit) {
            step.at.0 += first;
            step.typed = typed;
            self.push(step);
        }
    }

    /// Guarda uma troca do texto inteiro (substituir), que e um passo so.
    pub fn record_whole(&mut self, before: &str, after: &str) {
        if let Some(step) = diff(before, after, usize::MAX) {
            self.push(step);
        }
    }

    fn push(&mut self, step: Step) {
        self.redo.clear();
        let sealed = std::mem::take(&mut self.sealed);
        if let Some(last) = self.undo.last_mut().filter(|_| !sealed) {
            if join(last, &step) {
                return;
            }
        }
        self.undo.push(step);
        let mut bytes: usize = self.undo.iter().map(Step::len).sum();
        while self.undo.len() > 1 && (self.undo.len() > MAX_STEPS || bytes > MAX_BYTES) {
            bytes -= self.undo.remove(0).len();
        }
    }

    /// Volta o ultimo passo. `false` quando nao ha o que desfazer.
    pub fn undo(&mut self, content: &mut Content) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        swap(content, step.at, &step.inserted, &step.removed);
        self.redo.push(step);
        self.sealed = true;
        true
    }

    /// Refaz o ultimo passo desfeito.
    pub fn redo(&mut self, content: &mut Content) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        swap(content, step.at, &step.removed, &step.inserted);
        self.undo.push(step);
        self.sealed = true;
        true
    }
}

impl Step {
    fn len(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }
}

/// Junta `next` a `last` quando continua a mesma palavra escrita ou apagada.
fn join(last: &mut Step, next: &Step) -> bool {
    if !last.typed || !next.typed {
        return false;
    }
    if next.removed.is_empty() && !last.inserted.is_empty() {
        let new_word = last.inserted.ends_with(char::is_whitespace)
            && !next.inserted.starts_with(char::is_whitespace);
        if new_word || next.at != end_of(last.at, &last.inserted) {
            return false;
        }
        last.inserted.push_str(&next.inserted);
        return true;
    }
    let lines = next.removed.contains('\n') || last.removed.contains('\n');
    if next.inserted.is_empty() && last.inserted.is_empty() && !lines {
        if end_of(next.at, &next.removed) == last.at {
            last.removed.insert_str(0, &next.removed);
            last.at = next.at;
            return true;
        }
        if next.at == last.at {
            last.removed.push_str(&next.removed);
            return true;
        }
    }
    false
}

fn lines(content: &Content, first: usize, last: usize) -> String {
    let mut out = String::new();
    for index in first..=last {
        let Some(line) = content.line(index) else {
            break;
        };
        if index > first {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out
}

fn offset_of(text: &str, (line, col): Place) -> usize {
    let start: usize = text
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>();
    (start + col).min(text.len())
}

/// Onde `text` termina quando comeca em `at`.
fn end_of(at: Place, text: &str) -> Place {
    match text.rfind('\n') {
        Some(last) => (at.0 + text.matches('\n').count(), text.len() - last - 1),
        None => (at.0, at.1 + text.len()),
    }
}

/// O trecho que mudou. O comeco nunca passa de `limit` (o cursor): em `aaa`, a letra nova e a
/// que foi escrita, nao a ultima.
fn diff(before: &str, after: &str, limit: usize) -> Option<Step> {
    if before == after {
        return None;
    }
    let mut start = before
        .bytes()
        .zip(after.bytes())
        .take(limit)
        .take_while(|(a, b)| a == b)
        .count();
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let (old, new) = (&before[start..], &after[start..]);
    let mut end = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    Some(Step {
        at: end_of((0, 0), &before[..start]),
        removed: old[..old.len() - end].to_string(),
        inserted: new[..new.len() - end].to_string(),
        typed: false,
    })
}

/// Troca `old`, que comeca em `at`, por `new`, e deixa o cursor depois de `new`.
fn swap(content: &mut Content, at: Place, old: &str, new: &str) {
    if content.selection().is_some() {
        content.perform(Action::Move(Motion::Right));
    }
    let selected = walk(content, at, Action::Move)
        && (old.is_empty()
            || (walk(content, end_of(at, old), Action::Select)
                && content.selection().as_deref() == Some(old)));
    if selected {
        content.perform(Action::Edit(if new.is_empty() {
            Edit::Delete
        } else {
            Edit::Paste(Arc::new(new.to_string()))
        }));
        return;
    }
    // Longe demais, ou no meio de um caractere composto.
    let text = lines(content, 0, content.line_count().saturating_sub(1));
    let start = offset_of(&text, at);
    let end = start + old.len();
    if text.get(start..end) != Some(old) {
        return;
    }
    let text = format!("{}{new}{}", &text[..start], &text[end..]);
    *content = crate::editor::content_with_text(&text);
    walk(content, end_of(at, new), Action::Move);
}

/// Leva o cursor ate `to`. `false` quando nao chega.
fn walk(content: &mut Content, to: Place, step: impl Fn(Motion) -> Action) -> bool {
    for _ in 0..MAX_WALK {
        let here = content.cursor_position();
        if here == to {
            return true;
        }
        let motion = if here.0 < to.0 {
            Motion::Down
        } else if here.0 > to.0 {
            Motion::Up
        } else if here.1 < to.1 {
            Motion::Right
        } else {
            Motion::Left
        };
        content.perform(step(motion));
        let now = content.cursor_position();
        // Parado, ou passou do ponto.
        if now == to {
            return true;
        }
        if now == here || (here.0 == to.0 && (here < to) != (now <= to)) {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(content: &Content) -> String {
        lines(content, 0, content.line_count() - 1)
    }

    fn write(history: &mut History, content: &mut Content, text: &str) {
        for c in text.chars() {
            let edit = if c == '\n' {
                Edit::Enter
            } else {
                Edit::Insert(c)
            };
            history.perform(content, Action::Edit(edit));
        }
    }

    #[test]
    fn typing_is_undone_word_by_word_and_redone() {
        let (mut h, mut c) = (History::default(), Content::with_text("fim"));
        write(&mut h, &mut c, "olá mundo\nção ");
        assert_eq!(text(&c), "olá mundo\nção fim");
        let mut seen = Vec::new();
        while h.undo(&mut c) {
            seen.push(text(&c));
        }
        assert_eq!(seen, ["olá mundo\nfim", "olá mundofim", "olá fim", "fim"]);
        assert!(h.redo(&mut c) && h.redo(&mut c));
        assert_eq!(text(&c), "olá mundofim");
        assert_eq!(c.cursor_position(), (0, "olá mundo".len()));
        // Escrever depois de desfazer descarta o que podia ser refeito.
        write(&mut h, &mut c, "!");
        assert!(!h.redo(&mut c));
        assert!(h.undo(&mut c));
        assert_eq!(text(&c), "olá mundofim");
    }

    #[test]
    fn deleting_joins_letters_and_brings_lines_back() {
        let (mut h, mut c) = (History::default(), Content::with_text("um dois\ntres"));
        c.perform(Action::Move(Motion::End));
        for _ in 0..4 {
            h.perform(&mut c, Action::Edit(Edit::Backspace));
        }
        h.perform(&mut c, Action::Edit(Edit::Delete));
        assert_eq!(text(&c), "um tres");
        assert!(h.undo(&mut c));
        assert_eq!(text(&c), "um \ntres");
        assert!(h.undo(&mut c));
        assert_eq!(text(&c), "um dois\ntres");
        assert!(!h.undo(&mut c));
    }

    #[test]
    fn replacing_a_selection_of_lines_is_one_step() {
        let (mut h, mut c) = (History::default(), Content::with_text("a\nbb\nccc\nd"));
        c.perform(Action::Move(Motion::Down));
        c.perform(Action::Select(Motion::Down));
        c.perform(Action::Select(Motion::Down));
        h.perform(
            &mut c,
            Action::Edit(Edit::Paste(Arc::new("x\ny\nz".into()))),
        );
        assert_eq!(text(&c), "a\nx\ny\nzd");
        c.perform(Action::Move(Motion::DocumentStart));
        assert!(h.undo(&mut c));
        assert_eq!(text(&c), "a\nbb\nccc\nd");
        assert!(h.redo(&mut c));
        assert_eq!(text(&c), "a\nx\ny\nzd");
    }

    #[test]
    fn select_all_then_type_is_undone_from_the_top_or_the_end() {
        for backwards in [false, true] {
            let (mut h, mut c) = (History::default(), Content::with_text("um\ndois\n\ntres"));
            if backwards {
                c.perform(Action::Move(Motion::DocumentEnd));
                c.perform(Action::Select(Motion::DocumentStart));
            } else {
                c.perform(Action::SelectAll);
            }
            write(&mut h, &mut c, "novo");
            assert_eq!(text(&c), "novo");
            assert!(h.undo(&mut c));
            assert_eq!(text(&c), "um\ndois\n\ntres");
            assert!(!h.undo(&mut c));
        }
    }

    #[test]
    fn a_composed_letter_and_a_whole_replace_are_undone() {
        let (mut h, mut c) = (History::default(), Content::with_text("e"));
        c.perform(Action::Move(Motion::End));
        write(&mut h, &mut c, "\u{301}");
        assert!(h.undo(&mut c));
        assert_eq!(text(&c), "e");

        let after = "total = total\nfim";
        h.record_whole("valor = valor\nfim", after);
        let mut c = Content::with_text(after);
        assert!(h.undo(&mut c));
        assert_eq!(text(&c), "valor = valor\nfim");
    }
}

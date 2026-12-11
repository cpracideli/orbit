//! Busca de texto no scrollback: indice de ocorrencias puro (sem dependencia de UI).
//!
//! As linhas chegam como texto com exatamente um `char` por celula da grade, de modo que o
//! indice de `char` de uma ocorrencia e a coluna da grade.

use regex::RegexBuilder;

/// Opcoes de uma busca. Por padrao ignora maiusculas/minusculas e trata o texto literalmente.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub regex: bool,
    pub case_sensitive: bool,
}

/// Uma ocorrencia: linha absoluta (`history + linha`), coluna inicial e largura em colunas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchHit {
    pub abs_line: i64,
    pub start_col: usize,
    pub len: usize,
}

/// Procura `query` em `rows` (pares linha absoluta + texto). `Err` traz a mensagem do padrao
/// invalido; consulta vazia devolve lista vazia.
pub fn search_rows<'a, I>(
    rows: I,
    query: &str,
    options: SearchOptions,
) -> Result<Vec<SearchHit>, String>
where
    I: IntoIterator<Item = (i64, &'a str)>,
{
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .size_limit(1 << 20)
        .build()
        .map_err(|e| short_error(&e.to_string()))?;

    let mut hits = Vec::new();
    for (abs_line, text) in rows {
        if text.is_empty() {
            continue;
        }
        let ascii = text.is_ascii();
        for m in re.find_iter(text) {
            if m.start() == m.end() {
                continue;
            }
            let (start_col, len) = if ascii {
                (m.start(), m.end() - m.start())
            } else {
                let start = text[..m.start()].chars().count();
                (start, text[m.start()..m.end()].chars().count())
            };
            hits.push(SearchHit {
                abs_line,
                start_col,
                len,
            });
        }
    }
    Ok(hits)
}

/// Ultima linha util da mensagem de erro do `regex` (a primeira costuma ser so o cabecalho).
fn short_error(msg: &str) -> String {
    msg.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("error: "))
        .unwrap_or_else(|| msg.lines().next().unwrap_or("padrao invalido"))
        .to_string()
}

/// Resultado de uma busca mais a ocorrencia atual, com navegacao circular.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchIndex {
    hits: Vec<SearchHit>,
    current: Option<usize>,
}

impl SearchIndex {
    pub fn new(hits: Vec<SearchHit>) -> Self {
        Self {
            hits,
            current: None,
        }
    }

    pub fn hits(&self) -> &[SearchHit] {
        &self.hits
    }

    pub fn len(&self) -> usize {
        self.hits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<SearchHit> {
        self.current.and_then(|i| self.hits.get(i).copied())
    }

    /// Escolhe a primeira ocorrencia em `abs_line >= from_abs` (ou a ultima, se nao houver).
    pub fn select_from(&mut self, from_abs: i64) -> Option<SearchHit> {
        if self.hits.is_empty() {
            self.current = None;
            return None;
        }
        let idx = self
            .hits
            .iter()
            .position(|h| h.abs_line >= from_abs)
            .unwrap_or(self.hits.len() - 1);
        self.current = Some(idx);
        self.current()
    }

    /// Preserva a ocorrencia atual por posicao apos nova varredura (ou cai na mais proxima).
    pub fn select_near(&mut self, previous: Option<SearchHit>) -> Option<SearchHit> {
        match previous {
            Some(p) => self.select_from(p.abs_line),
            None => {
                self.current = None;
                None
            }
        }
    }

    pub fn next_hit(&mut self) -> Option<SearchHit> {
        if self.hits.is_empty() {
            return None;
        }
        self.current = Some(match self.current {
            Some(i) => (i + 1) % self.hits.len(),
            None => 0,
        });
        self.current()
    }

    pub fn prev_hit(&mut self) -> Option<SearchHit> {
        if self.hits.is_empty() {
            return None;
        }
        let n = self.hits.len();
        self.current = Some(match self.current {
            Some(i) => (i + n - 1) % n,
            None => n - 1,
        });
        self.current()
    }

    /// Texto "atual/total" do contador (ex.: "3/17"); "0/0" sem resultados.
    pub fn counter(&self) -> String {
        format!("{}/{}", self.current.map_or(0, |i| i + 1), self.hits.len())
    }

    /// Ocorrencias que tocam o intervalo de linhas absolutas `[top, bottom)`.
    pub fn visible(&self, top: i64, bottom: i64) -> &[SearchHit] {
        let lo = self.hits.partition_point(|h| h.abs_line < top);
        let hi = self.hits.partition_point(|h| h.abs_line < bottom);
        &self.hits[lo..hi]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows<'a>(lines: &'a [&'a str]) -> Vec<(i64, &'a str)> {
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| (i as i64, *l))
            .collect()
    }

    #[test]
    fn counts_hits_case_insensitive_by_default() {
        let r = rows(&["Foo foo FOO", "nada", "xfoo"]);
        let hits = search_rows(r.clone(), "foo", SearchOptions::default()).unwrap();
        assert_eq!(hits.len(), 4);
        assert_eq!(
            hits[0],
            SearchHit {
                abs_line: 0,
                start_col: 0,
                len: 3
            }
        );
        let cs = SearchOptions {
            case_sensitive: true,
            ..Default::default()
        };
        assert_eq!(search_rows(r, "foo", cs).unwrap().len(), 2);
    }

    #[test]
    fn literal_query_escapes_regex_chars() {
        let r = rows(&["a.b a+b axb"]);
        let hits = search_rows(r, "a.b", SearchOptions::default()).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn regex_mode_and_invalid_pattern() {
        let r = rows(&["erro 12", "erro 7", "ok"]);
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        let hits = search_rows(r.clone(), r"erro \d+", opts).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].len, 7);
        let err = search_rows(r, "(abc", opts).unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn empty_query_and_empty_matches_yield_nothing() {
        let r = rows(&["abc"]);
        assert!(search_rows(r.clone(), "", SearchOptions::default())
            .unwrap()
            .is_empty());
        let opts = SearchOptions {
            regex: true,
            ..Default::default()
        };
        assert!(search_rows(r, "x*", opts).unwrap().is_empty());
    }

    #[test]
    fn columns_are_char_based_for_non_ascii() {
        let r = rows(&["ação: ok"]);
        let hits = search_rows(r, "ok", SearchOptions::default()).unwrap();
        assert_eq!(hits[0].start_col, 6);
    }

    #[test]
    fn navigation_is_circular_and_counter_follows() {
        let r = rows(&["a", "b a", "a"]);
        let mut idx = SearchIndex::new(search_rows(r, "a", SearchOptions::default()).unwrap());
        assert_eq!(idx.counter(), "0/3");
        assert_eq!(idx.next_hit().unwrap().abs_line, 0);
        assert_eq!(idx.counter(), "1/3");
        idx.next_hit();
        idx.next_hit();
        assert_eq!(idx.counter(), "3/3");
        assert_eq!(idx.next_hit().unwrap().abs_line, 0);
        assert_eq!(idx.prev_hit().unwrap().abs_line, 2);
        assert_eq!(idx.counter(), "3/3");
    }

    #[test]
    fn select_from_picks_first_hit_at_or_after_line() {
        let r = rows(&["a", "x", "a", "x", "a"]);
        let mut idx = SearchIndex::new(search_rows(r, "a", SearchOptions::default()).unwrap());
        assert_eq!(idx.select_from(1).unwrap().abs_line, 2);
        assert_eq!(idx.select_from(99).unwrap().abs_line, 4);
        let mut empty = SearchIndex::default();
        assert!(empty.next_hit().is_none() && empty.prev_hit().is_none());
    }

    #[test]
    fn visible_slices_hits_by_line_range() {
        let r = rows(&["a", "a", "a", "a"]);
        let idx = SearchIndex::new(search_rows(r, "a", SearchOptions::default()).unwrap());
        assert_eq!(idx.visible(1, 3).len(), 2);
        assert_eq!(idx.visible(10, 20).len(), 0);
    }
}

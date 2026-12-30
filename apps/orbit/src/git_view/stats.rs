//! Statistics of the repository: who commits and when, in the period the person picks.
//!
//! The history is read once, off the interface thread (`orbit_core::git_stats`), and again only
//! when a branch moves. Changing the period sums up what is already in memory.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{Datelike, Days, Local, Months, NaiveDate};
use iced::widget::canvas::Canvas;
use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, horizontal_rule, mouse_area, pick_list, row, scrollable, text,
    text_input, tooltip, Column, Row, Space,
};
use iced::{Alignment, Element, Font, Length, Padding, Task};
use orbit_core::git::GitError;
use orbit_core::git_stats::{self, Bucket, StatsLog, StatsScope, Summary, MAX_SERIES};

use super::side_by_side::{side_by_side, Split};
use super::stats_charts::{percent, series_color, Line, LinesCanvas, ShareCanvas, Slice};
use super::view::{ellipsize, error_text};
use super::{refs_key, GitView, Mode};
use crate::activity_charts::{
    format_day_label, format_grouped, format_short_date, month_name, Bar, BarsCanvas,
};
use crate::git_panel::run_blocking;
use crate::i18n::{from_english, language, tr, trf, Language};
use crate::icons::Icon;
use crate::theme::{self, space, type_scale, ThemeTokens};
use crate::ui;

/// Rows of the list of people before "Show more", and how many each press adds.
const FIRST_ROWS: usize = 10;
const MORE_ROWS: usize = 100;
/// Width from which two cards fit side by side, and from which the header fits in one line.
const CARDS_ROOM: f32 = 780.0;
const HEADER_ROOM: f32 = 860.0;
const LINES_HEIGHT: f32 = 230.0;
const RING_HEIGHT: f32 = 300.0;
const BARS_HEIGHT: f32 = 190.0;
/// Names in the charts are cut here; the list shows them whole.
const NAME_CHARS: usize = 28;

/// Period of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preset {
    Days30,
    Months3,
    Months6,
    #[default]
    Months12,
    ThisYear,
    Whole,
    Custom,
}

impl Preset {
    const ALL: [Preset; 7] = [
        Preset::Days30,
        Preset::Months3,
        Preset::Months6,
        Preset::Months12,
        Preset::ThisYear,
        Preset::Whole,
        Preset::Custom,
    ];

    fn label(self) -> &'static str {
        match self {
            Preset::Days30 => tr("Últimos 30 dias"),
            Preset::Months3 => tr("Últimos 3 meses"),
            Preset::Months6 => tr("Últimos 6 meses"),
            Preset::Months12 => tr("Últimos 12 meses"),
            Preset::ThisYear => tr("Este ano"),
            Preset::Whole => tr("Todo o histórico"),
            Preset::Custom => tr("Personalizado"),
        }
    }

    /// First and last day, or `None` when the dates typed decide. Months count whole, with the
    /// current one, so the first point of the chart is never half a month.
    fn range(self, today: NaiveDate, log: &StatsLog) -> Option<(NaiveDate, NaiveDate)> {
        let months = |n: u32| {
            let first = today.with_day(1).unwrap_or(today);
            (
                first
                    .checked_sub_months(Months::new(n - 1))
                    .unwrap_or(first),
                today,
            )
        };
        match self {
            Preset::Days30 => Some((
                today.checked_sub_days(Days::new(29)).unwrap_or(today),
                today,
            )),
            Preset::Months3 => Some(months(3)),
            Preset::Months6 => Some(months(6)),
            Preset::Months12 => Some(months(12)),
            Preset::ThisYear => Some(months(today.month())),
            Preset::Whole => log.span(),
            Preset::Custom => None,
        }
    }
}

impl fmt::Display for Preset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// What the pointer is on; the same person stands out in every chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// Row of the list of people.
    Row(usize),
    /// Name under the lines.
    Legend(usize),
    /// Slice of the ring.
    Slice(usize),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(u64, Result<Arc<StatsLog>, GitError>),
    Retry,
    SetScope(StatsScope),
    SetPreset(Preset),
    From(String),
    To(String),
    HoverPoint(Option<usize>),
    HoverWeekday(Option<usize>),
    HoverHour(Option<usize>),
    HoverSlice(Option<usize>),
    /// The pointer entered (`true`) or left a name.
    HoverName(Focus, bool),
    MoreRows,
}

/// Stops the read it belongs to when dropped: another scope, another repository, the area gone.
#[derive(Debug, Default)]
struct Reading(Arc<AtomicBool>);

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub struct Stats {
    scope: StatsScope,
    preset: Preset,
    /// The person picked a period; until then an idle repository opens on its whole history.
    picked: bool,
    from: String,
    to: String,
    log: Option<Arc<StatsLog>>,
    summary: Option<Summary>,
    error: Option<GitError>,
    /// State of the refs the history was read with, or is being read with.
    key: Option<String>,
    reading: Option<Reading>,
    generation: u64,
    /// Changes with the numbers, so the charts draw again.
    version: u64,
    rows: usize,
    focus: Option<Focus>,
    hovered_point: Option<usize>,
    hovered_weekday: Option<usize>,
    hovered_hour: Option<usize>,
}

/// Format of the date fields, as the language writes dates.
fn date_format(language: Language) -> &'static str {
    match language {
        Language::Portuguese => "%d/%m/%Y",
        Language::English => "%Y-%m-%d",
    }
}

fn date_text(date: NaiveDate) -> String {
    date.format(date_format(language())).to_string()
}

/// A date typed as the interface writes it, or as `2026-12-30` in any language. Days before
/// months only count in Portuguese, because 01/10 is another day for many English readers. Years
/// need their four digits, so a date still being typed is not one in the first century.
fn parse_date(value: &str) -> Option<NaiveDate> {
    parse_date_in(language(), value)
}

fn parse_date_in(language: Language, value: &str) -> Option<NaiveDate> {
    let value = value.trim();
    [language, Language::English]
        .into_iter()
        .find_map(|l| NaiveDate::parse_from_str(value, date_format(l)).ok())
        .filter(|d| (1970..10_000).contains(&d.year()))
}

fn commits_text(n: u64) -> String {
    let unit = if n == 1 { "commit" } else { "commits" };
    format!("{} {unit}", format_grouped(n))
}

impl Stats {
    /// Reads again at the next chance, keeping what is on the screen meanwhile.
    pub fn stale(&mut self) {
        self.key = None;
    }

    fn typed_range(&self) -> Option<(NaiveDate, NaiveDate)> {
        let range = (parse_date(&self.from)?, parse_date(&self.to)?);
        (range.0 <= range.1).then_some(range)
    }

    /// Puts the dates of the preset in the fields and sums up the period.
    fn apply(&mut self, today: NaiveDate) {
        let Some(log) = self.log.clone() else {
            return;
        };
        if let Some((from, to)) = self.preset.range(today, &log) {
            self.from = date_text(from);
            self.to = date_text(to);
        }
        let Some((from, to)) = self.typed_range() else {
            return;
        };
        self.summary = Some(log.summary(from, to));
        self.version = self.version.wrapping_add(1);
        self.focus = None;
        self.hovered_point = None;
        self.hovered_weekday = None;
        self.hovered_hour = None;
    }

    fn loaded(&mut self, log: Arc<StatsLog>, today: NaiveDate) {
        self.error = None;
        if !self.picked {
            // An idle repository opens on something, not on an empty year.
            let idle = Preset::default()
                .range(today, &log)
                .is_some_and(|(from, to)| !log.has_commits(from, to));
            self.preset = if idle {
                Preset::Whole
            } else {
                Preset::default()
            };
        }
        self.log = Some(log);
        self.rows = self.rows.max(FIRST_ROWS);
        self.apply(today);
    }

    /// Series of the person under the pointer.
    fn focused_series(&self, series: usize) -> Option<usize> {
        let index = match self.focus? {
            // Everyone past the last color shares one series.
            Focus::Row(i) => i.min(MAX_SERIES),
            Focus::Legend(i) | Focus::Slice(i) => i,
        };
        (index < series).then_some(index)
    }
}

impl GitView {
    /// Reads the history when the page is open and what it shows is not what the repository has.
    pub(super) fn load_stats(&mut self) -> Task<super::Msg> {
        let Some(root) = self.root.clone() else {
            return Task::none();
        };
        if self.mode != Mode::Stats || self.stats.reading.is_some() {
            return Task::none();
        }
        let key = match self.stats.scope {
            StatsScope::AllBranches => refs_key(&self.refs),
            StatsScope::CurrentBranch => self.refs.head_oid.clone().unwrap_or_default(),
        };
        if self.stats.key.as_ref() == Some(&key) {
            return Task::none();
        }
        self.stats.key = Some(key);
        self.stats.generation += 1;
        let generation = self.stats.generation;
        let scope = self.stats.scope;
        let reading = Reading::default();
        let cancel = reading.0.clone();
        self.stats.reading = Some(reading);
        Task::perform(
            run_blocking(move || git_stats::read_stats(&root, scope, &cancel).map(Arc::new)),
            move |result| {
                super::Msg::Stats(Msg::Loaded(
                    generation,
                    result.unwrap_or(Err(GitError::Failed(tr("Leitura interrompida").into()))),
                ))
            },
        )
    }

    pub(super) fn update_stats(&mut self, msg: Msg) -> Task<super::Msg> {
        let stats = &mut self.stats;
        let today = Local::now().date_naive();
        match msg {
            Msg::Loaded(generation, result) => {
                if generation != stats.generation {
                    return Task::none();
                }
                stats.reading = None;
                match result {
                    Ok(log) => stats.loaded(log, today),
                    Err(err) => stats.error = Some(err),
                }
            }
            Msg::Retry => {
                stats.error = None;
                stats.stale();
                return self.load_stats();
            }
            Msg::SetScope(scope) => {
                if stats.scope != scope {
                    stats.scope = scope;
                    stats.reading = None;
                    stats.error = None;
                    stats.stale();
                    return self.load_stats();
                }
            }
            Msg::SetPreset(preset) => {
                stats.preset = preset;
                stats.picked = true;
                stats.rows = FIRST_ROWS;
                stats.apply(today);
            }
            Msg::From(value) => {
                stats.from = value;
                stats.preset = Preset::Custom;
                stats.picked = true;
                stats.apply(today);
            }
            Msg::To(value) => {
                stats.to = value;
                stats.preset = Preset::Custom;
                stats.picked = true;
                stats.apply(today);
            }
            Msg::HoverPoint(hit) => stats.hovered_point = hit,
            Msg::HoverWeekday(hit) => stats.hovered_weekday = hit,
            Msg::HoverHour(hit) => stats.hovered_hour = hit,
            Msg::HoverSlice(hit) => stats.focus = hit.map(Focus::Slice),
            Msg::HoverName(focus, true) => stats.focus = Some(focus),
            Msg::HoverName(focus, false) => {
                // The next name may have been entered already.
                if stats.focus == Some(focus) {
                    stats.focus = None;
                }
            }
            Msg::MoreRows => stats.rows += MORE_ROWS,
        }
        Task::none()
    }

    pub(super) fn view_stats(&self, tokens: ThemeTokens, mono: Font) -> Element<'_, super::Msg> {
        self.stats.view(tokens, mono).map(super::Msg::Stats)
    }
}

// ---- Screen ----

fn body_text<'a>(content: impl text::IntoFragment<'a>, tokens: ThemeTokens) -> text::Text<'a> {
    text(content)
        .size(type_scale::META)
        .font(tokens.font_regular())
        .color(tokens.text_secondary)
}

fn note<'a>(content: impl text::IntoFragment<'a>, tokens: ThemeTokens) -> text::Text<'a> {
    text(content)
        .size(type_scale::LABEL)
        .font(tokens.font_regular())
        .color(tokens.text_muted)
}

fn dot<'a, M: 'a>(color: iced::Color) -> Element<'a, M> {
    container(Space::new(Length::Fixed(8.0), Length::Fixed(8.0)))
        .style(theme::status_dot(color, 8.0))
        .into()
}

fn card<'a>(
    title: &'a str,
    hint: Option<&'a str>,
    content: impl Into<Element<'a, Msg>>,
    tokens: ThemeTokens,
) -> Element<'a, Msg> {
    let mut head = row![text(title)
        .size(type_scale::BODY)
        .font(tokens.font_semibold())
        .color(tokens.text_primary)]
    .spacing(space::SM)
    .align_y(Alignment::End);
    if let Some(hint) = hint {
        head = head.push(note(hint, tokens));
    }
    container(column![head, content.into()].spacing(space::MD))
        .width(Length::Fill)
        .padding(space::LG)
        .style(theme::settings_section_card)
        .into()
}

fn centered<'a>(content: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(content)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

impl Stats {
    fn view(&self, tokens: ThemeTokens, mono: Font) -> Element<'_, Msg> {
        if let Some(err) = &self.error {
            return centered(ui::empty_state(
                Icon::Chart,
                tr("Não deu para ler o histórico"),
                error_text(err),
                vec![button(
                    text(tr("Tentar de novo"))
                        .size(type_scale::META)
                        .font(tokens.font_medium()),
                )
                .padding([6, 12])
                .style(theme::secondary_button)
                .on_press(Msg::Retry)
                .into()],
                tokens,
            ));
        }
        let (Some(log), summary) = (&self.log, &self.summary) else {
            return centered(ui::empty_state(
                Icon::Chart,
                tr("Lendo o histórico..."),
                tr("Num repositório grande isso leva alguns segundos."),
                Vec::new(),
                tokens,
            ));
        };
        if log.is_empty() {
            return centered(ui::empty_state(
                Icon::Chart,
                tr("Nenhum commit ainda"),
                tr("Os gráficos aparecem depois do primeiro commit."),
                Vec::new(),
                tokens,
            ));
        }
        let page: Element<'_, Msg> = match summary {
            Some(s) if s.total > 0 => scrollable(
                container(self.view_cards(log, s, tokens, mono)).padding(Padding {
                    top: space::LG,
                    right: space::XL,
                    bottom: space::XL,
                    left: space::LG,
                }),
            )
            .direction(theme::thin_scroll())
            .style(theme::subtle_scrollbar)
            .height(Length::Fill)
            .into(),
            _ => centered(ui::empty_state(
                Icon::Chart,
                tr("Nenhum commit neste período"),
                match log.span() {
                    Some((first, last)) => trf(
                        "O histórico vai de {from} a {to}.",
                        &[("from", &date_text(first)), ("to", &date_text(last))],
                    ),
                    None => String::new(),
                },
                vec![button(
                    text(tr("Ver todo o histórico"))
                        .size(type_scale::META)
                        .font(tokens.font_medium()),
                )
                .padding([6, 12])
                .style(theme::secondary_button)
                .on_press(Msg::SetPreset(Preset::Whole))
                .into()],
                tokens,
            )),
        };
        column![
            self.view_header(tokens),
            horizontal_rule(1).style(theme::hairline_rule),
            page,
        ]
        .into()
    }

    fn view_header(&self, tokens: ThemeTokens) -> Element<'_, Msg> {
        let summary = self.summary.as_ref();
        let total = commits_text(summary.map_or(0, |s| u64::from(s.total)));
        let people = summary.map_or(0, |s| s.authors.len());
        let headline = match people {
            0 => total,
            1 => trf("{commits} de 1 pessoa", &[("commits", &total)]),
            n => trf(
                "{commits} de {n} pessoas",
                &[("commits", &total), ("n", &format_grouped(n as u64))],
            ),
        };
        let mut title = row![text(headline)
            .size(type_scale::FIELD)
            .font(tokens.font_semibold())
            .color(tokens.text_primary)
            .wrapping(Wrapping::None)]
        .spacing(space::SM)
        .align_y(Alignment::Center);
        if self.reading.is_some() {
            title = title.push(note(tr("Atualizando..."), tokens));
        }

        let segment = |label: &'static str, scope: StatsScope| {
            button(
                text(label)
                    .size(type_scale::META)
                    .font(tokens.font_medium())
                    .wrapping(Wrapping::None),
            )
            .padding([4, 10])
            .style(theme::settings_segment_button(self.scope == scope))
            .on_press(Msg::SetScope(scope))
        };
        let scope = container(
            row![
                segment(tr("Todas as branches"), StatsScope::AllBranches),
                segment(tr("Branch atual"), StatsScope::CurrentBranch),
            ]
            .spacing(2),
        )
        .padding(2)
        .style(theme::settings_segment_track);

        let period = pick_list(Preset::ALL, Some(self.preset), Msg::SetPreset)
            .text_size(type_scale::META)
            .padding([5, 10])
            .width(Length::Fixed(156.0))
            .font(tokens.font_regular())
            .style(theme::settings_pick_list)
            .menu_style(theme::settings_pick_menu);
        // Only the date that is wrong turns red; both do when they are backwards.
        let (from, to) = (parse_date(&self.from), parse_date(&self.to));
        let backwards = from.zip(to).is_some_and(|(from, to)| from > to);
        let field = |value: &str, wrong: bool, on_input: fn(String) -> Msg| {
            text_input(tr("dd/mm/aaaa"), value)
                .on_input(on_input)
                .size(type_scale::META)
                .padding([5, 8])
                .width(Length::Fixed(92.0))
                .font(tokens.font_regular())
                .style(theme::hex_input_style(wrong || backwards))
        };
        let dates = row![
            field(&self.from, from.is_none(), Msg::From),
            note(tr("até"), tokens),
            field(&self.to, to.is_none(), Msg::To),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let controls = row![scope, period, dates]
            .spacing(space::SM)
            .align_y(Alignment::Center);
        container(side_by_side(
            title,
            controls.wrap(),
            Split::Trailing,
            HEADER_ROOM,
            space::SM,
        ))
        .padding([8.0, space::LG])
        .width(Length::Fill)
        .into()
    }

    fn view_cards<'a>(
        &'a self,
        log: &'a StatsLog,
        summary: &'a Summary,
        tokens: ThemeTokens,
        mono: Font,
    ) -> Element<'a, Msg> {
        let names: Vec<String> = summary
            .series
            .iter()
            .map(|s| match s.author.and_then(|i| log.authors.get(i)) {
                Some(author) => ellipsize(&author.name, NAME_CHARS),
                None => trf("Outros ({n})", &[("n", &summary.others)]),
            })
            .collect();
        let focus = self.focused_series(summary.series.len());

        let time = card(
            match summary.bucket {
                Bucket::Month => tr("Commits por mês"),
                Bucket::Week => tr("Commits por semana"),
                Bucket::Day => tr("Commits por dia"),
            },
            None,
            self.view_lines(summary, &names, focus, tokens),
            tokens,
        );
        let people = card(
            tr("Quem contribuiu"),
            None,
            self.view_people(log, summary, tokens),
            tokens,
        );
        let share = card(
            tr("Parte de cada um"),
            None,
            self.view_share(summary, &names, focus, tokens),
            tokens,
        );
        let weekdays = card(
            tr("Commits por dia da semana"),
            None,
            self.view_weekdays(summary, tokens, mono),
            tokens,
        );
        let hours = card(
            tr("Commits por hora do dia"),
            Some(tr("no relógio de quem fez o commit")),
            self.view_hours(summary, tokens, mono),
            tokens,
        );
        let pair = |left, right, share| {
            side_by_side(left, right, Split::Share(share), CARDS_ROOM, space::MD)
        };
        column![time, pair(people, share, 0.5), pair(weekdays, hours, 0.4),]
            .spacing(space::MD)
            .width(Length::Fill)
            .into()
    }

    fn view_lines<'a>(
        &'a self,
        summary: &'a Summary,
        names: &[String],
        focus: Option<usize>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let labels = summary
            .buckets
            .iter()
            .map(|date| match summary.bucket {
                Bucket::Month => {
                    let label = format!("{} {}", month_name(*date), date.year());
                    (label.clone(), label)
                }
                Bucket::Week => (
                    format_day_label(*date),
                    trf("Semana de {date}", &[("date", &format_short_date(*date))]),
                ),
                Bucket::Day => (format_day_label(*date), format_short_date(*date)),
            })
            .collect();
        let chart = Canvas::new(LinesCanvas {
            lines: summary
                .series
                .iter()
                .zip(names)
                .map(|(s, name)| Line {
                    color: series_color(s.color, &tokens),
                    name: name.clone(),
                    counts: &s.counts,
                })
                .collect(),
            labels,
            focus,
            hovered: self.hovered_point,
            version: self.version,
            tokens,
            on_hover: Msg::HoverPoint,
        })
        .width(Length::Fill)
        .height(Length::Fixed(LINES_HEIGHT));

        let legend: Vec<Element<'a, Msg>> = summary
            .series
            .iter()
            .zip(names)
            .enumerate()
            .map(|(i, (s, name))| {
                mouse_area(
                    row![
                        dot(series_color(s.color, &tokens)),
                        body_text(name.clone(), tokens).wrapping(Wrapping::None),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .on_enter(Msg::HoverName(Focus::Legend(i), true))
                .on_exit(Msg::HoverName(Focus::Legend(i), false))
                .into()
            })
            .collect();
        column![chart, Row::with_children(legend).spacing(space::LG).wrap()]
            .spacing(space::SM)
            .into()
    }

    fn view_people<'a>(
        &'a self,
        log: &'a StatsLog,
        summary: &'a Summary,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        // One or two more rows take less room than a button for them.
        let everyone = summary.authors.len() <= self.rows + 2;
        let shown = if everyone {
            &summary.authors[..]
        } else {
            &summary.authors[..self.rows]
        };
        let mut same_name: HashMap<&str, usize> = HashMap::new();
        for a in shown {
            *same_name
                .entry(log.authors[a.author].name.as_str())
                .or_default() += 1;
        }
        let mut list = Column::new();
        for (i, count) in shown.iter().enumerate() {
            let author = &log.authors[count.author];
            let color = summary
                .series
                .get(i.min(MAX_SERIES))
                .map_or(MAX_SERIES, |s| s.color);
            let mut who = row![
                dot(series_color(color, &tokens)),
                text(author.name.as_str())
                    .size(type_scale::BODY)
                    .font(tokens.font_regular())
                    .color(tokens.text_primary)
                    .wrapping(Wrapping::None),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            if author.signatures.len() > 1 {
                who = who.push(
                    note(
                        trf("{n} assinaturas", &[("n", &author.signatures.len())]),
                        tokens,
                    )
                    .wrapping(Wrapping::None),
                );
            } else if same_name[author.name.as_str()] > 1 {
                // Two people with one name: the e-mail tells them apart.
                let signature = author.signatures.first().map_or("", String::as_str);
                let email = signature.rsplit_once('<').map_or(signature, |(_, e)| e);
                who = who.push(note(email.trim_end_matches('>'), tokens).wrapping(Wrapping::None));
            }
            let share = count.commits as f32 / summary.total.max(1) as f32;
            let line = container(
                row![
                    container(who).width(Length::Fill).clip(true),
                    text(format_grouped(u64::from(count.commits)))
                        .size(type_scale::BODY)
                        .font(tokens.font_medium())
                        .color(tokens.text_primary),
                    note(percent(share), tokens)
                        .width(Length::Fixed(38.0))
                        .align_x(iced::alignment::Horizontal::Right),
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            )
            .height(Length::Fixed(28.0))
            .center_y(Length::Fixed(28.0))
            .padding([0.0, space::SM])
            .style(move |_: &iced::Theme| container::Style {
                background: (self.focus == Some(Focus::Row(i))).then(|| tokens.hover.into()),
                border: iced::Border {
                    radius: tokens.radius_sm().into(),
                    ..Default::default()
                },
                ..Default::default()
            });
            let line = mouse_area(line)
                .on_enter(Msg::HoverName(Focus::Row(i), true))
                .on_exit(Msg::HoverName(Focus::Row(i), false));
            if i > 0 {
                list = list.push(horizontal_rule(1).style(theme::hairline_rule));
            }
            list = list.push(if author.signatures.len() > 1 {
                let all = author
                    .signatures
                    .iter()
                    .take(12)
                    .map(|s| note(s.as_str(), tokens).into());
                tooltip(
                    line,
                    container(Column::with_children(all).spacing(2))
                        .padding([6, 10])
                        .style(theme::tooltip_box),
                    tooltip::Position::Bottom,
                )
                .into()
            } else {
                Element::from(line)
            });
        }
        let hidden = summary.authors.len() - shown.len();
        if hidden > 0 {
            list = list.push(
                container(
                    button(
                        text(trf("Mostrar mais ({n})", &[("n", &hidden)]))
                            .size(type_scale::META)
                            .font(tokens.font_medium()),
                    )
                    .padding([4, 10])
                    .style(theme::secondary_button)
                    .on_press(Msg::MoreRows),
                )
                .padding(Padding {
                    top: space::SM,
                    ..Padding::ZERO
                }),
            );
        }
        let joined = shown
            .iter()
            .any(|a| log.authors[a.author].signatures.len() > 1);
        let hint = joined.then(|| {
            note(
                tr("Assinaturas com o mesmo e-mail ou o mesmo nome completo contam como uma pessoa. O .mailmap do repositório também vale."),
                tokens,
            )
        });
        column![list].push_maybe(hint).spacing(space::SM).into()
    }

    fn view_share<'a>(
        &'a self,
        summary: &'a Summary,
        names: &[String],
        focus: Option<usize>,
        tokens: ThemeTokens,
    ) -> Element<'a, Msg> {
        let center = match focus.and_then(|i| Some((summary.series.get(i)?, names.get(i)?))) {
            Some((s, name)) => (
                percent(s.commits as f32 / summary.total.max(1) as f32),
                ellipsize(name, 18),
            ),
            None => (
                format_grouped(u64::from(summary.total)),
                if summary.total == 1 {
                    "commit"
                } else {
                    "commits"
                }
                .to_string(),
            ),
        };
        Canvas::new(ShareCanvas {
            slices: summary
                .series
                .iter()
                .map(|s| Slice {
                    color: series_color(s.color, &tokens),
                    value: s.commits,
                })
                .collect(),
            focus,
            center,
            version: self.version,
            tokens,
            on_hover: Msg::HoverSlice,
        })
        .width(Length::Fill)
        .height(Length::Fixed(RING_HEIGHT))
        .into()
    }

    fn view_weekdays<'a>(
        &'a self,
        summary: &'a Summary,
        tokens: ThemeTokens,
        mono: Font,
    ) -> Element<'a, Msg> {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let bars = DAYS
            .iter()
            .zip(summary.weekdays)
            .map(|(day, n)| (from_english(day).to_string(), n))
            .collect();
        self.view_bars(bars, self.hovered_weekday, Msg::HoverWeekday, tokens, mono)
    }

    fn view_hours<'a>(
        &'a self,
        summary: &'a Summary,
        tokens: ThemeTokens,
        mono: Font,
    ) -> Element<'a, Msg> {
        let bars = summary
            .hours
            .iter()
            .enumerate()
            .map(|(hour, n)| (hour.to_string(), *n))
            .collect();
        self.view_bars(bars, self.hovered_hour, Msg::HoverHour, tokens, mono)
    }

    fn view_bars<'a>(
        &'a self,
        bars: Vec<(String, u32)>,
        hovered: Option<usize>,
        on_hover: fn(Option<usize>) -> Msg,
        tokens: ThemeTokens,
        mono: Font,
    ) -> Element<'a, Msg> {
        let hourly = bars.len() == 24;
        Canvas::new(BarsCanvas {
            bars: bars
                .into_iter()
                .map(|(label, n)| Bar {
                    up: u64::from(n),
                    down: 0,
                    partial: false,
                    tooltip: format!(
                        "{label}{} · {}",
                        if hourly { "h" } else { "" },
                        commits_text(u64::from(n))
                    ),
                    label,
                })
                .collect(),
            diverging: false,
            average: None,
            axis: format_grouped,
            hovered,
            version: self.version,
            tokens,
            mono,
            on_hover,
        })
        .width(Length::Fill)
        .height(Length::Fixed(BARS_HEIGHT))
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn presets_count_whole_months_and_the_current_one() {
        let log = StatsLog::default();
        let today = date(2026, 12, 30);
        let range = |p: Preset| p.range(today, &log);
        assert_eq!(range(Preset::Days30), Some((date(2026, 12, 1), today)));
        assert_eq!(range(Preset::Months3), Some((date(2026, 10, 1), today)));
        assert_eq!(range(Preset::Months12), Some((date(2026, 1, 1), today)));
        assert_eq!(range(Preset::ThisYear), Some((date(2026, 1, 1), today)));
        assert_eq!(range(Preset::Whole), None);
        assert_eq!(range(Preset::Custom), None);
        // The last day of a long month does not skip a short one.
        assert_eq!(
            Preset::Months6.range(date(2026, 7, 31), &log),
            Some((date(2026, 2, 1), date(2026, 7, 31)))
        );
    }

    #[test]
    fn dates_are_read_as_the_language_writes_them_and_only_when_complete() {
        let pt = |value| parse_date_in(Language::Portuguese, value);
        let en = |value| parse_date_in(Language::English, value);
        assert_eq!(pt(" 01/09/2025 "), Some(date(2025, 9, 1)));
        assert_eq!(pt("2025-09-01"), Some(date(2025, 9, 1)));
        assert_eq!(en("2025-09-01"), Some(date(2025, 9, 1)));
        assert_eq!(en("01/09/2025"), None);
        for partial in ["", "01/09", "01/09/20", "31/02/2026", "2025-13-01", "ontem"] {
            assert_eq!(pt(partial), None, "{partial:?}");
        }
    }

    #[test]
    fn a_wrong_date_keeps_the_last_period_on_the_screen() {
        let today = date(2026, 12, 30);
        let mut stats = Stats::default();
        stats.loaded(Arc::new(StatsLog::default()), today);
        // Nothing in the last year: the whole history, which here has no dates either.
        assert_eq!(stats.preset, Preset::Whole);

        stats.preset = Preset::Custom;
        stats.from = "01/01/2026".into();
        stats.to = "31/03/2026".into();
        stats.apply(today);
        let seen = stats.summary.as_ref().map(|s| (s.from, s.to));
        assert_eq!(seen, Some((date(2026, 1, 1), date(2026, 3, 31))));
        let version = stats.version;

        stats.to = "31/03/20".into();
        stats.apply(today);
        assert_eq!(stats.summary.as_ref().map(|s| (s.from, s.to)), seen);
        assert_eq!(stats.version, version);
        // Backwards is not a period.
        stats.to = "31/12/2025".into();
        assert_eq!(stats.typed_range(), None);
    }

    #[test]
    fn leaving_a_name_does_not_undo_the_next_one() {
        let mut view = GitView::default();
        let _ = view.update_stats(Msg::HoverName(Focus::Row(2), true));
        // Going up the list, the row above is entered before this one is left.
        let _ = view.update_stats(Msg::HoverName(Focus::Row(1), true));
        let _ = view.update_stats(Msg::HoverName(Focus::Row(2), false));
        assert_eq!(view.stats.focus, Some(Focus::Row(1)));
        let _ = view.update_stats(Msg::HoverName(Focus::Row(1), false));
        assert_eq!(view.stats.focus, None);
    }

    #[test]
    fn dropping_a_read_stops_it() {
        let reading = Reading::default();
        let flag = reading.0.clone();
        assert!(!flag.load(Ordering::Relaxed));
        drop(reading);
        assert!(flag.load(Ordering::Relaxed));
    }
}

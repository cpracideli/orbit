//! Repository statistics: who commits and when, for the Statistics screen of the Git area.
//!
//! [`read_stats`] walks the whole history once, off the interface thread, and keeps twelve bytes
//! per commit. Any period is then summed up from memory by [`StatsLog::summary`], without `git`.
//!
//! One person can sign commits in more than one way. The repository's `.mailmap` is applied by
//! git itself; on top of it, signatures with the same e-mail or the same full name count as one
//! person ("Silva, Ana" is "Ana Silva").

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Datelike, Months, NaiveDate};

use crate::git::{git_command, GitError};
use crate::i18n::tr;

const FIELD: u8 = 0x1f;
/// Authors drawn with a line and a color of their own; the others are summed up in one.
pub const MAX_SERIES: usize = 8;
/// Longest periods, in days, shown day by day and week by week. Past them it goes by month.
const MAX_DAILY_DAYS: i64 = 31;
const MAX_WEEKLY_DAYS: i64 = 93;

/// Which commits count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatsScope {
    /// The same commits as "All commits": every branch, remote branch and tag.
    #[default]
    AllBranches,
    /// Only what the current branch contains.
    CurrentBranch,
}

/// A commit, reduced to what the charts need. The day and the hour are the author's local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    /// Days since 1970-01-01.
    day: i32,
    author: u32,
    hour: u8,
}

/// A person, after joining the signatures that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    /// Every signature found (`Name <email>`), the most used first.
    pub signatures: Vec<String>,
    /// Commits in the whole history.
    pub commits: u32,
}

/// The history of a repository, ready to be summed up for any period.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatsLog {
    /// People, from the most commits to the fewest in the whole history.
    pub authors: Vec<Author>,
    /// Commits, from the oldest day to the newest.
    entries: Vec<Entry>,
}

/// How the time axis is divided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Day,
    /// Sunday to Saturday.
    Week,
    Month,
}

/// Commits of one person in a period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthorCount {
    /// Index in [`StatsLog::authors`].
    pub author: usize,
    pub commits: u32,
}

/// One line of the chart over time, and one slice of the share chart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    /// `None` sums up everyone past [`MAX_SERIES`].
    pub author: Option<usize>,
    /// Which of the [`MAX_SERIES`] colors this person has. It follows the place in the whole
    /// history, so changing the period does not repaint people.
    pub color: usize,
    pub commits: u32,
    /// Commits in each bucket of [`Summary::buckets`].
    pub counts: Vec<u32>,
}

/// Everything the screen shows for a period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub total: u32,
    pub bucket: Bucket,
    /// First day of each bucket.
    pub buckets: Vec<NaiveDate>,
    /// People with commits in the period, most first.
    pub authors: Vec<AuthorCount>,
    pub series: Vec<Series>,
    /// People summed up in the last series.
    pub others: usize,
    /// Commits by day of the week, Sunday first.
    pub weekdays: [u32; 7],
    pub hours: [u32; 24],
}

/// Days from 0001-01-01 (chrono's count) to 1970-01-01.
const EPOCH_CE: i32 = 719_163;

fn day_of(date: NaiveDate) -> i32 {
    date.num_days_from_ce() - EPOCH_CE
}

fn date_of(day: i32) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(day.checked_add(EPOCH_CE)?)
}

/// Day of the week, Sunday first. 1970-01-01 was a Thursday.
fn weekday(day: i32) -> usize {
    (day + 4).rem_euclid(7) as usize
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

fn month_index(date: NaiveDate) -> i32 {
    date.year() * 12 + date.month0() as i32
}

impl StatsLog {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Commits read, in the whole history.
    pub fn total(&self) -> usize {
        self.entries.len()
    }

    /// Days of the oldest and the newest commit.
    pub fn span(&self) -> Option<(NaiveDate, NaiveDate)> {
        Some((
            date_of(self.entries.first()?.day)?,
            date_of(self.entries.last()?.day)?,
        ))
    }

    fn between(&self, from: NaiveDate, to: NaiveDate) -> &[Entry] {
        let (from, to) = (day_of(from), day_of(to));
        let start = self.entries.partition_point(|e| e.day < from);
        let end = self.entries.partition_point(|e| e.day <= to);
        self.entries.get(start..end).unwrap_or_default()
    }

    /// Whether any commit falls in the period, both ends included.
    pub fn has_commits(&self, from: NaiveDate, to: NaiveDate) -> bool {
        !self.between(from, to).is_empty()
    }

    /// Sums up the period, both ends included. `from` after `to` gives the same period swapped.
    pub fn summary(&self, from: NaiveDate, to: NaiveDate) -> Summary {
        let (from, to) = (from.min(to), from.max(to));
        let entries = self.between(from, to);

        let mut commits = vec![0u32; self.authors.len()];
        let mut weekdays = [0u32; 7];
        let mut hours = [0u32; 24];
        for e in entries {
            commits[e.author as usize] += 1;
            weekdays[weekday(e.day)] += 1;
            hours[usize::from(e.hour.min(23))] += 1;
        }
        let mut authors: Vec<AuthorCount> = commits
            .iter()
            .enumerate()
            .filter(|(_, n)| **n > 0)
            .map(|(author, n)| AuthorCount {
                author,
                commits: *n,
            })
            .collect();
        // Ties keep the order of the whole history.
        authors.sort_by_key(|a| std::cmp::Reverse(a.commits));

        let days = (to - from).num_days() + 1;
        let bucket = if days <= MAX_DAILY_DAYS {
            Bucket::Day
        } else if days <= MAX_WEEKLY_DAYS {
            Bucket::Week
        } else {
            Bucket::Month
        };
        // The first week is the one `from` falls in, whatever its weekday.
        let first_day = match bucket {
            Bucket::Week => day_of(from) - weekday(day_of(from)) as i32,
            Bucket::Day | Bucket::Month => day_of(from),
        };
        let buckets: Vec<NaiveDate> = match bucket {
            Bucket::Day => from.iter_days().take_while(|d| *d <= to).collect(),
            Bucket::Week => (first_day..=day_of(to))
                .step_by(7)
                .filter_map(date_of)
                .collect(),
            Bucket::Month => {
                let first = first_of_month(from);
                (0..=(month_index(to) - month_index(from)).max(0) as u32)
                    .filter_map(|n| first.checked_add_months(Months::new(n)))
                    .collect()
            }
        };

        let top = &authors[..authors.len().min(MAX_SERIES)];
        let colors = series_colors(top);
        let mut series: Vec<Series> = top
            .iter()
            .zip(colors)
            .map(|(a, color)| Series {
                author: Some(a.author),
                color,
                commits: a.commits,
                counts: vec![0; buckets.len()],
            })
            .collect();
        let others = authors.len() - top.len();
        if others > 0 {
            series.push(Series {
                author: None,
                color: MAX_SERIES,
                commits: authors[top.len()..].iter().map(|a| a.commits).sum(),
                counts: vec![0; buckets.len()],
            });
        }
        // Series of each author; everyone without a line of their own goes to the last one.
        let mut line_of = vec![series.len().saturating_sub(1); self.authors.len()];
        for (line, a) in top.iter().enumerate() {
            line_of[a.author] = line;
        }
        let first_month = month_index(from);
        // Commits are in day order, so the bucket is only looked up when the day changes.
        let mut current: Option<(i32, usize)> = None;
        for e in entries {
            let slot = match current {
                Some((day, slot)) if day == e.day => slot,
                _ => {
                    let slot = match bucket {
                        Bucket::Day => (e.day - first_day) as usize,
                        Bucket::Week => ((e.day - first_day) / 7) as usize,
                        Bucket::Month => date_of(e.day)
                            .map_or(0, |d| (month_index(d) - first_month).max(0) as usize),
                    };
                    current = Some((e.day, slot));
                    slot
                }
            };
            if let Some(n) = series
                .get_mut(line_of[e.author as usize])
                .and_then(|s| s.counts.get_mut(slot))
            {
                *n += 1;
            }
        }

        Summary {
            from,
            to,
            total: entries.len() as u32,
            bucket,
            buckets,
            authors,
            series,
            others,
            weekdays,
            hours,
        }
    }
}

/// Color of each person in `top`: their place in the whole history when it is one of the first
/// [`MAX_SERIES`], or a color nobody else in the period is using.
fn series_colors(top: &[AuthorCount]) -> Vec<usize> {
    let mut used = [false; MAX_SERIES];
    for a in top {
        if let Some(slot) = used.get_mut(a.author) {
            *slot = true;
        }
    }
    top.iter()
        .map(|a| {
            if a.author < MAX_SERIES {
                return a.author;
            }
            let free = used.iter().position(|u| !u).unwrap_or(0);
            used[free] = true;
            free
        })
        .collect()
}

/// Reads the whole history of `root`. It blocks: run it off the interface thread.
///
/// Raising `cancel` stops `git` and returns an error, so leaving the screen or switching
/// repositories never leaves a long read behind.
pub fn read_stats(
    root: &Path,
    scope: StatsScope,
    cancel: &AtomicBool,
) -> Result<StatsLog, GitError> {
    let mut cmd = git_command(root);
    cmd.args([
        "log",
        "--no-color",
        "--no-show-signature",
        "--encoding=UTF-8",
        "--date=raw",
        "--format=%aN%x1f%aE%x1f%ad",
    ]);
    match scope {
        StatsScope::AllBranches => cmd.args(["--branches", "--remotes", "--tags", "HEAD"]),
        StatsScope::CurrentBranch => cmd.arg("HEAD"),
    };
    let mut child = cmd
        .arg("--")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                GitError::NotInstalled
            } else {
                GitError::Failed(e.to_string())
            }
        })?;
    // Read apart, so a repository full of warnings cannot fill the pipe and block git.
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut raw = Vec::new();
            let _ = pipe.read_to_end(&mut raw);
            String::from_utf8_lossy(&raw).into_owned()
        })
    });

    let mut reader = Reader::default();
    let mut read_error = None;
    if let Some(stdout) = child.stdout.take() {
        let mut stdout = BufReader::with_capacity(256 * 1024, stdout);
        let mut line = Vec::with_capacity(256);
        loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                break;
            }
            line.clear();
            match stdout.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(_) => reader.push(&line),
                Err(e) => {
                    read_error = Some(e.to_string());
                    let _ = child.kill();
                    break;
                }
            }
        }
    }
    let status = child.wait().map_err(|e| GitError::Failed(e.to_string()))?;
    let stderr = stderr.and_then(|t| t.join().ok()).unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        return Err(GitError::Failed(tr("Leitura interrompida").into()));
    }
    if let Some(err) = read_error {
        return Err(GitError::Failed(err));
    }
    if !status.success() {
        // A repository without commits has an empty history, not an error.
        if stderr.contains("does not have any commits")
            || stderr.contains("bad default revision")
            || stderr.contains("unknown revision")
            || stderr.contains("bad revision 'HEAD'")
        {
            return Ok(StatsLog::default());
        }
        let line = stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or(tr("git falhou"));
        return Err(if line.contains("not a git repository") {
            GitError::NotARepository
        } else {
            GitError::Failed(line.to_string())
        });
    }
    Ok(reader.finish())
}

/// A name and e-mail exactly as git gave them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Signature {
    name: String,
    email: String,
    commits: u32,
}

/// Builds a [`StatsLog`] from the lines of `git log`.
#[derive(Default)]
struct Reader {
    known: HashMap<Vec<u8>, u32>,
    signatures: Vec<Signature>,
    entries: Vec<Entry>,
}

impl Reader {
    /// One line: name, e-mail and `<seconds> <+hhmm>`. A commit without a valid date has no
    /// place on a time axis and is left out.
    fn push(&mut self, line: &[u8]) {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let Some(cut) = line.iter().rposition(|b| *b == FIELD) else {
            return;
        };
        let (who, date) = (&line[..cut], &line[cut + 1..]);
        let Some((day, hour)) = std::str::from_utf8(date).ok().and_then(parse_raw_date) else {
            return;
        };
        let author = match self.known.get(who) {
            Some(index) => *index,
            None => {
                let index = self.signatures.len() as u32;
                let split = who.iter().position(|b| *b == FIELD).unwrap_or(who.len());
                let text = |raw: &[u8]| String::from_utf8_lossy(raw).trim().to_string();
                self.signatures.push(Signature {
                    name: text(&who[..split]),
                    email: text(who.get(split + 1..).unwrap_or_default()),
                    commits: 0,
                });
                self.known.insert(who.to_vec(), index);
                index
            }
        };
        self.signatures[author as usize].commits += 1;
        self.entries.push(Entry { day, author, hour });
    }

    fn finish(self) -> StatsLog {
        let Self {
            signatures,
            mut entries,
            ..
        } = self;
        let (authors, author_of) = join_signatures(&signatures);
        for e in &mut entries {
            e.author = author_of[e.author as usize];
        }
        entries.sort_by_key(|e| e.day);
        entries.shrink_to_fit();
        StatsLog { authors, entries }
    }
}

/// Day and hour on the author's clock from git's raw date (`1700000000 -0300`).
fn parse_raw_date(raw: &str) -> Option<(i32, u8)> {
    let (seconds, zone) = raw.trim().split_once(' ')?;
    let seconds: i64 = seconds.parse().ok().filter(|s| *s > 0)?;
    let (sign, digits) = match zone.split_at_checked(1)? {
        ("+", d) => (1, d),
        ("-", d) => (-1, d),
        _ => return None,
    };
    let digits: i64 = digits.parse().ok()?;
    let offset = sign * ((digits / 100) * 3600 + (digits % 100) * 60);
    let local = seconds.checked_add(offset)?;
    let day = i32::try_from(local.div_euclid(86_400)).ok()?;
    // Dates past what the calendar can show are as good as no date.
    date_of(day).filter(|d| d.year() < 10_000)?;
    Some((day, (local.rem_euclid(86_400) / 3600) as u8))
}

/// The e-mail that identifies a person, or `None` for the ones many people share.
fn email_key(email: &str) -> Option<String> {
    let email = email.trim().to_lowercase();
    let (user, domain) = email.rsplit_once('@')?;
    if user.is_empty() || domain.is_empty() {
        return None;
    }
    if domain == "users.noreply.github.com" {
        // `1234567+user@` and `user@` are the same GitHub account.
        let user = user.split_once('+').map_or(user, |(_, user)| user);
        return Some(format!("{user}@{domain}"));
    }
    let shared = matches!(user, "noreply" | "no-reply" | "you" | "root")
        || domain == "example.com"
        || domain == "(none)"
        || domain.starts_with("localhost");
    (!shared).then_some(email)
}

/// The full name that identifies a person. A single word ("ana", "root") is not enough.
fn name_key(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    // "Silva, Ana", as company directories write it, is "Ana Silva".
    let name = match name.split_once(',') {
        Some((last, first)) if !first.contains(',') => format!("{first} {last}"),
        _ => name,
    };
    let words: Vec<&str> = name.split_whitespace().collect();
    (words.len() > 1 && words != ["your", "name"]).then(|| words.join(" "))
}

fn root_of(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Joins the signatures of each person. Returns the people, most commits first, and which one
/// each signature belongs to.
fn join_signatures(signatures: &[Signature]) -> (Vec<Author>, Vec<u32>) {
    let mut parent: Vec<usize> = (0..signatures.len()).collect();
    let mut by_email: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (i, s) in signatures.iter().enumerate() {
        for (map, key) in [
            (&mut by_email, email_key(&s.email)),
            (&mut by_name, name_key(&s.name)),
        ] {
            let Some(key) = key else { continue };
            let other = *map.entry(key).or_insert(i);
            let (a, b) = (root_of(&mut parent, i), root_of(&mut parent, other));
            parent[a.max(b)] = a.min(b);
        }
    }

    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..signatures.len() {
        groups.entry(root_of(&mut parent, i)).or_default().push(i);
    }
    // The newest signature comes first in the history, so ties follow the current name.
    let mut people: Vec<(u32, Vec<usize>)> = groups
        .into_values()
        .map(|mut members| {
            members.sort_by_key(|i| (std::cmp::Reverse(signatures[*i].commits), *i));
            let commits = members.iter().map(|i| signatures[*i].commits).sum();
            (commits, members)
        })
        .collect();
    people.sort_by_key(|(commits, members)| (std::cmp::Reverse(*commits), members[0]));

    let mut author_of = vec![0u32; signatures.len()];
    let authors = people
        .into_iter()
        .enumerate()
        .map(|(index, (commits, members))| {
            for i in &members {
                author_of[*i] = index as u32;
            }
            let name = members
                .iter()
                .map(|i| signatures[*i].name.as_str())
                .find(|n| !n.is_empty())
                .unwrap_or(signatures[members[0]].email.as_str());
            Author {
                name: name.to_string(),
                signatures: members
                    .iter()
                    .map(|i| format!("{} <{}>", signatures[*i].name, signatures[*i].email))
                    .collect(),
                commits,
            }
        })
        .collect();
    (authors, author_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn log(lines: &[(&str, &str, &str)]) -> StatsLog {
        let mut reader = Reader::default();
        for (name, email, when) in lines {
            reader.push(format!("{name}\u{1f}{email}\u{1f}{when}\n").as_bytes());
        }
        reader.finish()
    }

    /// Raw git date for a moment on the clock of the time zone `hours` from UTC.
    fn at(day: NaiveDate, hour: i64, zone: i64) -> String {
        let seconds = i64::from(day_of(day)) * 86_400 + (hour - zone) * 3600;
        let sign = if zone < 0 { '-' } else { '+' };
        format!("{seconds} {sign}{:02}00", zone.abs())
    }

    #[test]
    fn dates_use_the_clock_of_who_wrote_the_commit() {
        // 2026-03-02 01:30 UTC is still 22:30 of the 1st in São Paulo.
        let day = |raw| parse_raw_date(raw).and_then(|(d, h)| Some((date_of(d)?, h)));
        assert_eq!(day("1772415000 +0000"), Some((date(2026, 3, 2), 1)));
        assert_eq!(day("1772415000 -0300"), Some((date(2026, 3, 1), 22)));
        assert_eq!(day("1772415000 +0530"), Some((date(2026, 3, 2), 7)));
        for bad in [
            "",
            "0 +0000",
            "-5 +0000",
            "abc +0000",
            "1772415000",
            "1 0300",
        ] {
            assert_eq!(parse_raw_date(bad), None, "{bad:?}");
        }
        assert_eq!(parse_raw_date("99999999999999 +0000"), None);
    }

    #[test]
    fn joins_the_signatures_of_the_same_person() {
        let when = at(date(2026, 5, 5), 10, -3);
        let log = log(&[
            ("Ana Silva", "ana@acme.dev", &when),
            ("Silva, Ana", "ana.silva@corp.example", &when),
            ("ana", "ANA@acme.dev", &when),
            ("Ana Silva", "ana@acme.dev", &when),
            ("Bruno", "77+bruno@users.noreply.github.com", &when),
            ("Bruno Reis", "bruno@users.noreply.github.com", &when),
            // A one-word name joins nobody by itself.
            ("Bruno", "outro@acme.dev", &when),
        ]);
        let names: Vec<(&str, u32)> = log
            .authors
            .iter()
            .map(|a| (a.name.as_str(), a.commits))
            .collect();
        assert_eq!(names, [("Ana Silva", 4), ("Bruno", 2), ("Bruno", 1)]);
        assert_eq!(
            log.authors[0].signatures,
            [
                "Ana Silva <ana@acme.dev>",
                "Silva, Ana <ana.silva@corp.example>",
                "ana <ANA@acme.dev>"
            ]
        );
    }

    #[test]
    fn shared_emails_do_not_join_people() {
        let when = at(date(2026, 5, 5), 10, 0);
        let log = log(&[
            ("Ana Silva", "root@localhost", &when),
            ("Bruno Reis", "root@localhost", &when),
            ("Robô", "noreply@servico.dev", &when),
            ("Outro", "noreply@servico.dev", &when),
            ("Sem Email", "", &when),
            ("Também Sem", "", &when),
        ]);
        assert_eq!(log.authors.len(), 6);
    }

    #[test]
    fn sums_up_only_the_period_with_both_ends() {
        let log = log(&[
            ("Ana Silva", "a@x.dev", &at(date(2026, 3, 31), 23, -3)),
            ("Ana Silva", "a@x.dev", &at(date(2026, 1, 1), 0, -3)),
            ("Bruno Reis", "b@x.dev", &at(date(2026, 2, 10), 9, 0)),
            ("Bruno Reis", "b@x.dev", &at(date(2025, 12, 31), 9, 0)),
            ("Ana Silva", "a@x.dev", &at(date(2026, 5, 16), 9, 0)),
        ]);
        assert_eq!(log.span(), Some((date(2025, 12, 31), date(2026, 5, 16))));
        let s = log.summary(date(2026, 1, 1), date(2026, 5, 15));
        assert_eq!((s.total, s.bucket), (3, Bucket::Month));
        assert_eq!(
            s.buckets,
            (1..=5).map(|m| date(2026, m, 1)).collect::<Vec<_>>()
        );
        assert_eq!(s.series.len(), 2);
        assert_eq!(s.series[0].counts, [1, 0, 1, 0, 0]);
        assert_eq!(s.series[1].counts, [0, 1, 0, 0, 0]);
        assert_eq!((s.hours[0], s.hours[9], s.hours[23]), (1, 1, 1));
        // Thursday Jan 1, Tuesday Feb 10, Tuesday Mar 31.
        assert_eq!(s.weekdays, [0, 0, 2, 0, 1, 0, 0]);
        assert_eq!(s.others, 0);
        // The same period written backwards.
        assert_eq!(log.summary(date(2026, 5, 15), date(2026, 1, 1)), s);
    }

    #[test]
    fn short_periods_go_day_by_day() {
        let log = log(&[
            ("Ana Silva", "a@x.dev", &at(date(2026, 2, 28), 8, 0)),
            ("Ana Silva", "a@x.dev", &at(date(2026, 3, 1), 8, 0)),
        ]);
        let s = log.summary(date(2026, 2, 27), date(2026, 3, 2));
        assert_eq!(s.bucket, Bucket::Day);
        assert_eq!(s.series[0].counts, [0, 1, 1, 0]);
        assert_eq!(
            log.summary(date(2026, 3, 1), date(2026, 3, 31)).bucket,
            Bucket::Day
        );
        let one = log.summary(date(2026, 3, 1), date(2026, 3, 1));
        assert_eq!((one.total, one.buckets.len()), (1, 1));
        let none = log.summary(date(2020, 1, 1), date(2020, 1, 5));
        assert_eq!((none.total, none.series.len()), (0, 0));
        assert!(!log.has_commits(date(2020, 1, 1), date(2020, 1, 5)));
        assert!(log.has_commits(date(2026, 3, 1), date(2026, 3, 1)));
    }

    #[test]
    fn a_few_months_go_week_by_week() {
        let log = log(&[
            // Saturday, and the Sunday that opens the next week.
            ("Ana Silva", "a@x.dev", &at(date(2026, 10, 3), 8, 0)),
            ("Ana Silva", "a@x.dev", &at(date(2026, 10, 4), 8, 0)),
            ("Ana Silva", "a@x.dev", &at(date(2026, 12, 30), 8, 0)),
        ]);
        // From a Thursday to a Wednesday.
        let s = log.summary(date(2026, 10, 1), date(2026, 12, 30));
        assert_eq!(s.bucket, Bucket::Week);
        assert_eq!(s.buckets[..2], [date(2026, 9, 27), date(2026, 10, 4)]);
        assert_eq!(s.buckets.last(), Some(&date(2026, 12, 27)));
        let counts = &s.series[0].counts;
        assert_eq!((counts.len(), counts[0], counts[1]), (14, 1, 1));
        assert_eq!(counts.last(), Some(&1));
        assert_eq!(counts.iter().sum::<u32>(), 3);
        let longer = log.summary(date(2026, 9, 1), date(2026, 12, 30));
        assert_eq!(longer.bucket, Bucket::Month);
    }

    #[test]
    fn people_past_the_limit_are_summed_up_and_colors_stay() {
        let old = date(2025, 1, 10);
        let new = date(2026, 6, 10);
        let mut lines = Vec::new();
        // Person 0 has the most commits in the history and person 9 the fewest.
        for person in 0..10 {
            for _ in 0..(20 - person) {
                lines.push((person, at(old, 9, 0)));
            }
        }
        // In June only the last two show up.
        lines.push((9, at(new, 9, 0)));
        lines.push((9, at(new, 9, 0)));
        lines.push((1, at(new, 9, 0)));
        let names: Vec<(String, String)> = (0..10)
            .map(|p| (format!("Pessoa {p}"), format!("p{p}@x.dev")))
            .collect();
        let rows: Vec<(&str, &str, &str)> = lines
            .iter()
            .map(|(p, when)| (names[*p].0.as_str(), names[*p].1.as_str(), when.as_str()))
            .collect();
        let log = log(&rows);

        let s = log.summary(old, old);
        assert_eq!(s.series.len(), MAX_SERIES + 1);
        assert_eq!(s.others, 2);
        let last = s.series.last().unwrap();
        assert_eq!((last.author, last.color), (None, MAX_SERIES));
        assert_eq!(s.series.iter().map(|x| x.commits).sum::<u32>(), s.total);
        assert_eq!(
            s.series.iter().flat_map(|x| &x.counts).sum::<u32>(),
            s.total
        );

        let june = log.summary(new, new);
        let person = |i: usize| log.authors[june.series[i].author.unwrap()].name.as_str();
        assert_eq!((person(0), person(1)), ("Pessoa 9", "Pessoa 1"));
        // Person 1 keeps the color of January; person 9 takes a free one.
        let january = s
            .series
            .iter()
            .find(|x| x.author == june.series[1].author)
            .unwrap();
        assert_eq!(june.series[1].color, january.color);
        assert_ne!(june.series[0].color, june.series[1].color);
        assert!(june.series[0].color < MAX_SERIES);
    }

    // With the real git --------------------------------------------------------------------

    fn git(dir: &Path, args: &[&str], who: Option<(&str, &str, &str)>) {
        let mut cmd = git_command(dir);
        cmd.args(args);
        if let Some((name, email, when)) = who {
            cmd.envs([
                ("GIT_AUTHOR_NAME", name),
                ("GIT_AUTHOR_EMAIL", email),
                ("GIT_AUTHOR_DATE", when),
                ("GIT_COMMITTER_NAME", "Teste"),
                ("GIT_COMMITTER_EMAIL", "teste@x.dev"),
            ]);
        }
        let output = cmd.output().expect("git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn commit(dir: &Path, who: (&str, &str, &str)) {
        git(
            dir,
            &["commit", "-q", "--no-gpg-sign", "--allow-empty", "-m", "x"],
            Some(who),
        );
    }

    #[test]
    fn reads_a_real_repository_with_mailmap_and_branches() {
        let base = std::env::temp_dir().join(format!("orbit-stats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = &base.join("repo");
        let outside = &base.join("fora");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::create_dir_all(outside).unwrap();
        git(dir, &["init", "-q", "-b", "main"], None);
        let go = AtomicBool::new(false);
        // Before the first commit there is nothing to show, and no error.
        assert!(read_stats(dir, StatsScope::AllBranches, &go)
            .unwrap()
            .is_empty());
        assert!(read_stats(dir, StatsScope::CurrentBranch, &go)
            .unwrap()
            .is_empty());

        commit(
            dir,
            ("José Ávila", "jose@x.dev", "2026-03-02T22:30:00-0300"),
        );
        commit(dir, ("zé", "casa@y.dev", "2026-03-03T09:00:00-0300"));
        git(dir, &["checkout", "-q", "-b", "outra"], None);
        commit(dir, ("Bia Ramos", "bia@x.dev", "2026-03-04T10:00:00+0100"));
        git(dir, &["checkout", "-q", "main"], None);

        let all = read_stats(dir, StatsScope::AllBranches, &go).unwrap();
        assert_eq!((all.total(), all.authors.len()), (3, 3));
        let current = read_stats(dir, StatsScope::CurrentBranch, &go).unwrap();
        assert_eq!((current.total(), current.authors.len()), (2, 2));

        // The .mailmap says that both signatures are José.
        std::fs::write(
            dir.join(".mailmap"),
            "José Ávila <jose@x.dev> zé <casa@y.dev>\n",
        )
        .unwrap();
        let mapped = read_stats(dir, StatsScope::AllBranches, &go).unwrap();
        assert_eq!(mapped.authors.len(), 2);
        assert_eq!(
            (mapped.authors[0].name.as_str(), mapped.authors[0].commits),
            ("José Ávila", 2)
        );
        let s = mapped.summary(date(2026, 3, 1), date(2026, 3, 31));
        assert_eq!((s.hours[22], s.hours[9], s.hours[10]), (1, 1, 1));

        assert!(read_stats(dir, StatsScope::AllBranches, &AtomicBool::new(true)).is_err());
        assert_eq!(
            read_stats(outside, StatsScope::AllBranches, &go),
            Err(GitError::NotARepository)
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}

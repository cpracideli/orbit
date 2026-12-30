//! Names in the Notes sidebar: telling vaults with the same folder name apart and cutting a
//! name with an ellipsis only when it is wider than the room it has.

use std::path::{Path, PathBuf};

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{self, Paragraph as _};
use unicode_segmentation::UnicodeSegmentation;

const ELLIPSIS: char = '…';
/// Width of the link state icon at the end of a row of the notes tree.
pub(super) const ROW_STATE_WIDTH: f32 = 18.0;

/// What one configured vault is called: its folder name, and the parent folders that tell it
/// apart when another vault has the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct VaultLabel {
    pub name: String,
    /// Empty, or ` (parent)`.
    pub suffix: String,
}

impl VaultLabel {
    pub(super) fn full(&self) -> String {
        format!("{}{}", self.name, self.suffix)
    }
}

/// One label per vault, in the same order.
pub(super) fn vault_labels(vaults: &[PathBuf]) -> Vec<VaultLabel> {
    let parts: Vec<Vec<String>> = vaults.iter().map(|v| components(v)).collect();
    parts
        .iter()
        .enumerate()
        .map(|(index, own)| {
            let name = own
                .last()
                .cloned()
                .unwrap_or_else(|| vaults[index].display().to_string());
            let twins: Vec<&Vec<String>> = parts
                .iter()
                .filter(|other| *other != own && other.last() == own.last())
                .collect();
            let mut suffix = String::new();
            if !twins.is_empty() && own.len() > 1 {
                // The shortest run of parent folders that no twin shares.
                let depth = (2..=own.len())
                    .find(|&n| twins.iter().all(|t| tail(t, n) != tail(own, n)))
                    .unwrap_or(own.len());
                let parents = &tail(own, depth)[..depth - 1];
                suffix = format!(" ({})", parents.join("/"));
            }
            VaultLabel { name, suffix }
        })
        .collect()
}

fn components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn tail(parts: &[String], n: usize) -> &[String] {
    &parts[parts.len().saturating_sub(n)..]
}

/// Width left for the name in a row of the notes tree, `row` wide: what remains after the
/// button padding, indent, chevron, icon, the note count and the link state icon.
pub(super) fn name_room(row: f32, indent: f32, count: Option<f32>, state: bool) -> f32 {
    const PADDING: f32 = 12.0;
    const ICONS: f32 = 12.0 + 14.0;
    const GAP: f32 = 6.0;
    let count = count.map_or(0.0, |w| w + GAP);
    let state = if state { ROW_STATE_WIDTH } else { 0.0 };
    (row - PADDING - indent - ICONS - 3.0 * GAP - count - state).max(0.0)
}

/// `name` followed by `suffix`, within `room`. The suffix is kept whole while the name is cut,
/// because it is what tells two vaults apart.
pub(super) fn fit_name(
    name: &str,
    suffix: &str,
    room: f32,
    measure: impl Fn(&str) -> f32,
) -> String {
    let whole = format!("{name}{suffix}");
    if measure(&whole) <= room {
        return whole;
    }
    let graphemes: Vec<&str> = name.graphemes(true).collect();
    let cut = |keep: usize, suffix: &str| {
        let head: String = graphemes[..keep].concat();
        format!("{}{ELLIPSIS}{suffix}", head.trim_end())
    };
    // Longest head that fits.
    let (mut low, mut high) = (0, graphemes.len());
    while low < high {
        let mid = (low + high).div_ceil(2);
        if measure(&cut(mid, suffix)) <= room {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    // Too narrow even for the suffix: cut the whole label from the end instead.
    if low < 3 && !suffix.is_empty() {
        return fit_name(&whole, "", room, measure);
    }
    cut(low, suffix)
}

/// Rendered width of one line of interface text.
pub(super) fn text_width(content: &str, size: f32, font: iced::Font) -> f32 {
    Paragraph::with_text(text::Text {
        content,
        bounds: iced::Size::INFINITY,
        size: size.into(),
        line_height: text::LineHeight::default(),
        font,
        horizontal_alignment: iced::alignment::Horizontal::Left,
        vertical_alignment: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Basic,
        wrapping: text::Wrapping::None,
    })
    .min_width()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(paths: &[&str]) -> Vec<String> {
        let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        vault_labels(&paths).iter().map(VaultLabel::full).collect()
    }

    fn by_chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn unique_folder_names_stay_short() {
        assert_eq!(labels(&["/a/Notes", "/a/Work"]), ["Notes", "Work"]);
    }

    #[test]
    fn same_folder_name_shows_the_parent() {
        assert_eq!(
            labels(&["/home/work/Notes", "/home/personal/Notes", "/home/Other"]),
            ["Notes (work)", "Notes (personal)", "Other"]
        );
    }

    #[test]
    fn same_parent_name_goes_further_up() {
        assert_eq!(
            labels(&["/a/docs/Notes", "/b/docs/Notes"]),
            ["Notes (a/docs)", "Notes (b/docs)"]
        );
    }

    #[test]
    fn the_row_gives_the_name_what_the_fixed_parts_leave() {
        assert_eq!(name_room(212.0, 0.0, None, false), 156.0);
        assert_eq!(name_room(212.0, 28.0, Some(8.0), true), 96.0);
        assert_eq!(name_room(40.0, 28.0, None, true), 0.0);
    }

    #[test]
    fn a_name_that_fits_is_not_cut() {
        assert_eq!(fit_name("Roadmap", "", 7.0, by_chars), "Roadmap");
    }

    #[test]
    fn a_wide_name_ends_in_an_ellipsis() {
        assert_eq!(fit_name("Architecture", "", 8.0, by_chars), "Archite…");
    }

    #[test]
    fn the_vault_suffix_survives_the_cut() {
        assert_eq!(
            fit_name("Engineering notes", " (work)", 14.0, by_chars),
            "Engine… (work)"
        );
        assert_eq!(fit_name("Engineering", " (work)", 6.0, by_chars), "Engin…");
    }
}

//! Vertical density metrics (Settings > Appearance > Densidade).
//!
//! One place decides every density-dependent size so the terminal blocks, the explorer tree and
//! the settings lists stay consistent. Terminal cell metrics (font size, line height) are never
//! touched: density only changes the padding around blocks, so the PTY row count is stable.

use orbit_core::BlockDensity;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DensityMetrics {
    /// Block padding above its first grid row.
    pub block_pad_top: f32,
    /// Block padding below its last grid row.
    pub block_pad_bottom: f32,
    /// Extra space between two consecutive blocks (besides both paddings).
    pub block_gap: f32,
    /// Height of a file tree row in the explorer.
    pub tree_row_height: f32,
    /// Vertical padding of a settings row.
    pub settings_row_pad: u16,
}

impl DensityMetrics {
    pub const COMFORTABLE: Self = Self {
        block_pad_top: 12.0,
        block_pad_bottom: 14.0,
        block_gap: 6.0,
        tree_row_height: 28.0,
        settings_row_pad: 14,
    };
    pub const COMPACT: Self = Self {
        block_pad_top: 8.0,
        block_pad_bottom: 10.0,
        block_gap: 4.0,
        tree_row_height: 24.0,
        settings_row_pad: 9,
    };

    pub fn for_density(density: BlockDensity) -> Self {
        match density {
            BlockDensity::Comfortable => Self::COMFORTABLE,
            BlockDensity::Compact => Self::COMPACT,
        }
    }

    /// Distance between the last row of a block and the first row of the next one.
    pub fn block_gap_px(self) -> f32 {
        self.block_pad_bottom + self.block_gap + self.block_pad_top
    }
}

impl Default for DensityMetrics {
    fn default() -> Self {
        Self::COMFORTABLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comfortable_keeps_current_metrics() {
        let m = DensityMetrics::for_density(BlockDensity::Comfortable);
        assert_eq!((m.block_pad_top, m.block_pad_bottom), (12.0, 14.0));
        assert_eq!(m.block_gap_px(), 32.0);
        assert_eq!(m.tree_row_height, 28.0);
        assert_eq!(m.settings_row_pad, 14);
    }

    #[test]
    fn compact_is_strictly_denser() {
        let c = DensityMetrics::for_density(BlockDensity::Compact);
        let r = DensityMetrics::COMFORTABLE;
        assert_eq!((c.block_pad_top, c.block_pad_bottom), (8.0, 10.0));
        assert_eq!(c.tree_row_height, 24.0);
        assert!(c.block_gap_px() < r.block_gap_px());
        assert!(c.settings_row_pad < r.settings_row_pad);
    }
}

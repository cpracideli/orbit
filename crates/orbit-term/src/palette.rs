use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

/// Default Orbit Dark terminal background (`#0d1015` — calm deep slate).
pub const DEFAULT_BG: Rgb = Rgb {
    r: 13,
    g: 16,
    b: 21,
};

/// Default Orbit Dark terminal foreground (`#e6edf3`).
pub const DEFAULT_FG: Rgb = Rgb {
    r: 230,
    g: 237,
    b: 243,
};

/// Default Orbit Dark cursor color (`#4c9aff` — Orbit cobalt blue).
pub const DEFAULT_CURSOR: Rgb = Rgb {
    r: 76,
    g: 154,
    b: 255,
};

/// Default Orbit Dark selection highlight RGB (`#233856`).
pub const SELECTION_BG: Rgb = Rgb {
    r: 35,
    g: 56,
    b: 86,
};

/// 16-color ANSI palette tailored for Orbit Dark (high contrast for shells, vim, htop, claude CLI).
const ANSI_16: [Rgb; 16] = [
    // Normal 0..8
    Rgb {
        r: 30,
        g: 36,
        b: 46,
    }, // Black (#1e242e)
    Rgb {
        r: 248,
        g: 81,
        b: 73,
    }, // Red (#f85149)
    Rgb {
        r: 63,
        g: 185,
        b: 80,
    }, // Green (#3fb950)
    Rgb {
        r: 210,
        g: 153,
        b: 34,
    }, // Yellow (#d29922)
    Rgb {
        r: 76,
        g: 154,
        b: 255,
    }, // Blue (#4c9aff)
    Rgb {
        r: 163,
        g: 113,
        b: 247,
    }, // Magenta (#a371f7)
    Rgb {
        r: 57,
        g: 197,
        b: 207,
    }, // Cyan (#39c5cf)
    Rgb {
        r: 201,
        g: 209,
        b: 217,
    }, // White (#c9d1d9)
    // Bright 8..16
    Rgb {
        r: 104,
        g: 115,
        b: 133,
    }, // Bright Black (#687385)
    Rgb {
        r: 255,
        g: 123,
        b: 114,
    }, // Bright Red (#ff7b72)
    Rgb {
        r: 86,
        g: 211,
        b: 100,
    }, // Bright Green (#56d364)
    Rgb {
        r: 227,
        g: 179,
        b: 65,
    }, // Bright Yellow (#e3b341)
    Rgb {
        r: 121,
        g: 192,
        b: 255,
    }, // Bright Blue (#79c0ff)
    Rgb {
        r: 210,
        g: 168,
        b: 255,
    }, // Bright Magenta (#d2a8ff)
    Rgb {
        r: 86,
        g: 212,
        b: 221,
    }, // Bright Cyan (#56d4dd)
    Rgb {
        r: 240,
        g: 246,
        b: 252,
    }, // Bright White (#f0f6fc)
];

/// Default Orbit Light terminal background (`#ffffff`).
pub const LIGHT_BG: Rgb = Rgb {
    r: 255,
    g: 255,
    b: 255,
};

/// Default Orbit Light terminal foreground (`#11161d` — deep graphite ink).
pub const LIGHT_FG: Rgb = Rgb {
    r: 17,
    g: 22,
    b: 29,
};

/// Default Orbit Light cursor color (`#2563eb` — Orbit cobalt blue).
pub const LIGHT_CURSOR: Rgb = Rgb {
    r: 37,
    g: 99,
    b: 235,
};

/// Default Orbit Light selection highlight RGB (`#d8e6fd`).
pub const LIGHT_SELECTION_BG: Rgb = Rgb {
    r: 216,
    g: 230,
    b: 253,
};

/// 16-color ANSI palette tailored for Orbit Light (high legibility on white background).
const LIGHT_ANSI_16: [Rgb; 16] = [
    // Normal 0..8
    Rgb {
        r: 36,
        g: 41,
        b: 47,
    }, // Black (#24292f)
    Rgb {
        r: 207,
        g: 34,
        b: 46,
    }, // Red (#cf222e)
    Rgb {
        r: 26,
        g: 127,
        b: 55,
    }, // Green (#1a7f37)
    Rgb {
        r: 154,
        g: 103,
        b: 0,
    }, // Yellow (#9a6700)
    Rgb {
        r: 37,
        g: 99,
        b: 235,
    }, // Blue (#2563eb)
    Rgb {
        r: 130,
        g: 80,
        b: 223,
    }, // Magenta (#8250df)
    Rgb {
        r: 14,
        g: 116,
        b: 144,
    }, // Cyan (#0e7490)
    Rgb {
        r: 110,
        g: 119,
        b: 129,
    }, // White (#6e7781)
    // Bright 8..16
    Rgb {
        r: 87,
        g: 96,
        b: 106,
    }, // Bright Black (#57606a)
    Rgb {
        r: 164,
        g: 14,
        b: 38,
    }, // Bright Red (#a40e26)
    Rgb {
        r: 17,
        g: 99,
        b: 41,
    }, // Bright Green (#116329)
    Rgb {
        r: 125,
        g: 78,
        b: 0,
    }, // Bright Yellow (#7d4e00)
    Rgb {
        r: 59,
        g: 130,
        b: 246,
    }, // Bright Blue (#3b82f6)
    Rgb {
        r: 164,
        g: 117,
        b: 249,
    }, // Bright Magenta (#a475f9)
    Rgb {
        r: 27,
        g: 124,
        b: 131,
    }, // Bright Cyan (#1b7c83)
    Rgb {
        r: 140,
        g: 149,
        b: 159,
    }, // Bright White (#8c959f)
];

/// Complete terminal color palette supporting both Orbit Dark and Orbit Light themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalPalette {
    pub default_bg: Rgb,
    pub default_fg: Rgb,
    pub default_cursor: Rgb,
    pub selection_bg: Rgb,
    pub ansi_16: [Rgb; 16],
}

impl TerminalPalette {
    pub const fn dark() -> Self {
        Self {
            default_bg: DEFAULT_BG,
            default_fg: DEFAULT_FG,
            default_cursor: DEFAULT_CURSOR,
            selection_bg: SELECTION_BG,
            ansi_16: ANSI_16,
        }
    }

    pub const fn light() -> Self {
        Self {
            default_bg: LIGHT_BG,
            default_fg: LIGHT_FG,
            default_cursor: LIGHT_CURSOR,
            selection_bg: LIGHT_SELECTION_BG,
            ansi_16: LIGHT_ANSI_16,
        }
    }

    /// Build a terminal palette directly from a resolved custom/built-in Orbit TOML theme.
    pub fn from_resolved_theme(theme: &orbit_core::ResolvedTheme) -> Self {
        let to_rgb = |c: orbit_core::HexColor| Rgb {
            r: c.r,
            g: c.g,
            b: c.b,
        };
        let mut ansi_16 = [Rgb { r: 0, g: 0, b: 0 }; 16];
        for (dst, &src) in ansi_16.iter_mut().zip(theme.ansi_16.iter()) {
            *dst = to_rgb(src);
        }
        Self {
            default_bg: to_rgb(theme.terminal_bg),
            default_fg: to_rgb(theme.terminal_fg),
            default_cursor: to_rgb(theme.terminal_cursor),
            selection_bg: to_rgb(theme.terminal_selection_bg),
            ansi_16,
        }
    }

    pub fn indexed(&self, index: u8) -> Rgb {
        match index {
            0..=15 => self.ansi_16[index as usize],
            16..=231 => {
                let n = index - 16;
                let r = CUBE_LEVELS[(n / 36) as usize];
                let g = CUBE_LEVELS[((n % 36) / 6) as usize];
                let b = CUBE_LEVELS[(n % 6) as usize];
                Rgb { r, g, b }
            }
            232..=255 => {
                let v = 8 + 10 * (index - 232);
                Rgb { r: v, g: v, b: v }
            }
        }
    }

    pub fn named(&self, named: NamedColor) -> Rgb {
        match named {
            NamedColor::Black => self.ansi_16[0],
            NamedColor::Red => self.ansi_16[1],
            NamedColor::Green => self.ansi_16[2],
            NamedColor::Yellow => self.ansi_16[3],
            NamedColor::Blue => self.ansi_16[4],
            NamedColor::Magenta => self.ansi_16[5],
            NamedColor::Cyan => self.ansi_16[6],
            NamedColor::White => self.ansi_16[7],
            NamedColor::BrightBlack => self.ansi_16[8],
            NamedColor::BrightRed => self.ansi_16[9],
            NamedColor::BrightGreen => self.ansi_16[10],
            NamedColor::BrightYellow => self.ansi_16[11],
            NamedColor::BrightBlue => self.ansi_16[12],
            NamedColor::BrightMagenta => self.ansi_16[13],
            NamedColor::BrightCyan => self.ansi_16[14],
            NamedColor::BrightWhite => self.ansi_16[15],
            NamedColor::Foreground => self.default_fg,
            NamedColor::Background => self.default_bg,
            NamedColor::Cursor => self.default_cursor,
            NamedColor::DimBlack => dim_rgb(self.ansi_16[0]),
            NamedColor::DimRed => dim_rgb(self.ansi_16[1]),
            NamedColor::DimGreen => dim_rgb(self.ansi_16[2]),
            NamedColor::DimYellow => dim_rgb(self.ansi_16[3]),
            NamedColor::DimBlue => dim_rgb(self.ansi_16[4]),
            NamedColor::DimMagenta => dim_rgb(self.ansi_16[5]),
            NamedColor::DimCyan => dim_rgb(self.ansi_16[6]),
            NamedColor::DimWhite => dim_rgb(self.ansi_16[7]),
            NamedColor::BrightForeground => self.ansi_16[15],
            NamedColor::DimForeground => dim_rgb(self.default_fg),
        }
    }

    pub fn resolve_color(&self, color: Color, overrides: &Colors) -> Rgb {
        match color {
            Color::Spec(rgb) => rgb,
            Color::Indexed(idx) => overrides[idx as usize].unwrap_or_else(|| self.indexed(idx)),
            Color::Named(named) => overrides[named].unwrap_or_else(|| self.named(named)),
        }
    }

    pub fn resolve_index(&self, index: usize, overrides: &Colors) -> Rgb {
        if index < alacritty_terminal::term::color::COUNT {
            if let Some(rgb) = overrides[index] {
                return rgb;
            }
        }

        match index {
            0..=255 => self.indexed(index as u8),
            x if x == NamedColor::Foreground as usize => self.default_fg,
            x if x == NamedColor::Background as usize => self.default_bg,
            x if x == NamedColor::Cursor as usize => self.default_cursor,
            x if x == NamedColor::BrightForeground as usize => self.ansi_16[15],
            x if x == NamedColor::DimForeground as usize => dim_rgb(self.default_fg),
            _ => self.default_fg,
        }
    }

    pub fn resolve_cell_colors(
        &self,
        fg: Color,
        bg: Color,
        flags: Flags,
        overrides: &Colors,
    ) -> (Rgb, Rgb) {
        let mut resolved_fg = self.resolve_color(fg, overrides);
        let mut resolved_bg = self.resolve_color(bg, overrides);

        if flags.contains(Flags::DIM) {
            resolved_fg = dim_rgb(resolved_fg);
        }

        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut resolved_fg, &mut resolved_bg);
        }

        if flags.contains(Flags::HIDDEN) {
            resolved_fg = resolved_bg;
        }

        (resolved_fg, resolved_bg)
    }
}

const CUBE_LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];

#[inline]
fn dim_rgb(rgb: Rgb) -> Rgb {
    Rgb {
        r: ((u16::from(rgb.r) * 2) / 3) as u8,
        g: ((u16::from(rgb.g) * 2) / 3) as u8,
        b: ((u16::from(rgb.b) * 2) / 3) as u8,
    }
}

/// Resolve an xterm 256-color index (`0..=255`) using Orbit's palette.
pub fn palette_indexed(index: u8) -> Rgb {
    match index {
        0..=15 => ANSI_16[index as usize],
        16..=231 => {
            let n = index - 16;
            let r = CUBE_LEVELS[(n / 36) as usize];
            let g = CUBE_LEVELS[((n % 36) / 6) as usize];
            let b = CUBE_LEVELS[(n % 6) as usize];
            Rgb { r, g, b }
        }
        232..=255 => {
            let v = 8 + 10 * (index - 232);
            Rgb { r: v, g: v, b: v }
        }
    }
}

/// Resolve a named ANSI color using Orbit's palette.
pub fn palette_named(named: NamedColor) -> Rgb {
    match named {
        NamedColor::Black => ANSI_16[0],
        NamedColor::Red => ANSI_16[1],
        NamedColor::Green => ANSI_16[2],
        NamedColor::Yellow => ANSI_16[3],
        NamedColor::Blue => ANSI_16[4],
        NamedColor::Magenta => ANSI_16[5],
        NamedColor::Cyan => ANSI_16[6],
        NamedColor::White => ANSI_16[7],
        NamedColor::BrightBlack => ANSI_16[8],
        NamedColor::BrightRed => ANSI_16[9],
        NamedColor::BrightGreen => ANSI_16[10],
        NamedColor::BrightYellow => ANSI_16[11],
        NamedColor::BrightBlue => ANSI_16[12],
        NamedColor::BrightMagenta => ANSI_16[13],
        NamedColor::BrightCyan => ANSI_16[14],
        NamedColor::BrightWhite => ANSI_16[15],
        NamedColor::Foreground => DEFAULT_FG,
        NamedColor::Background => DEFAULT_BG,
        NamedColor::Cursor => DEFAULT_CURSOR,
        NamedColor::DimBlack => dim_rgb(ANSI_16[0]),
        NamedColor::DimRed => dim_rgb(ANSI_16[1]),
        NamedColor::DimGreen => dim_rgb(ANSI_16[2]),
        NamedColor::DimYellow => dim_rgb(ANSI_16[3]),
        NamedColor::DimBlue => dim_rgb(ANSI_16[4]),
        NamedColor::DimMagenta => dim_rgb(ANSI_16[5]),
        NamedColor::DimCyan => dim_rgb(ANSI_16[6]),
        NamedColor::DimWhite => dim_rgb(ANSI_16[7]),
        NamedColor::BrightForeground => ANSI_16[15],
        NamedColor::DimForeground => dim_rgb(DEFAULT_FG),
    }
}

/// Resolve any `alacritty_terminal` color against runtime OSC palette overrides.
pub fn resolve_color(color: Color, overrides: &Colors) -> Rgb {
    match color {
        Color::Spec(rgb) => rgb,
        Color::Indexed(idx) => overrides[idx as usize].unwrap_or_else(|| palette_indexed(idx)),
        Color::Named(named) => overrides[named].unwrap_or_else(|| palette_named(named)),
    }
}

/// Resolve an index from `Event::ColorRequest(index, _)` (0..269).
pub fn resolve_index(index: usize, overrides: &Colors) -> Rgb {
    if index < alacritty_terminal::term::color::COUNT {
        if let Some(rgb) = overrides[index] {
            return rgb;
        }
    }

    match index {
        0..=255 => palette_indexed(index as u8),
        x if x == NamedColor::Foreground as usize => DEFAULT_FG,
        x if x == NamedColor::Background as usize => DEFAULT_BG,
        x if x == NamedColor::Cursor as usize => DEFAULT_CURSOR,
        x if x == NamedColor::BrightForeground as usize => ANSI_16[15],
        x if x == NamedColor::DimForeground as usize => dim_rgb(DEFAULT_FG),
        _ => DEFAULT_FG,
    }
}

/// Resolve final foreground and background RGB values for a terminal cell,
/// accounting for `DIM`, `INVERSE`, and `HIDDEN` flags.
pub fn resolve_cell_colors(fg: Color, bg: Color, flags: Flags, overrides: &Colors) -> (Rgb, Rgb) {
    let mut resolved_fg = resolve_color(fg, overrides);
    let mut resolved_bg = resolve_color(bg, overrides);

    if flags.contains(Flags::DIM) {
        resolved_fg = dim_rgb(resolved_fg);
    }

    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut resolved_fg, &mut resolved_bg);
    }

    if flags.contains(Flags::HIDDEN) {
        resolved_fg = resolved_bg;
    }

    (resolved_fg, resolved_bg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_truecolor_and_256_cube_and_grayscale() {
        let overrides = Colors::default();

        let tc = Rgb {
            r: 12,
            g: 34,
            b: 56,
        };
        assert_eq!(resolve_color(Color::Spec(tc), &overrides), tc);

        // Index 16 is (0, 0, 0), index 21 is (0, 0, 255), index 196 is (255, 0, 0)
        assert_eq!(
            resolve_color(Color::Indexed(16), &overrides),
            Rgb { r: 0, g: 0, b: 0 }
        );
        assert_eq!(
            resolve_color(Color::Indexed(21), &overrides),
            Rgb { r: 0, g: 0, b: 255 }
        );
        assert_eq!(
            resolve_color(Color::Indexed(196), &overrides),
            Rgb { r: 255, g: 0, b: 0 }
        );

        // Grayscale ramp: 232 -> 8, 255 -> 238
        assert_eq!(
            resolve_color(Color::Indexed(232), &overrides),
            Rgb { r: 8, g: 8, b: 8 }
        );
        assert_eq!(
            resolve_color(Color::Indexed(255), &overrides),
            Rgb {
                r: 238,
                g: 238,
                b: 238
            }
        );
    }

    #[test]
    fn inverse_and_hidden_flags_transform_cell_colors() {
        let overrides = Colors::default();
        let (fg, bg) = resolve_cell_colors(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::INVERSE,
            &overrides,
        );
        assert_eq!(fg, DEFAULT_BG);
        assert_eq!(bg, DEFAULT_FG);

        let (h_fg, h_bg) = resolve_cell_colors(
            Color::Named(NamedColor::Red),
            Color::Named(NamedColor::Background),
            Flags::HIDDEN,
            &overrides,
        );
        assert_eq!(h_fg, h_bg);
        assert_eq!(h_bg, DEFAULT_BG);
    }

    #[test]
    fn light_and_dark_palettes_resolve_distinct_high_contrast_defaults() {
        let overrides = Colors::default();
        let dark = TerminalPalette::dark();
        let light = TerminalPalette::light();

        assert_eq!(
            dark.resolve_color(Color::Named(NamedColor::Background), &overrides),
            DEFAULT_BG
        );
        assert_eq!(
            light.resolve_color(Color::Named(NamedColor::Background), &overrides),
            LIGHT_BG
        );
        assert_eq!(
            light.resolve_color(Color::Named(NamedColor::Foreground), &overrides),
            LIGHT_FG
        );
        assert_ne!(dark.default_bg, light.default_bg);
        assert_ne!(dark.default_fg, light.default_fg);
    }

    #[test]
    fn builds_terminal_palette_from_resolved_custom_theme() {
        let catalog = orbit_core::ThemeCatalog::builtins_only();
        let orbit_dark = catalog.find("orbit-dark").unwrap();
        assert_eq!(
            TerminalPalette::from_resolved_theme(orbit_dark),
            TerminalPalette::dark()
        );

        let orbit_light = catalog.find("orbit-light").unwrap();
        assert_eq!(
            TerminalPalette::from_resolved_theme(orbit_light),
            TerminalPalette::light()
        );

        let nordic = catalog.find("nordic-frost").unwrap();
        let nordic_pal = TerminalPalette::from_resolved_theme(nordic);
        assert_eq!(
            nordic_pal.default_bg,
            Rgb {
                r: 36,
                g: 41,
                b: 51
            }
        );
        assert_eq!(
            nordic_pal.ansi_16[6],
            Rgb {
                r: 136,
                g: 192,
                b: 208
            }
        );
        assert_ne!(nordic_pal, TerminalPalette::dark());
    }
}

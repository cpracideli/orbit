use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

/// Default Orbit Dark terminal background (`#0e1117`).
pub const DEFAULT_BG: Rgb = Rgb {
    r: 14,
    g: 17,
    b: 23,
};

/// Default Orbit Dark terminal foreground (`#e6edf3`).
pub const DEFAULT_FG: Rgb = Rgb {
    r: 230,
    g: 237,
    b: 243,
};

/// Default Orbit Dark cursor color (`#4c9aff`).
pub const DEFAULT_CURSOR: Rgb = Rgb {
    r: 76,
    g: 154,
    b: 255,
};

/// Default Orbit Dark selection highlight RGB (`#264f78`).
pub const SELECTION_BG: Rgb = Rgb {
    r: 38,
    g: 79,
    b: 120,
};

/// 16-color ANSI palette tailored for Orbit Dark (high contrast for shells, vim, htop, claude CLI).
const ANSI_16: [Rgb; 16] = [
    // Normal 0..8
    Rgb {
        r: 33,
        g: 38,
        b: 45,
    }, // Black (#21262d)
    Rgb {
        r: 255,
        g: 123,
        b: 114,
    }, // Red (#ff7b72)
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
        r: 88,
        g: 166,
        b: 255,
    }, // Blue (#58a6ff)
    Rgb {
        r: 188,
        g: 140,
        b: 255,
    }, // Magenta (#bc8cff)
    Rgb {
        r: 57,
        g: 197,
        b: 207,
    }, // Cyan (#39c5cf)
    Rgb {
        r: 177,
        g: 186,
        b: 196,
    }, // White (#b1bac4)
    // Bright 8..16
    Rgb {
        r: 110,
        g: 118,
        b: 129,
    }, // Bright Black (#6e7681)
    Rgb {
        r: 255,
        g: 161,
        b: 152,
    }, // Bright Red (#ffa198)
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
}

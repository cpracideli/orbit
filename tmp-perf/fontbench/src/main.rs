use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Weight};
use std::time::Instant;

fn shape(fs: &mut FontSystem, s: &str, bold: bool) -> (f64, usize, String) {
    let t = Instant::now();
    let mut b = Buffer::new(fs, Metrics::new(14.0, 19.0));
    b.set_size(fs, Some(f32::INFINITY), Some(19.0));
    let mut a = Attrs::new().family(Family::Name("JetBrains Mono"));
    if bold { a = a.weight(Weight::BOLD); }
    b.set_text(fs, s, a, Shaping::Advanced);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let g = b.layout_runs().flat_map(|r| r.glyphs.iter().map(|g| (g.font_id, g.glyph_id)).collect::<Vec<_>>()).next();
    let (id, name) = match g {
        Some((f, id)) => (id as usize, fs.db().face(f).map(|f| f.families[0].0.clone()).unwrap_or_default()),
        None => (0, String::new()),
    };
    (ms, id, name)
}

fn main() {
    let t = Instant::now();
    let mut fs = FontSystem::new();
    println!("FontSystem::new {:.1} ms, faces {}", t.elapsed().as_secs_f64() * 1000.0, fs.db().len());
    for f in ["Regular", "Bold", "Italic", "BoldItalic"] {
        let p = format!("{}/../../assets/fonts/JetBrainsMono-{f}.ttf", env!("CARGO_MANIFEST_DIR"));
        fs.db_mut().load_font_data(std::fs::read(p).unwrap());
    }
    let chars = [
        ("ascii A", "A"), ("cedilha", "ç"), ("caixa", "─"), ("bloco", "█"), ("braille", "⠋"), ("seta", "→"),
        ("spin ✻", "✻"), ("spin ✽", "✽"), ("spin ✶", "✶"), ("spin ✢", "✢"), ("spin ✳", "✳"), ("bullet ⏺", "⏺"), ("⎿", "⎿"), ("⏵", "⏵"), ("❯", "❯"),
        ("check ✔", "✔"), ("emoji 🚀", "🚀"), ("emoji ✅", "✅"),
        ("nf pasta", "\u{f07b}"), ("nf powerline", "\u{e0b0}"), ("nf git", "\u{e725}"), ("nf win", "\u{e70f}"), ("nf md", "\u{f0a0a}"), ("CJK", "漢"),
    ];
    for bold in [false, true] {
        for (n, c) in chars {
            let (cold, id, font) = shape(&mut fs, c, bold);
            let mut w: Vec<f64> = (0..15).map(|_| shape(&mut fs, c, bold).0).collect();
            w.sort_by(|a, b| a.total_cmp(b));
            println!("bold={bold} {n:<14} primeira {cold:>9.3} ms  repetida {:>8.3} ms  glifo {id} fonte {font}", w[7]);
        }
    }
}

use iced_graphics::cache::Group;
use iced_graphics::cache::Cached;
use iced_graphics::core::renderer::{Quad, Renderer as _};
use iced_graphics::core::{alignment, text::{LineHeight, Shaping}, Color, Font, Pixels, Point, Rectangle, Size, Transformation};
use iced_graphics::damage;
use iced_graphics::geometry::{self, frame::Backend, Path, Renderer as _, Stroke, Style};
use iced_graphics::Viewport;
use iced_tiny_skia::{geometry::Frame, Geometry, Layer, Renderer};
use std::time::Instant;
const W: f32 = 1900.0; const H: f32 = 1030.0;

fn text(f: &mut Frame, s: String, x: f32, y: f32) {
    f.fill_text(geometry::Text { content: s, position: Point::new(x, y), color: Color::WHITE, size: Pixels(14.0), line_height: LineHeight::Absolute(Pixels(19.0)),
        font: Font::MONOSPACE, horizontal_alignment: alignment::Horizontal::Left, vertical_alignment: alignment::Vertical::Top, shaping: Shaping::Basic });
}
fn terminal(lines: &[String], cursor: f32) -> Geometry {
    let mut f = Frame::new(Size::new(W - 60.0, H - 70.0));
    f.fill_rectangle(Point::ORIGIN, Size::new(W - 60.0, H - 70.0), Color::from_rgb8(17, 18, 20));
    for (i, l) in lines.iter().enumerate() {
        let y = 40.0 + i as f32 * 19.0;
        for (k, w) in l.as_bytes().chunks(12).enumerate() { text(&mut f, String::from_utf8_lossy(w).into(), 40.0 + k as f32 * 12.0 * 8.4, y); }
    }
    f.fill_rectangle(Point::new(cursor, 40.0 + (lines.len() - 1) as f32 * 19.0), Size::new(8.0, 19.0), Color::WHITE);
    Geometry::load(&f.into_geometry().cache(Group::unique(), None))
}
fn icon() -> Geometry {
    let mut f = Frame::new(Size::new(16.0, 16.0));
    let s = Stroke { width: 1.4, style: Style::Solid(Color::WHITE), ..Stroke::default() };
    f.stroke(&Path::new(|b| { b.move_to(Point::new(4.4, 6.2)); b.line_to(Point::new(6.9, 8.2)); b.line_to(Point::new(4.4, 10.2)); }), s);
    f.into_geometry()
}
fn scene(r: &mut Renderer, term: &iced_tiny_skia::geometry::Cache) -> Vec<Layer> {
    r.clear();
    r.fill_quad(Quad { bounds: Rectangle::with_size(Size::new(W, H)), ..Quad::default() }, Color::BLACK);
    for i in 0..12 {
        for (x, y) in [(18.0, 50.0 + 40.0 * i as f32), (60.0 + 150.0 * i as f32, 10.0)] {
            r.with_transformation(Transformation::translate(x, y), |r| r.draw_geometry(icon()));
        }
    }
    r.with_layer(Rectangle::new(Point::new(52.0, 40.0), Size::new(W - 60.0, H - 70.0)), |r| {
        r.with_transformation(Transformation::translate(52.0, 40.0), |r| r.draw_geometry(Geometry::Cache(term.clone())))
    });
    r.layers().to_vec()
}
fn cache(g: Geometry) -> iced_tiny_skia::geometry::Cache { match g { Geometry::Cache(c) => c, _ => unreachable!() } }
fn main() {
    let mut r = Renderer::new(Font::MONOSPACE, Pixels(14.0));
    let vp = Viewport::with_physical_size(Size::new(W as u32, H as u32), 1.0);
    let mut px = tiny_skia::Pixmap::new(W as u32, H as u32).unwrap();
    let mut mask = tiny_skia::Mask::new(W as u32, H as u32).unwrap();
    let all = Rectangle::with_size(Size::new(W, H));
    let line = |i: usize| format!("linha {i} com algum texto aqui e mais um pouco para encher a tela de lado a lado {i}");
    let mut lines: Vec<String> = (0..48).map(line).collect();
    let mut frame = |name: &str, prev: &[Layer], g: Geometry| {
        let c = cache(g);
        let cur = scene(&mut r, &c);
        let t = Instant::now();
        let d = if prev.is_empty() { vec![all] } else { damage::diff(prev, &cur, |l| vec![l.bounds], Layer::damage) };
        let n = d.len();
        let d = damage::group(d, all);
        let t1 = t.elapsed();
        let area: f32 = d.iter().map(Rectangle::area).sum();
        scene(&mut r, &c);
        r.draw::<&str>(&mut px.as_mut(), &mut mask, &vp, &d, Color::BLACK, &[]);
        println!("{name:<12} {:.1} ms (dano {:.2} ms, {n} -> {} regioes, {:.0}% da janela)", t.elapsed().as_secs_f64() * 1e3, t1.as_secs_f64() * 1e3, d.len(), area / all.area() * 100.0);
        cur
    };
    let mut prev = frame("inteira", &[], terminal(&lines, 100.0));
    prev = frame("inteira 2", &[], terminal(&lines, 100.0));
    for i in 0..4 { lines.last_mut().unwrap().push('x'); prev = frame("tecla", &prev, terminal(&lines, 100.0 + i as f32 * 8.4)); }
    for i in 0..4 { lines.remove(0); lines.push(line(48 + i)); prev = frame("rolar", &prev, terminal(&lines, 100.0)); }
}

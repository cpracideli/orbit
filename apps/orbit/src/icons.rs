use std::f32::consts::FRAC_PI_2;

use iced::widget::canvas::{self, path, Canvas, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Color, Element, Length, Point, Radians, Rectangle, Renderer, Size, Theme, Vector};

/// Vector icon catalog rendered natively via Iced canvas (zero emojis, zero external deps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Terminal,
    Agent,
    Folder,
    Plus,
    Close,
    Command,
    Settings,
    ChevronLeft,
    ChevronRight,
    Copy,
    Refresh,
    Sun,
    Moon,
    Interrupt,
    Clear,
    Blocks,
    Alert,
    File,
    Save,
    Search,
    ChevronUp,
    ChevronDown,
    FolderOpen,
    FileCode,
    FileMarkdown,
    FileConfig,
    FilePlus,
    FolderPlus,
    Edit,
    Trash,
    Sidebar,
    Link,
    ExternalLink,
    Globe,
    Import,
    Export,
    Image,
    FolderTree,
    FileText,
    GitFork,
    GitBranch,
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    Smartphone,
    OrbitLogo,
}

#[cfg(test)]
pub const ALL_ICONS: &[Icon] = &[
    Icon::Terminal,
    Icon::Agent,
    Icon::Folder,
    Icon::Plus,
    Icon::Close,
    Icon::Command,
    Icon::Settings,
    Icon::ChevronLeft,
    Icon::ChevronRight,
    Icon::Copy,
    Icon::Refresh,
    Icon::Sun,
    Icon::Moon,
    Icon::Interrupt,
    Icon::Clear,
    Icon::Blocks,
    Icon::Alert,
    Icon::File,
    Icon::Save,
    Icon::Search,
    Icon::ChevronUp,
    Icon::ChevronDown,
    Icon::FolderOpen,
    Icon::FileCode,
    Icon::FileMarkdown,
    Icon::FileConfig,
    Icon::FilePlus,
    Icon::FolderPlus,
    Icon::Edit,
    Icon::Trash,
    Icon::Sidebar,
    Icon::Link,
    Icon::ExternalLink,
    Icon::Globe,
    Icon::Import,
    Icon::Export,
    Icon::Image,
    Icon::FolderTree,
    Icon::FileText,
    Icon::GitFork,
    Icon::GitBranch,
    Icon::WindowMinimize,
    Icon::WindowMaximize,
    Icon::WindowRestore,
    Icon::Smartphone,
    Icon::OrbitLogo,
];

/// Render a crisp monochrome vector icon sized on a 16x16 design grid.
pub fn icon<'a, Message: 'a>(kind: Icon, size: f32, color: Color) -> Element<'a, Message> {
    Canvas::new(IconCanvas { kind, color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

/// Render the two-tone Orbit vector mark (tilted orbital ring, luminous core, satellite).
///
/// Kept for brand hero surfaces (about/splash); the welcome screen uses the thinner [`brand_ring`].
#[allow(dead_code)]
pub fn orbit_mark<'a, Message: 'a>(
    size: f32,
    ring_color: Color,
    core_color: Color,
    satellite_color: Color,
) -> Element<'a, Message> {
    Canvas::new(OrbitMarkCanvas {
        ring_color,
        core_color,
        satellite_color,
    })
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .into()
}

/// Minimal brand ring for the welcome screen: a thin stroked circle with a satellite dot
/// on the upper-right edge (DESIGN-MINIMAL.md §4.3).
pub fn brand_ring<'a, Message: 'a>(size: f32, color: Color) -> Element<'a, Message> {
    Canvas::new(BrandRingCanvas { color })
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .into()
}

struct BrandRingCanvas {
    color: Color,
}

impl<Message> canvas::Program<Message> for BrandRingCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let radius = side * 0.36;
        let stroke = Stroke::default()
            .with_color(self.color)
            .with_width(1.5)
            .with_line_cap(LineCap::Round);
        frame.stroke(&Path::circle(center, radius), stroke);

        // Satellite dot sits just outside the ring, like the title-bar brand mark.
        let angle = -0.72_f32;
        let dot_radius = radius * 1.3;
        let dot = Point::new(
            center.x + dot_radius * angle.cos(),
            center.y + dot_radius * angle.sin(),
        );
        frame.fill(&Path::circle(dot, (side * 0.06).max(2.0)), self.color);
        vec![frame.into_geometry()]
    }
}

struct IconCanvas {
    kind: Icon,
    color: Color,
}

impl<Message> canvas::Program<Message> for IconCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let ox = (bounds.width - side) * 0.5;
        let oy = (bounds.height - side) * 0.5;
        let scale = side / 16.0;
        let stroke_w = (1.5 * scale).clamp(1.15, 2.2);

        let stroke = Stroke::default()
            .with_color(self.color)
            .with_width(stroke_w)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);

        let p = |x: f32, y: f32| Point::new(ox + x * scale, oy + y * scale);
        let sz = |w: f32, h: f32| Size::new(w * scale, h * scale);

        match self.kind {
            Icon::Terminal => {
                // Rounded prompt frame + chevron `>` + cursor bar `_`
                let frame_path =
                    Path::rounded_rectangle(p(1.5, 2.5), sz(13.0, 11.0), (2.2 * scale).into());
                frame.stroke(&frame_path, stroke);

                let chevron = Path::new(|b| {
                    b.move_to(p(4.4, 6.2));
                    b.line_to(p(6.9, 8.2));
                    b.line_to(p(4.4, 10.2));
                    b.move_to(p(8.4, 10.2));
                    b.line_to(p(11.6, 10.2));
                });
                frame.stroke(&chevron, stroke);
            }
            Icon::Agent => {
                // Clean 4-point geometric spark + orbital dot
                let spark = Path::new(|b| {
                    b.move_to(p(7.5, 2.0));
                    b.quadratic_curve_to(p(7.5, 7.5), p(13.0, 7.5));
                    b.quadratic_curve_to(p(7.5, 7.5), p(7.5, 13.0));
                    b.quadratic_curve_to(p(7.5, 7.5), p(2.0, 7.5));
                    b.quadratic_curve_to(p(7.5, 7.5), p(7.5, 2.0));
                    b.close();
                });
                frame.stroke(&spark, stroke);
                frame.fill(&Path::circle(p(12.8, 12.6), 1.35 * scale), self.color);
            }
            Icon::Folder => {
                let folder = Path::new(|b| {
                    b.move_to(p(2.0, 4.4));
                    b.line_to(p(6.1, 4.4));
                    b.line_to(p(7.5, 6.0));
                    b.line_to(p(13.8, 6.0));
                    b.line_to(p(13.8, 12.6));
                    b.line_to(p(2.0, 12.6));
                    b.close();
                });
                frame.stroke(&folder, stroke);
            }
            Icon::Plus => {
                let plus = Path::new(|b| {
                    b.move_to(p(8.0, 3.2));
                    b.line_to(p(8.0, 12.8));
                    b.move_to(p(3.2, 8.0));
                    b.line_to(p(12.8, 8.0));
                });
                frame.stroke(&plus, stroke);
            }
            Icon::Close => {
                let x_path = Path::new(|b| {
                    b.move_to(p(4.2, 4.2));
                    b.line_to(p(11.8, 11.8));
                    b.move_to(p(11.8, 4.2));
                    b.line_to(p(4.2, 11.8));
                });
                frame.stroke(&x_path, stroke);
            }
            Icon::Command => {
                // Crisp search / command palette lens
                frame.stroke(&Path::circle(p(7.1, 7.1), 4.3 * scale), stroke);
                let handle = Path::new(|b| {
                    b.move_to(p(10.3, 10.3));
                    b.line_to(p(13.6, 13.6));
                });
                frame.stroke(&handle, stroke);
            }
            Icon::Settings => {
                // Minimalist 3-row sliders (cleaner and sharper than gear teeth at 13-15px)
                let lines = Path::new(|b| {
                    b.move_to(p(2.4, 4.2));
                    b.line_to(p(13.6, 4.2));
                    b.move_to(p(2.4, 8.0));
                    b.line_to(p(13.6, 8.0));
                    b.move_to(p(2.4, 11.8));
                    b.line_to(p(13.6, 11.8));
                });
                frame.stroke(&lines, stroke);
                frame.fill(&Path::circle(p(5.6, 4.2), 1.65 * scale), self.color);
                frame.fill(&Path::circle(p(10.6, 8.0), 1.65 * scale), self.color);
                frame.fill(&Path::circle(p(6.8, 11.8), 1.65 * scale), self.color);
            }
            Icon::ChevronLeft => {
                let ch = Path::new(|b| {
                    b.move_to(p(10.0, 3.6));
                    b.line_to(p(5.6, 8.0));
                    b.line_to(p(10.0, 12.4));
                });
                frame.stroke(&ch, stroke);
            }
            Icon::ChevronRight => {
                let ch = Path::new(|b| {
                    b.move_to(p(6.0, 3.6));
                    b.line_to(p(10.4, 8.0));
                    b.line_to(p(6.0, 12.4));
                });
                frame.stroke(&ch, stroke);
            }
            Icon::Copy => {
                let front =
                    Path::rounded_rectangle(p(5.5, 5.5), sz(8.0, 8.5), (1.6 * scale).into());
                frame.stroke(&front, stroke);
                let back = Path::new(|b| {
                    b.move_to(p(3.8, 10.5));
                    b.line_to(p(3.0, 10.5));
                    b.line_to(p(3.0, 2.5));
                    b.line_to(p(10.5, 2.5));
                    b.line_to(p(10.5, 3.8));
                });
                frame.stroke(&back, stroke);
            }
            Icon::Refresh => {
                let arc = Path::new(|b| {
                    b.arc(path::Arc {
                        center: p(8.0, 8.0),
                        radius: 4.8 * scale,
                        start_angle: Radians(-FRAC_PI_2 + 0.45),
                        end_angle: Radians(std::f32::consts::TAU - FRAC_PI_2 - 0.15),
                    });
                });
                frame.stroke(&arc, stroke);
                let head = Path::new(|b| {
                    b.move_to(p(9.9, 2.4));
                    b.line_to(p(12.3, 4.4));
                    b.line_to(p(9.5, 5.5));
                });
                frame.stroke(&head, stroke);
            }
            Icon::Sun => {
                frame.stroke(&Path::circle(p(8.0, 8.0), 2.8 * scale), stroke);
                let rays = Path::new(|b| {
                    b.move_to(p(8.0, 1.8));
                    b.line_to(p(8.0, 3.3));
                    b.move_to(p(8.0, 12.7));
                    b.line_to(p(8.0, 14.2));
                    b.move_to(p(1.8, 8.0));
                    b.line_to(p(3.3, 8.0));
                    b.move_to(p(12.7, 8.0));
                    b.line_to(p(14.2, 8.0));
                    b.move_to(p(3.6, 3.6));
                    b.line_to(p(4.7, 4.7));
                    b.move_to(p(11.3, 11.3));
                    b.line_to(p(12.4, 12.4));
                    b.move_to(p(12.4, 3.6));
                    b.line_to(p(11.3, 4.7));
                    b.move_to(p(4.7, 11.3));
                    b.line_to(p(3.6, 12.4));
                });
                frame.stroke(&rays, stroke);
            }
            Icon::Moon => {
                let moon = Path::new(|b| {
                    b.move_to(p(12.8, 9.8));
                    b.quadratic_curve_to(p(7.2, 10.4), p(6.6, 3.0));
                    b.quadratic_curve_to(p(2.2, 5.2), p(3.0, 9.8));
                    b.quadratic_curve_to(p(4.2, 13.8), p(9.2, 13.4));
                    b.quadratic_curve_to(p(11.6, 13.0), p(12.8, 9.8));
                    b.close();
                });
                frame.stroke(&moon, stroke);
            }
            Icon::Interrupt => {
                // Stop square inside ring
                frame.stroke(&Path::circle(p(8.0, 8.0), 5.6 * scale), stroke);
                let stop = Path::rounded_rectangle(p(5.8, 5.8), sz(4.4, 4.4), (0.8 * scale).into());
                frame.fill(&stop, self.color);
            }
            Icon::Clear => {
                // Three staggered erase lines
                let lines = Path::new(|b| {
                    b.move_to(p(3.0, 4.4));
                    b.line_to(p(13.0, 4.4));
                    b.move_to(p(4.6, 8.0));
                    b.line_to(p(13.0, 8.0));
                    b.move_to(p(6.4, 11.6));
                    b.line_to(p(13.0, 11.6));
                });
                frame.stroke(&lines, stroke);
            }
            Icon::Blocks => {
                let top = Path::rounded_rectangle(p(2.4, 2.4), sz(11.2, 4.4), (1.3 * scale).into());
                let bot = Path::rounded_rectangle(p(2.4, 9.2), sz(11.2, 4.4), (1.3 * scale).into());
                frame.stroke(&top, stroke);
                frame.stroke(&bot, stroke);
            }
            Icon::Alert => {
                let tri = Path::new(|b| {
                    b.move_to(p(8.0, 2.4));
                    b.line_to(p(13.8, 13.0));
                    b.line_to(p(2.2, 13.0));
                    b.close();
                });
                frame.stroke(&tri, stroke);
                let stem = Path::new(|b| {
                    b.move_to(p(8.0, 6.2));
                    b.line_to(p(8.0, 9.2));
                });
                frame.stroke(&stem, stroke);
                frame.fill(&Path::circle(p(8.0, 11.2), 0.9 * scale), self.color);
            }
            Icon::File => {
                // Clean document outline with folded corner and two text lines
                let doc = Path::new(|b| {
                    b.move_to(p(3.4, 2.0));
                    b.line_to(p(9.6, 2.0));
                    b.line_to(p(12.8, 5.2));
                    b.line_to(p(12.8, 14.0));
                    b.line_to(p(3.4, 14.0));
                    b.close();
                    b.move_to(p(9.4, 2.0));
                    b.line_to(p(9.4, 5.4));
                    b.line_to(p(12.8, 5.4));
                });
                frame.stroke(&doc, stroke);
                let lines = Path::new(|b| {
                    b.move_to(p(5.4, 8.4));
                    b.line_to(p(10.6, 8.4));
                    b.move_to(p(5.4, 11.2));
                    b.line_to(p(9.2, 11.2));
                });
                frame.stroke(&lines, stroke);
            }
            Icon::Save => {
                // Minimalist floppy/diskette glyph
                let body = Path::new(|b| {
                    b.move_to(p(2.6, 2.4));
                    b.line_to(p(11.0, 2.4));
                    b.line_to(p(13.4, 4.8));
                    b.line_to(p(13.4, 13.6));
                    b.line_to(p(2.6, 13.6));
                    b.close();
                });
                frame.stroke(&body, stroke);
                let inner = Path::new(|b| {
                    b.move_to(p(5.0, 2.4));
                    b.line_to(p(5.0, 6.0));
                    b.line_to(p(10.4, 6.0));
                    b.line_to(p(10.4, 2.4));
                    b.move_to(p(4.8, 13.6));
                    b.line_to(p(4.8, 9.2));
                    b.line_to(p(11.2, 9.2));
                    b.line_to(p(11.2, 13.6));
                });
                frame.stroke(&inner, stroke);
            }
            Icon::Search => {
                frame.stroke(&Path::circle(p(7.1, 7.1), 4.3 * scale), stroke);
                let handle = Path::new(|b| {
                    b.move_to(p(10.3, 10.3));
                    b.line_to(p(13.6, 13.6));
                });
                frame.stroke(&handle, stroke);
            }
            Icon::ChevronUp => {
                let ch = Path::new(|b| {
                    b.move_to(p(3.6, 10.0));
                    b.line_to(p(8.0, 5.6));
                    b.line_to(p(12.4, 10.0));
                });
                frame.stroke(&ch, stroke);
            }
            Icon::ChevronDown => {
                let ch = Path::new(|b| {
                    b.move_to(p(3.6, 6.0));
                    b.line_to(p(8.0, 10.4));
                    b.line_to(p(12.4, 6.0));
                });
                frame.stroke(&ch, stroke);
            }
            Icon::FolderOpen => {
                let back = Path::new(|b| {
                    b.move_to(p(2.0, 12.6));
                    b.line_to(p(2.0, 4.4));
                    b.line_to(p(6.1, 4.4));
                    b.line_to(p(7.5, 6.0));
                    b.line_to(p(13.0, 6.0));
                    b.line_to(p(13.0, 7.6));
                });
                frame.stroke(&back, stroke);
                let front = Path::new(|b| {
                    b.move_to(p(2.0, 12.6));
                    b.line_to(p(3.8, 7.8));
                    b.line_to(p(14.4, 7.8));
                    b.line_to(p(12.6, 12.6));
                    b.close();
                });
                frame.stroke(&front, stroke);
            }
            Icon::FileCode => {
                let doc = Path::new(|b| {
                    b.move_to(p(3.4, 2.0));
                    b.line_to(p(9.6, 2.0));
                    b.line_to(p(12.8, 5.2));
                    b.line_to(p(12.8, 14.0));
                    b.line_to(p(3.4, 14.0));
                    b.close();
                });
                frame.stroke(&doc, stroke);
                let code = Path::new(|b| {
                    b.move_to(p(6.6, 7.6));
                    b.line_to(p(4.9, 9.5));
                    b.line_to(p(6.6, 11.4));
                    b.move_to(p(9.4, 7.6));
                    b.line_to(p(11.1, 9.5));
                    b.line_to(p(9.4, 11.4));
                });
                frame.stroke(&code, stroke);
            }
            Icon::FileMarkdown => {
                let doc = Path::new(|b| {
                    b.move_to(p(3.4, 2.0));
                    b.line_to(p(9.6, 2.0));
                    b.line_to(p(12.8, 5.2));
                    b.line_to(p(12.8, 14.0));
                    b.line_to(p(3.4, 14.0));
                    b.close();
                });
                frame.stroke(&doc, stroke);
                let m = Path::new(|b| {
                    b.move_to(p(5.2, 11.6));
                    b.line_to(p(5.2, 7.6));
                    b.line_to(p(8.0, 10.2));
                    b.line_to(p(10.8, 7.6));
                    b.line_to(p(10.8, 11.6));
                });
                frame.stroke(&m, stroke);
            }
            Icon::FileConfig => {
                let doc = Path::new(|b| {
                    b.move_to(p(3.4, 2.0));
                    b.line_to(p(9.6, 2.0));
                    b.line_to(p(12.8, 5.2));
                    b.line_to(p(12.8, 14.0));
                    b.line_to(p(3.4, 14.0));
                    b.close();
                });
                frame.stroke(&doc, stroke);
                frame.stroke(&Path::circle(p(8.1, 9.6), 2.0 * scale), stroke);
            }
            Icon::FilePlus => {
                let doc = Path::new(|b| {
                    b.move_to(p(3.4, 2.0));
                    b.line_to(p(9.4, 2.0));
                    b.line_to(p(12.6, 5.2));
                    b.line_to(p(12.6, 14.0));
                    b.line_to(p(3.4, 14.0));
                    b.close();
                });
                frame.stroke(&doc, stroke);
                let plus = Path::new(|b| {
                    b.move_to(p(8.0, 7.4));
                    b.line_to(p(8.0, 11.8));
                    b.move_to(p(5.8, 9.6));
                    b.line_to(p(10.2, 9.6));
                });
                frame.stroke(&plus, stroke);
            }
            Icon::FolderPlus => {
                let folder = Path::new(|b| {
                    b.move_to(p(2.0, 4.4));
                    b.line_to(p(6.1, 4.4));
                    b.line_to(p(7.5, 6.0));
                    b.line_to(p(13.8, 6.0));
                    b.line_to(p(13.8, 12.6));
                    b.line_to(p(2.0, 12.6));
                    b.close();
                });
                frame.stroke(&folder, stroke);
                let plus = Path::new(|b| {
                    b.move_to(p(8.0, 7.7));
                    b.line_to(p(8.0, 11.1));
                    b.move_to(p(6.3, 9.4));
                    b.line_to(p(9.7, 9.4));
                });
                frame.stroke(&plus, stroke);
            }
            Icon::Edit => {
                let pen = Path::new(|b| {
                    b.move_to(p(3.0, 13.0));
                    b.line_to(p(4.0, 9.8));
                    b.line_to(p(10.8, 3.0));
                    b.line_to(p(13.0, 5.2));
                    b.line_to(p(6.2, 12.0));
                    b.close();
                });
                frame.stroke(&pen, stroke);
            }
            Icon::Trash => {
                let lid = Path::new(|b| {
                    b.move_to(p(2.8, 4.4));
                    b.line_to(p(13.2, 4.4));
                    b.move_to(p(6.0, 4.4));
                    b.line_to(p(6.0, 2.8));
                    b.line_to(p(10.0, 2.8));
                    b.line_to(p(10.0, 4.4));
                });
                frame.stroke(&lid, stroke);
                let bin = Path::new(|b| {
                    b.move_to(p(4.2, 4.4));
                    b.line_to(p(4.8, 13.2));
                    b.line_to(p(11.2, 13.2));
                    b.line_to(p(11.8, 4.4));
                    b.move_to(p(6.8, 7.0));
                    b.line_to(p(6.8, 10.8));
                    b.move_to(p(9.2, 7.0));
                    b.line_to(p(9.2, 10.8));
                });
                frame.stroke(&bin, stroke);
            }
            Icon::Sidebar => {
                let frame_path =
                    Path::rounded_rectangle(p(2.0, 2.6), sz(12.0, 10.8), (2.0 * scale).into());
                frame.stroke(&frame_path, stroke);
                let divider = Path::new(|b| {
                    b.move_to(p(6.0, 2.6));
                    b.line_to(p(6.0, 13.4));
                });
                frame.stroke(&divider, stroke);
            }
            Icon::Link => {
                let left = Path::new(|b| {
                    b.move_to(p(6.8, 10.2));
                    b.line_to(p(4.8, 12.2));
                    b.line_to(p(3.2, 10.6));
                    b.line_to(p(5.2, 8.6));
                });
                let right = Path::new(|b| {
                    b.move_to(p(9.2, 5.8));
                    b.line_to(p(11.2, 3.8));
                    b.line_to(p(12.8, 5.4));
                    b.line_to(p(10.8, 7.4));
                });
                let bridge = Path::new(|b| {
                    b.move_to(p(6.2, 9.8));
                    b.line_to(p(9.8, 6.2));
                });
                frame.stroke(&left, stroke);
                frame.stroke(&right, stroke);
                frame.stroke(&bridge, stroke);
            }
            Icon::ExternalLink => {
                let box_path = Path::new(|b| {
                    b.move_to(p(9.0, 3.0));
                    b.line_to(p(3.0, 3.0));
                    b.line_to(p(3.0, 13.0));
                    b.line_to(p(13.0, 13.0));
                    b.line_to(p(13.0, 7.0));
                });
                let arrow = Path::new(|b| {
                    b.move_to(p(7.5, 8.5));
                    b.line_to(p(13.0, 3.0));
                    b.move_to(p(9.5, 3.0));
                    b.line_to(p(13.0, 3.0));
                    b.line_to(p(13.0, 6.5));
                });
                frame.stroke(&box_path, stroke);
                frame.stroke(&arrow, stroke);
            }
            Icon::Globe => {
                let circle = Path::circle(p(8.0, 8.0), 5.6 * scale);
                let meridian = Path::new(|b| {
                    b.ellipse(path::arc::Elliptical {
                        center: p(8.0, 8.0),
                        radii: Vector::new(2.5 * scale, 5.6 * scale),
                        rotation: Radians(0.0),
                        start_angle: Radians(0.0),
                        end_angle: Radians(std::f32::consts::TAU),
                    });
                });
                let equator = Path::new(|b| {
                    b.move_to(p(2.6, 8.0));
                    b.line_to(p(13.4, 8.0));
                });
                frame.stroke(&circle, stroke);
                frame.stroke(&meridian, stroke);
                frame.stroke(&equator, stroke);
            }
            Icon::Import => {
                // Arrow pointing down into tray
                let tray = Path::new(|b| {
                    b.move_to(p(2.5, 10.2));
                    b.line_to(p(2.5, 13.0));
                    b.line_to(p(13.5, 13.0));
                    b.line_to(p(13.5, 10.2));
                });
                let arrow = Path::new(|b| {
                    b.move_to(p(8.0, 2.5));
                    b.line_to(p(8.0, 9.8));
                    b.move_to(p(5.2, 7.2));
                    b.line_to(p(8.0, 10.0));
                    b.line_to(p(10.8, 7.2));
                });
                frame.stroke(&tray, stroke);
                frame.stroke(&arrow, stroke);
            }
            Icon::Export => {
                // Arrow pointing up out of tray
                let tray = Path::new(|b| {
                    b.move_to(p(2.5, 10.2));
                    b.line_to(p(2.5, 13.0));
                    b.line_to(p(13.5, 13.0));
                    b.line_to(p(13.5, 10.2));
                });
                let arrow = Path::new(|b| {
                    b.move_to(p(8.0, 9.8));
                    b.line_to(p(8.0, 2.5));
                    b.move_to(p(5.2, 5.2));
                    b.line_to(p(8.0, 2.4));
                    b.line_to(p(10.8, 5.2));
                });
                frame.stroke(&tray, stroke);
                frame.stroke(&arrow, stroke);
            }
            Icon::Image => {
                // Minimalist rounded photo frame + mountain ridge + sun dot
                let frame_path =
                    Path::rounded_rectangle(p(2.0, 2.5), sz(12.0, 11.0), (2.0 * scale).into());
                frame.stroke(&frame_path, stroke);

                let mountain = Path::new(|b| {
                    b.move_to(p(2.5, 11.8));
                    b.line_to(p(6.2, 8.0));
                    b.line_to(p(9.0, 10.6));
                    b.line_to(p(11.1, 8.7));
                    b.line_to(p(13.6, 11.8));
                });
                frame.stroke(&mountain, stroke);
                frame.fill(&Path::circle(p(10.6, 5.6), 1.15 * scale), self.color);
            }
            Icon::FolderTree => {
                // Lucide-style folder-tree: vertical trunk + two child folder nodes
                let trunk = Path::new(|b| {
                    b.move_to(p(2.4, 2.2));
                    b.line_to(p(2.4, 11.8));
                    b.move_to(p(2.4, 5.2));
                    b.line_to(p(6.2, 5.2));
                    b.move_to(p(2.4, 11.8));
                    b.line_to(p(6.2, 11.8));
                });
                frame.stroke(&trunk, stroke);

                let top_folder =
                    Path::rounded_rectangle(p(6.5, 2.4), sz(7.2, 4.6), (1.2 * scale).into());
                let bottom_folder =
                    Path::rounded_rectangle(p(6.5, 9.2), sz(7.2, 4.6), (1.2 * scale).into());
                frame.stroke(&top_folder, stroke);
                frame.stroke(&bottom_folder, stroke);
            }
            Icon::FileText => {
                // Lucide-style file-text: page outline with folded corner and text lines
                let page = Path::new(|b| {
                    b.move_to(p(3.2, 2.0));
                    b.line_to(p(9.6, 2.0));
                    b.line_to(p(12.8, 5.2));
                    b.line_to(p(12.8, 14.0));
                    b.line_to(p(3.2, 14.0));
                    b.close();
                    b.move_to(p(9.6, 2.0));
                    b.line_to(p(9.6, 5.2));
                    b.line_to(p(12.8, 5.2));
                });
                frame.stroke(&page, stroke);

                let lines = Path::new(|b| {
                    b.move_to(p(5.4, 8.2));
                    b.line_to(p(10.6, 8.2));
                    b.move_to(p(5.4, 11.0));
                    b.line_to(p(10.6, 11.0));
                });
                frame.stroke(&lines, stroke);
            }
            Icon::GitFork => {
                // Lucide-style git-fork: two top nodes merging into one bottom node
                let r = 1.75 * scale;
                frame.stroke(&Path::circle(p(4.4, 3.8), r), stroke);
                frame.stroke(&Path::circle(p(11.6, 3.8), r), stroke);
                frame.stroke(&Path::circle(p(8.0, 12.2), r), stroke);

                let stems = Path::new(|b| {
                    b.move_to(p(4.4, 5.6));
                    b.quadratic_curve_to(p(4.4, 8.4), p(8.0, 8.4));
                    b.move_to(p(11.6, 5.6));
                    b.quadratic_curve_to(p(11.6, 8.4), p(8.0, 8.4));
                    b.move_to(p(8.0, 8.4));
                    b.line_to(p(8.0, 10.4));
                });
                frame.stroke(&stems, stroke);
            }
            Icon::GitBranch => {
                // Lucide-style git-branch: left trunk + curved branch to upper-right node
                let r = 1.75 * scale;
                frame.stroke(&Path::circle(p(4.4, 3.6), r), stroke);
                frame.stroke(&Path::circle(p(4.4, 12.4), r), stroke);
                frame.stroke(&Path::circle(p(11.8, 5.0), r), stroke);

                let lines = Path::new(|b| {
                    b.move_to(p(4.4, 5.4));
                    b.line_to(p(4.4, 10.6));
                    b.move_to(p(11.8, 6.8));
                    b.quadratic_curve_to(p(11.8, 11.0), p(6.2, 11.8));
                });
                frame.stroke(&lines, stroke);
            }
            Icon::Smartphone => {
                let body =
                    Path::rounded_rectangle(p(4.2, 1.6), sz(7.6, 12.8), (1.8 * scale).into());
                let home = Path::new(|b| {
                    b.move_to(p(7.0, 11.8));
                    b.line_to(p(9.0, 11.8));
                });
                frame.stroke(&body, stroke);
                frame.stroke(&home, stroke);
            }
            Icon::OrbitLogo => {
                // Minimal brand mark: stroked orbit ring + satellite dot (24px grid scaled to 16)
                let k = 16.0 / 24.0;
                frame.stroke(
                    &Path::circle(p(12.0 * k, 12.0 * k), 6.5 * k * scale),
                    stroke.with_width((2.0 * k * scale * 1.1).max(1.4)),
                );
                frame.fill(
                    &Path::circle(p(19.2 * k, 6.2 * k), 1.8 * k * scale),
                    self.color,
                );
            }
            Icon::WindowMinimize => {
                // Lucide `minus`
                let line = Path::new(|b| {
                    b.move_to(p(3.5, 8.0));
                    b.line_to(p(12.5, 8.0));
                });
                frame.stroke(&line, stroke);
            }
            Icon::WindowMaximize => {
                // Lucide `square`
                let square =
                    Path::rounded_rectangle(p(3.0, 3.0), sz(10.0, 10.0), (1.6 * scale).into());
                frame.stroke(&square, stroke);
            }
            Icon::WindowRestore => {
                // Lucide `copy`-like restore: front square + offset back corner
                let front =
                    Path::rounded_rectangle(p(3.0, 5.5), sz(7.5, 7.5), (1.4 * scale).into());
                frame.stroke(&front, stroke);
                let back = Path::new(|b| {
                    b.move_to(p(5.5, 3.6));
                    b.line_to(p(5.5, 3.0));
                    b.line_to(p(13.0, 3.0));
                    b.line_to(p(13.0, 10.5));
                    b.line_to(p(12.4, 10.5));
                });
                frame.stroke(&back, stroke);
            }
        }

        vec![frame.into_geometry()]
    }
}

#[allow(dead_code)]
struct OrbitMarkCanvas {
    ring_color: Color,
    core_color: Color,
    satellite_color: Color,
}

impl<Message> canvas::Program<Message> for OrbitMarkCanvas {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let stroke_w = (side * 0.085).clamp(1.4, 3.4);

        let ring_stroke = Stroke::default()
            .with_color(self.ring_color)
            .with_width(stroke_w)
            .with_line_cap(LineCap::Round);

        // Soft indigo halo
        frame.fill(
            &Path::circle(center, side * 0.42),
            Color::from_rgba(
                self.ring_color.r,
                self.ring_color.g,
                self.ring_color.b,
                0.14,
            ),
        );

        // Tilted orbital ellipse
        let rotation = -28.0_f32.to_radians();
        let ellipse = Path::new(|b| {
            b.ellipse(path::arc::Elliptical {
                center,
                radii: Vector::new(side * 0.41, side * 0.18),
                rotation: Radians(rotation),
                start_angle: Radians(0.0),
                end_angle: Radians(std::f32::consts::TAU),
            });
        });
        frame.stroke(&ellipse, ring_stroke);

        // Central luminous core
        frame.fill(&Path::circle(center, side * 0.165), self.core_color);

        // Orbital satellite on upper-right edge of the tilted ellipse
        let sat_angle = -0.22_f32;
        let ex = side * 0.41 * sat_angle.cos();
        let ey = side * 0.18 * sat_angle.sin();
        let sat_x = center.x + ex * rotation.cos() - ey * rotation.sin();
        let sat_y = center.y + ex * rotation.sin() + ey * rotation.cos();
        frame.fill(
            &Path::circle(Point::new(sat_x, sat_y), side * 0.085),
            self.satellite_color,
        );

        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_catalog_covers_all_ui_variants_without_duplicates() {
        assert_eq!(ALL_ICONS.len(), 46);
        for (i, a) in ALL_ICONS.iter().enumerate() {
            for (j, b) in ALL_ICONS.iter().enumerate() {
                if i != j {
                    assert_ne!(a, b);
                }
            }
        }
    }
}

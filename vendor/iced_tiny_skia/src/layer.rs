use crate::core::renderer::Quad;
use crate::core::{
    self, Background, Color, Point, Rectangle, Svg, Transformation,
};
use crate::graphics::damage;
use crate::graphics::layer;
use crate::graphics::text::{Editor, Paragraph, Text};
use crate::graphics::{self, Image};
use crate::{engine, Primitive};

use std::rc::Rc;

pub type Stack = layer::Stack<Layer>;

#[derive(Debug, Clone)]
pub struct Layer {
    pub bounds: Rectangle,
    pub quads: Vec<(Quad, Background)>,
    pub primitives: Vec<Item<Primitive>>,
    pub text: Vec<Item<Text>>,
    pub images: Vec<Image>,
}

impl Layer {
    pub fn draw_quad(
        &mut self,
        mut quad: Quad,
        background: Background,
        transformation: Transformation,
    ) {
        quad.bounds = quad.bounds * transformation;
        self.quads.push((quad, background));
    }

    pub fn draw_paragraph(
        &mut self,
        paragraph: &Paragraph,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        let paragraph = Text::Paragraph {
            paragraph: paragraph.downgrade(),
            position,
            color,
            clip_bounds,
            transformation,
        };

        self.text.push(Item::Live(paragraph));
    }

    pub fn draw_editor(
        &mut self,
        editor: &Editor,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        let editor = Text::Editor {
            editor: editor.downgrade(),
            position,
            color,
            clip_bounds,
            transformation,
        };

        self.text.push(Item::Live(editor));
    }

    pub fn draw_text(
        &mut self,
        text: core::Text,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        let text = Text::Cached {
            content: text.content,
            bounds: Rectangle::new(position, text.bounds) * transformation,
            color,
            size: text.size * transformation.scale_factor(),
            line_height: text.line_height.to_absolute(text.size)
                * transformation.scale_factor(),
            font: text.font,
            horizontal_alignment: text.horizontal_alignment,
            vertical_alignment: text.vertical_alignment,
            shaping: text.shaping,
            clip_bounds: clip_bounds * transformation,
        };

        self.text.push(Item::Live(text));
    }

    pub fn draw_text_group(
        &mut self,
        text: Vec<Text>,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        self.text
            .push(Item::Group(text, clip_bounds, transformation));
    }

    pub fn draw_text_cache(
        &mut self,
        text: Rc<[Text]>,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        self.text
            .push(Item::Cached(text, clip_bounds, transformation));
    }

    pub fn draw_image(&mut self, image: Image, transformation: Transformation) {
        match image {
            Image::Raster(raster, bounds) => {
                self.draw_raster(raster, bounds, transformation);
            }
            Image::Vector(svg, bounds) => {
                self.draw_svg(svg, bounds, transformation);
            }
        }
    }

    pub fn draw_raster(
        &mut self,
        image: core::Image,
        bounds: Rectangle,
        transformation: Transformation,
    ) {
        let image = Image::Raster(image, bounds * transformation);

        self.images.push(image);
    }

    pub fn draw_svg(
        &mut self,
        svg: Svg,
        bounds: Rectangle,
        transformation: Transformation,
    ) {
        let svg = Image::Vector(svg, bounds * transformation);

        self.images.push(svg);
    }

    pub fn draw_primitive_group(
        &mut self,
        primitives: Vec<Primitive>,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        self.primitives.push(Item::Group(
            primitives,
            clip_bounds,
            transformation,
        ));
    }

    pub fn draw_primitive_cache(
        &mut self,
        primitives: Rc<[Primitive]>,
        clip_bounds: Rectangle,
        transformation: Transformation,
    ) {
        self.primitives.push(Item::Cached(
            primitives,
            clip_bounds,
            transformation,
        ));
    }

    pub fn damage(previous: &Self, current: &Self) -> Vec<Rectangle> {
        if previous.bounds != current.bounds {
            return vec![previous.bounds, current.bounds];
        }

        let mut damage = damage::list(
            &previous.quads,
            &current.quads,
            |(quad, _)| {
                // Orbit patch: the shadow goes along with its quad.
                engine::shadow_bounds(quad)
                    .map_or(quad.bounds, |shadow| quad.bounds.union(&shadow))
                    .expand(1.0)
                    .intersection(&current.bounds)
                    .into_iter()
                    .collect()
            },
            |(quad_a, background_a), (quad_b, background_b)| {
                quad_a == quad_b && background_a == background_b
            },
        );

        let text = damage::diff(
            &previous.text,
            &current.text,
            |item| {
                item.as_slice()
                    .iter()
                    .filter_map(text_bounds)
                    .map(|bounds| bounds * item.transformation())
                    .collect()
            },
            |text_a, text_b| {
                // Orbit patch: the same text in another place, as in a canvas
                // that scrolled.
                if text_a.transformation() != text_b.transformation()
                    || text_a.clip_bounds() != text_b.clip_bounds()
                {
                    return [text_a, text_b]
                        .into_iter()
                        .flat_map(|item| {
                            item.as_slice()
                                .iter()
                                .filter_map(text_bounds)
                                .map(|bounds| bounds * item.transformation())
                                .filter_map(|bounds| {
                                    bounds.intersection(&item.clip_bounds())
                                })
                        })
                        .collect();
                }

                damage::list(
                    text_a.as_slice(),
                    text_b.as_slice(),
                    |text| {
                        text_bounds(text)
                            .into_iter()
                            .map(|bounds| bounds * text_a.transformation())
                            .collect()
                    },
                    |text_a, text_b| text_a == text_b,
                )
            },
        );

        // Orbit patch: a canvas that changed only damages the shapes that are
        // different, instead of its whole area. Each key typed in the terminal
        // used to redraw all of it.
        let primitive_bounds = |item: &Item<Primitive>| -> Vec<Rectangle> {
            match item {
                Item::Live(primitive) => vec![primitive.visible_bounds()],
                Item::Group(primitives, group_bounds, transformation) => {
                    primitives
                        .as_slice()
                        .iter()
                        .map(Primitive::visible_bounds)
                        .map(|bounds| bounds * *transformation)
                        .filter_map(|bounds| bounds.intersection(group_bounds))
                        .collect()
                }
                Item::Cached(_, bounds, _) => {
                    vec![*bounds]
                }
            }
        };

        let primitives = damage::diff(
            &previous.primitives,
            &current.primitives,
            primitive_bounds,
            |item_a, item_b| {
                let same_place = item_a.clip_bounds() == item_b.clip_bounds()
                    && item_a.transformation() == item_b.transformation();

                match (item_a, item_b) {
                    (Item::Live(_), _) | (_, Item::Live(_)) => {}
                    (Item::Cached(cache_a, ..), Item::Cached(cache_b, ..))
                        if same_place && Rc::ptr_eq(cache_a, cache_b) =>
                    {
                        return vec![];
                    }
                    _ if same_place => {
                        return damage::list(
                            item_a.as_slice(),
                            item_b.as_slice(),
                            |primitive| {
                                (primitive.visible_bounds()
                                    * item_a.transformation())
                                .intersection(&item_a.clip_bounds())
                                .into_iter()
                                .collect()
                            },
                            Primitive::eq,
                        );
                    }
                    _ => {}
                }

                primitive_bounds(item_a)
                    .into_iter()
                    .chain(primitive_bounds(item_b))
                    .collect()
            },
        );

        let images = damage::list(
            &previous.images,
            &current.images,
            |image| vec![image.bounds().expand(1.0)],
            Image::eq,
        );

        damage.extend(text);
        damage.extend(primitives);
        damage.extend(images);
        damage
    }
}

/// The bounds of some text, for damage.
fn text_bounds(text: &Text) -> Option<Rectangle> {
    canvas_text_bounds(text).or_else(|| text.visible_bounds())
}

/// Orbit patch: the bounds of text drawn in a canvas; `None` for any other.
///
/// Canvas text has no size, so any change in it used to damage the whole
/// window. This is a generous estimate instead: two em per character, one em of
/// margin at the sides and half at the top and bottom.
pub(crate) fn canvas_text_bounds(text: &Text) -> Option<Rectangle> {
    let Text::Cached {
        content,
        bounds,
        size,
        line_height,
        horizontal_alignment,
        vertical_alignment,
        clip_bounds,
        ..
    } = text
    else {
        return None;
    };

    if bounds.width.is_finite()
        || bounds.height.is_finite()
        || clip_bounds.width.is_finite()
    {
        return None;
    }

    let size = f32::from(*size);
    let lines = content.split('\n').count() as f32;
    let longest = content
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or_default() as f32;

    let text = graphics::text::aligned(
        Rectangle {
            x: bounds.x,
            y: bounds.y,
            width: longest * 2.0 * size,
            height: lines * f32::from(*line_height),
        },
        *horizontal_alignment,
        *vertical_alignment,
    );

    Some(Rectangle {
        x: text.x - size,
        y: text.y - size / 2.0,
        width: text.width + size * 2.0,
        height: text.height + size,
    })
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            bounds: Rectangle::INFINITE,
            quads: Vec::new(),
            primitives: Vec::new(),
            text: Vec::new(),
            images: Vec::new(),
        }
    }
}

impl graphics::Layer for Layer {
    fn with_bounds(bounds: Rectangle) -> Self {
        Self {
            bounds,
            ..Self::default()
        }
    }

    fn flush(&mut self) {}

    fn resize(&mut self, bounds: Rectangle) {
        self.bounds = bounds;
    }

    fn reset(&mut self) {
        self.bounds = Rectangle::INFINITE;

        self.quads.clear();
        self.primitives.clear();
        self.text.clear();
        self.images.clear();
    }
}

#[derive(Debug, Clone)]
pub enum Item<T> {
    Live(T),
    Group(Vec<T>, Rectangle, Transformation),
    Cached(Rc<[T]>, Rectangle, Transformation),
}

impl<T> Item<T> {
    pub fn transformation(&self) -> Transformation {
        match self {
            Item::Live(_) => Transformation::IDENTITY,
            Item::Group(_, _, transformation)
            | Item::Cached(_, _, transformation) => *transformation,
        }
    }

    pub fn clip_bounds(&self) -> Rectangle {
        match self {
            Item::Live(_) => Rectangle::INFINITE,
            Item::Group(_, clip_bounds, _)
            | Item::Cached(_, clip_bounds, _) => *clip_bounds,
        }
    }

    pub fn as_slice(&self) -> &[T] {
        match self {
            Item::Live(item) => std::slice::from_ref(item),
            Item::Group(group, _, _) => group.as_slice(),
            Item::Cached(cache, _, _) => cache,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::alignment;
    use crate::core::text::Shaping;
    use crate::core::{Font, Pixels, Size};

    fn canvas_text(content: &str, y: f32) -> Text {
        Text::Cached {
            content: content.to_owned(),
            bounds: Rectangle::new(Point::new(10.0, y), Size::INFINITY),
            color: Color::WHITE,
            size: Pixels(14.0),
            line_height: Pixels(19.0),
            font: Font::MONOSPACE,
            horizontal_alignment: alignment::Horizontal::Left,
            vertical_alignment: alignment::Vertical::Top,
            shaping: Shaping::Basic,
            clip_bounds: Rectangle::with_size(Size::INFINITY),
        }
    }

    fn layer(texts: Vec<Text>) -> Layer {
        let canvas =
            Rectangle::new(Point::new(50.0, 40.0), Size::new(900.0, 600.0));
        let transformation = Transformation::translate(50.0, 40.0);
        let mut layer = Layer::default();
        layer.draw_text_cache(Rc::from(texts), canvas, transformation);
        layer.draw_primitive_cache(Rc::from(vec![]), canvas, transformation);
        layer
    }

    #[test]
    fn typing_in_a_canvas_damages_only_its_line() {
        let above = canvas_text("dir", 100.0);
        let before = layer(vec![above.clone(), canvas_text("ech", 300.0)]);
        let after = layer(vec![above, canvas_text("echo", 300.0)]);

        let damage = Layer::damage(&before, &after);

        assert!(!damage.is_empty());
        for region in damage {
            assert!(region.y > 320.0 && region.y + region.height < 380.0);
            assert!(region.x > 0.0 && region.width < 300.0);
        }
    }

    /// Line numbers sit in a canvas next to the editor and only move when it
    /// scrolls: the text is the same, in another place.
    #[test]
    fn a_canvas_that_scrolled_damages_its_text() {
        let layer = |scroll: f32| {
            let mut layer = Layer::default();
            layer.text.push(Item::Group(
                vec![Text::Cached {
                    content: String::from("120"),
                    bounds: Rectangle::new(
                        Point::new(40.0, 2_400.0),
                        Size::INFINITY,
                    ),
                    color: Color::WHITE,
                    size: Pixels(12.0),
                    line_height: Pixels(20.0),
                    font: Font::MONOSPACE,
                    horizontal_alignment: alignment::Horizontal::Right,
                    vertical_alignment: alignment::Vertical::Center,
                    shaping: Shaping::Basic,
                    clip_bounds: Rectangle::with_size(Size::INFINITY),
                }],
                Rectangle::new(Point::ORIGIN, Size::new(50.0, 600.0)),
                Transformation::translate(0.0, -scroll),
            ));
            layer
        };

        assert!(Layer::damage(&layer(2_000.0), &layer(2_000.0)).is_empty());
        let damage = Layer::damage(&layer(2_000.0), &layer(2_100.0));
        for y in [400.0, 300.0] {
            assert!(
                damage.iter().any(|region| region.contains(Point::new(38.0, y))),
                "{y}: {damage:?}"
            );
        }
    }
}

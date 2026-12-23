//! O mapa da Órbita: cada projeto é um planeta e os agentes dele giram em volta, na cor do
//! estado. Aqui ficam as contas de posição e o desenho; os cartões e as ações ficam em
//! `app/agent_map.rs`.
//!
//! O lugar de cada agente depende só da ordem das abas, nunca do estado: quem você achou no alto
//! à direita continua lá quando termina.

use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{alignment, mouse, Color, Font, Pixels, Point, Rectangle, Renderer, Size, Theme};
use orbit_core::{SessionId, WorkspaceId};

use crate::agent_look::AgentLook;
use crate::i18n::trf;
use crate::theme::{with_alpha, ThemeTokens};

/// Órbita em tamanho cheio: raios da elipse e inclinação (radianos, subindo para a direita).
const RX: f32 = 185.0;
const RY: f32 = 88.0;
const TILT: f32 = -0.36;
const PLANET: f32 = 37.0;
/// Espaço de cada lado da órbita para os nomes.
const LABEL: f32 = 112.0;
/// Do agente até o nome dele.
const LABEL_GAP: f32 = 15.0;
/// Distância mínima, na vertical, entre dois nomes do mesmo lado.
const LINE: f32 = 18.0;
const MARGIN: f32 = 16.0;
const MAX_SCALE: f32 = 1.1;
/// Menor que isso, os nomes passam por cima das órbitas: os projetos que sobram ficam só na lista.
const MIN_SCALE: f32 = 0.34;
/// Largura média de uma letra dos nomes, para cortar o que não cabe.
const CHAR: f32 = 6.5;
/// Raio do clique em volta de um agente.
const HIT: f32 = 14.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Moon {
    pub id: SessionId,
    pub name: String,
    pub look: AgentLook,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Planet {
    pub id: WorkspaceId,
    pub name: String,
    /// Posição na lista de projetos: a cor não muda quando outro projeto entra ou sai do mapa.
    pub hue: usize,
    pub moons: Vec<Moon>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct PlacedMoon {
    at: Point,
    /// Ângulo na elipse, para o rastro de quem trabalha.
    angle: f32,
    label_right: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct PlacedPlanet {
    center: Point,
    scale: f32,
    /// Bordas da célula, onde os nomes têm de caber.
    left: f32,
    right: f32,
    /// Na ordem de [`Planet::moons`]; os que não couberam ficam de fora.
    moons: Vec<PlacedMoon>,
}

/// Meia largura e meia altura da elipse inclinada em tamanho cheio.
fn extent() -> (f32, f32) {
    let (sin, cos) = TILT.sin_cos();
    ((RX * cos).hypot(RY * sin), (RX * sin).hypot(RY * cos))
}

fn on_orbit(center: Point, scale: f32, angle: f32) -> Point {
    let (sin, cos) = TILT.sin_cos();
    let (x, y) = (RX * angle.cos(), RY * angle.sin());
    Point::new(
        center.x + (x * cos - y * sin) * scale,
        center.y + (x * sin + y * cos) * scale,
    )
}

/// O ângulo do ponto da elipse na altura `y` (em relação ao centro, em tamanho cheio), do lado
/// pedido. É sempre a borda de fora naquela altura, então o nome ao lado não cruza a órbita.
fn angle_at(y: f32, right: bool) -> f32 {
    let (sin, cos) = TILT.sin_cos();
    // y = RX·sin·cos(a) + RY·cos·sin(a)
    let (a, b) = (RX * sin, RY * cos);
    let half = (y / a.hypot(b)).clamp(-1.0, 1.0).acos();
    let middle = b.atan2(a);
    let x = |angle: f32| on_orbit(Point::ORIGIN, 1.0, angle).x;
    let (one, two) = (middle + half, middle - half);
    if (x(one) > x(two)) == right {
        one
    } else {
        two
    }
}

/// Alturas de `count` agentes de um lado, da borda de cima para a de baixo. Um sozinho fica fora
/// do meio, para os dois lados não formarem uma linha reta com o planeta.
fn heights(count: usize, right: bool) -> Vec<f32> {
    let (_, half) = extent();
    if count == 1 {
        return vec![if right { 0.42 * half } else { -0.42 * half }];
    }
    let step = 1.6 / (count - 1) as f32;
    (0..count)
        .map(|i| (-0.8 + step * i as f32) * half)
        .collect()
}

/// Quantos agentes cabem de cada lado sem um nome encostar no outro.
fn per_side(scale: f32) -> usize {
    let (_, half) = extent();
    ((1.6 * half * scale / LINE).floor() as usize + 1).max(1)
}

fn place_moons(count: usize, center: Point, scale: f32) -> Vec<PlacedMoon> {
    let count = count.min(per_side(scale) * 2);
    // Um de cada lado, começando pela esquerda.
    let (left, right) = (count.div_ceil(2), count / 2);
    let (left, right) = (heights(left.max(1), false), heights(right.max(1), true));
    (0..count)
        .map(|i| {
            let label_right = i % 2 == 1;
            let y = if label_right {
                right[i / 2]
            } else {
                left[i / 2]
            };
            let angle = angle_at(y, label_right);
            PlacedMoon {
                at: on_orbit(center, scale, angle),
                angle,
                label_right,
            }
        })
        .collect()
}

/// A escala que `columns` colunas dão a `count` projetos.
fn scale_for(count: usize, columns: usize, size: Size) -> f32 {
    let (half_w, half_h) = extent();
    let cell = Size::new(
        size.width / columns as f32,
        size.height / count.div_ceil(columns) as f32,
    );
    ((cell.width - 2.0 * LABEL) / (2.0 * half_w))
        .min((cell.height - 2.0 * MARGIN) / (2.0 * half_h))
        .min(MAX_SCALE)
}

/// O lugar de cada projeto. Devolve menos do que recebeu quando não cabem todos.
fn place(planets: &[Planet], size: Size) -> Vec<PlacedPlanet> {
    let (half_w, _) = extent();
    let best = |count: usize| {
        (1..=count)
            .map(|columns| (columns, scale_for(count, columns, size)))
            .fold((1, f32::MIN), |a, b| if b.1 > a.1 { b } else { a })
    };
    let mut count = planets.len();
    while count > 1 && best(count).1 < MIN_SCALE {
        count -= 1;
    }
    if count == 0 {
        return Vec::new();
    }
    let (columns, scale) = best(count);
    let scale = scale.max(MIN_SCALE);
    let rows = count.div_ceil(columns);
    let cell_h = size.height / rows as f32;
    planets[..count]
        .iter()
        .enumerate()
        .map(|(i, planet)| {
            let (row, column) = (i / columns, i % columns);
            // A última linha, incompleta, divide a largura entre os que tem.
            let in_row = columns.min(count - row * columns);
            let cell_w = size.width / in_row as f32;
            let left = column as f32 * cell_w;
            // Numa coluna só, os projetos vão e voltam, como na folga houver lugar.
            let spare = (cell_w - 2.0 * (half_w * scale + LABEL)).max(0.0);
            let shift = match (in_row, count) {
                (_, 1) => 0.0,
                (1, _) if row % 2 == 0 => spare * 0.3,
                (1, _) => -spare * 0.3,
                _ => 0.0,
            };
            let center = Point::new(left + cell_w / 2.0 + shift, (row as f32 + 0.5) * cell_h);
            PlacedPlanet {
                center,
                scale,
                left,
                right: left + cell_w,
                moons: place_moons(planet.moons.len(), center, scale),
            }
        })
        .collect()
}

/// Largura para o nome do projeto, centrado na altura `y`: sem passar por cima da órbita nem de um
/// agente que esteja ao lado.
fn name_width(spot: &PlacedPlanet, y: f32) -> f32 {
    let (half_w, _) = extent();
    let half = spot
        .moons
        .iter()
        .filter(|moon| (moon.at.y - y).abs() < LINE)
        .map(|moon| (moon.at.x - spot.center.x).abs() - HIT)
        .fold(half_w * spot.scale * 0.65, f32::min);
    2.0 * half
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    let part = |a: f32, b: f32| a + (b - a) * t;
    Color::from_rgba(
        part(a.r, b.r),
        part(a.g, b.g),
        part(a.b, b.b),
        part(a.a, b.a),
    )
}

/// Cor de um projeto. Verde, amarelo e vermelho ficam de fora: aqui eles são estado.
pub fn planet_color(hue: usize, tokens: &ThemeTokens) -> Color {
    let (dark, light) = match hue % 6 {
        0 => return tokens.accent,
        1 => (0x37B5C8, 0x16879A),
        2 => (0xE08B55, 0xB8622B),
        3 => (0xBE7BDB, 0x8F47B0),
        4 => (0x5E9CE8, 0x2F6FC0),
        _ => (0xD9709F, 0xB0406F),
    };
    let hex: u32 = if tokens.is_light { light } else { dark };
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Corta com reticências o que passa de `width`.
fn fit(name: &str, width: f32) -> String {
    let max = ((width / CHAR).floor().max(0.0) as usize).max(4);
    if name.chars().count() <= max {
        return name.to_string();
    }
    let cut: String = name.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hit {
    Agent(SessionId),
    Project(WorkspaceId),
}

#[derive(Debug, Default)]
pub struct MapState {
    hover: Option<SessionId>,
    pressed: Option<Hit>,
}

pub struct MapCanvas<Message> {
    pub planets: Vec<Planet>,
    /// Agente sob o mouse, aqui ou no cartão dele.
    pub hover: Option<SessionId>,
    /// Projeto escolhido: os outros ficam apagados.
    pub only: Option<WorkspaceId>,
    /// Meio segundo aceso, meio apagado: o halo de quem espera você.
    pub pulse: bool,
    pub tokens: ThemeTokens,
    pub font: Font,
    pub strong_font: Font,
    pub on_hover: fn(Option<SessionId>) -> Message,
    pub on_agent: fn(SessionId) -> Message,
    pub on_project: fn(WorkspaceId) -> Message,
}

impl<Message> MapCanvas<Message> {
    fn hit(&self, size: Size, at: Point) -> Option<Hit> {
        let placed = place(&self.planets, size);
        let near = |p: Point, radius: f32| (p.x - at.x).hypot(p.y - at.y) <= radius;
        // Os agentes primeiro: eles ficam por cima. Entre dois, o mais perto.
        let agent = self
            .planets
            .iter()
            .zip(&placed)
            .flat_map(|(planet, spot)| planet.moons.iter().zip(&spot.moons))
            .filter(|(_, spot)| near(spot.at, HIT))
            .min_by(|(_, a), (_, b)| {
                let far = |p: Point| (p.x - at.x).hypot(p.y - at.y);
                far(a.at).total_cmp(&far(b.at))
            })
            .map(|(moon, _)| Hit::Agent(moon.id));
        agent.or_else(|| {
            self.planets
                .iter()
                .zip(&placed)
                .find(|(_, spot)| near(spot.center, PLANET * spot.scale + 4.0))
                .map(|(planet, _)| Hit::Project(planet.id))
        })
    }

    fn text(
        &self,
        frame: &mut Frame,
        content: String,
        position: Point,
        color: Color,
        strong: bool,
        align: alignment::Horizontal,
    ) {
        frame.fill_text(canvas::Text {
            content,
            position,
            color,
            size: Pixels(if strong { 13.0 } else { 12.0 }),
            font: if strong { self.strong_font } else { self.font },
            horizontal_alignment: align,
            vertical_alignment: alignment::Vertical::Center,
            ..canvas::Text::default()
        });
    }

    fn draw_planet(&self, frame: &mut Frame, planet: &Planet, spot: &PlacedPlanet) {
        let t = &self.tokens;
        let chosen = self.only == Some(planet.id);
        let dim = if self.only.is_some() && !chosen {
            0.28
        } else {
            1.0
        };
        let fade = |color: Color| with_alpha(color, color.a * dim);
        let color = planet_color(planet.hue, t);

        let ring = Path::new(|b| {
            const STEPS: usize = 96;
            for i in 0..=STEPS {
                let angle = std::f32::consts::TAU * i as f32 / STEPS as f32;
                let at = on_orbit(spot.center, spot.scale, angle);
                if i == 0 {
                    b.move_to(at);
                } else {
                    b.line_to(at);
                }
            }
        });
        frame.stroke(
            &ring,
            Stroke::default()
                .with_width(1.5)
                .with_color(fade(with_alpha(color, 0.45))),
        );

        // O iced não tem degradê radial: círculos um dentro do outro, cada vez mais claros e
        // puxados para a luz, dão o volume.
        let radius = PLANET * spot.scale;
        let (shade, lit) = if t.is_light {
            (
                mix(color, Color::BLACK, 0.08),
                mix(color, Color::WHITE, 0.45),
            )
        } else {
            (mix(color, t.bg_root, 0.5), color)
        };
        const LAYERS: usize = 14;
        for i in 0..LAYERS {
            let k = i as f32 / (LAYERS - 1) as f32;
            let away = radius * 0.3 * k;
            frame.fill(
                &Path::circle(
                    Point::new(spot.center.x - away, spot.center.y - away),
                    radius * (1.0 - 0.82 * k),
                ),
                // Apagado, mistura com o fundo: transparentes, os círculos somariam.
                mix(t.bg_root, mix(shade, lit, k), dim),
            );
        }
        if chosen {
            frame.stroke(
                &Path::circle(spot.center, radius + 5.0),
                Stroke::default().with_width(2.0).with_color(color),
            );
        }

        let under = spot.center.y + radius + 14.0;
        self.text(
            frame,
            fit(&planet.name, name_width(spot, under)),
            Point::new(spot.center.x, under),
            fade(t.text_primary),
            true,
            alignment::Horizontal::Center,
        );
        let hidden = planet.moons.len() - spot.moons.len();
        if hidden > 0 {
            self.text(
                frame,
                format!("+{hidden}"),
                Point::new(spot.center.x, spot.center.y + radius + 30.0),
                fade(t.text_muted),
                false,
                alignment::Horizontal::Center,
            );
        }

        for (moon, place) in planet.moons.iter().zip(&spot.moons) {
            self.draw_moon(frame, moon, place, spot, dim);
        }
    }

    fn draw_moon(
        &self,
        frame: &mut Frame,
        moon: &Moon,
        place: &PlacedMoon,
        spot: &PlacedPlanet,
        dim: f32,
    ) {
        let t = &self.tokens;
        let fade = |color: Color| with_alpha(color, color.a * dim);
        let color = moon.look.color(t);
        let hovered = self.hover == Some(moon.id);

        if moon.look == AgentLook::Running {
            // Rastro atrás de quem trabalha: dá o movimento sem animar o mapa inteiro.
            const PARTS: usize = 10;
            const ARC: f32 = 0.75;
            for i in 0..PARTS {
                let from = place.angle - ARC * (1.0 - i as f32 / PARTS as f32);
                let to = from + ARC / PARTS as f32;
                frame.stroke(
                    &Path::line(
                        on_orbit(spot.center, spot.scale, from),
                        on_orbit(spot.center, spot.scale, to),
                    ),
                    Stroke::default()
                        .with_width(3.0)
                        .with_color(fade(with_alpha(color, 0.8 * (i + 1) as f32 / PARTS as f32))),
                );
            }
        }

        let radius = match moon.look {
            AgentLook::Idle | AgentLook::Exited | AgentLook::Finished { seen: true } => 5.5,
            _ => 7.5,
        } + if hovered { 1.5 } else { 0.0 };
        if moon.look.needs_you() {
            let halo = if self.pulse { 17.0 } else { 14.0 };
            frame.fill(&Path::circle(place.at, halo), fade(with_alpha(color, 0.22)));
        } else if hovered {
            frame.fill(
                &Path::circle(place.at, radius + 5.0),
                fade(with_alpha(color, 0.2)),
            );
        }
        // Um anel na cor do fundo separa o agente da linha da órbita.
        frame.fill(&Path::circle(place.at, radius + 2.5), t.bg_root);
        frame.fill(&Path::circle(place.at, radius), fade(color));

        let (x, room, align) = if place.label_right {
            let x = place.at.x + LABEL_GAP;
            (x, spot.right - x, alignment::Horizontal::Left)
        } else {
            let x = place.at.x - LABEL_GAP;
            (x, x - spot.left, alignment::Horizontal::Right)
        };
        self.text(
            frame,
            fit(&moon.name, room - 4.0),
            Point::new(x, place.at.y),
            fade(if hovered || moon.look.needs_you() {
                t.text_primary
            } else {
                t.text_secondary
            }),
            false,
            align,
        );
    }
}

impl<Message> canvas::Program<Message> for MapCanvas<Message> {
    type State = MapState;

    fn update(
        &self,
        state: &mut MapState,
        event: canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (canvas::event::Status, Option<Message>) {
        use canvas::event::Status::{Captured, Ignored};
        let canvas::Event::Mouse(event) = event else {
            return (Ignored, None);
        };
        let hit = cursor
            .position_in(bounds)
            .and_then(|at| self.hit(bounds.size(), at));
        match event {
            mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft => {
                let agent = match hit {
                    Some(Hit::Agent(id)) => Some(id),
                    _ => None,
                };
                if agent == state.hover {
                    return (Ignored, None);
                }
                state.hover = agent;
                (Ignored, Some((self.on_hover)(agent)))
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                state.pressed = hit;
                (if hit.is_some() { Captured } else { Ignored }, None)
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                let pressed = state.pressed.take();
                match hit.filter(|_| hit == pressed) {
                    Some(Hit::Agent(id)) => (Captured, Some((self.on_agent)(id))),
                    Some(Hit::Project(id)) => (Captured, Some((self.on_project)(id))),
                    None => (Ignored, None),
                }
            }
            _ => (Ignored, None),
        }
    }

    fn mouse_interaction(
        &self,
        _state: &MapState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match cursor
            .position_in(bounds)
            .and_then(|at| self.hit(bounds.size(), at))
        {
            Some(_) => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        _state: &MapState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let size = bounds.size();
        let mut frame = Frame::new(renderer, size);
        let step = 28.0;
        let mut y = step / 2.0;
        while y < size.height {
            let mut x = step / 2.0;
            while x < size.width {
                frame.fill_rectangle(Point::new(x, y), Size::new(1.2, 1.2), self.tokens.line2);
                x += step;
            }
            y += step;
        }
        let placed = place(&self.planets, size);
        for (planet, spot) in self.planets.iter().zip(&placed) {
            self.draw_planet(&mut frame, planet, spot);
        }
        let hidden = self.planets.len() - placed.len();
        if hidden > 0 {
            self.text(
                &mut frame,
                trf("+{count} na lista", &[("count", &hidden)]),
                Point::new(size.width / 2.0, size.height - 10.0),
                self.tokens.text_muted,
                false,
                alignment::Horizontal::Center,
            );
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn planets(counts: &[usize]) -> Vec<Planet> {
        counts
            .iter()
            .enumerate()
            .map(|(hue, &count)| Planet {
                id: Uuid::new_v4(),
                name: format!("projeto {hue}"),
                hue,
                moons: (0..count)
                    .map(|i| Moon {
                        id: Uuid::new_v4(),
                        name: format!("agente {i}"),
                        look: AgentLook::Running,
                    })
                    .collect(),
            })
            .collect()
    }

    #[test]
    fn everything_stays_inside_the_map_and_names_on_a_side_do_not_touch() {
        for size in [
            Size::new(740.0, 860.0),
            Size::new(520.0, 640.0),
            Size::new(1200.0, 700.0),
            Size::new(700.0, 280.0),
        ] {
            for counts in [
                vec![1],
                vec![2, 2, 1],
                vec![12],
                vec![3; 8],
                vec![1, 9, 4, 2, 1],
            ] {
                let list = planets(&counts);
                let placed = place(&list, size);
                assert!(!placed.is_empty(), "{size:?} {counts:?}");
                for (planet, spot) in list.iter().zip(&placed) {
                    assert!(!spot.moons.is_empty() && spot.moons.len() <= planet.moons.len());
                    for side in [true, false] {
                        let mut last = f32::MIN;
                        for moon in spot.moons.iter().filter(|m| m.label_right == side) {
                            assert!(moon.at.x > spot.left && moon.at.x < spot.right);
                            assert!(moon.at.y > 0.0 && moon.at.y < size.height);
                            assert!(moon.at.y - last >= LINE - 0.1, "{size:?} {counts:?}");
                            last = moon.at.y;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn an_agent_keeps_its_place_whatever_its_state() {
        let size = Size::new(740.0, 860.0);
        let mut list = planets(&[4, 2]);
        let before = place(&list, size);
        list[0].moons[2].look = AgentLook::NeedsYou;
        list[1].moons[0].look = AgentLook::Exited;
        assert_eq!(place(&list, size), before);
    }

    #[test]
    fn agents_sit_on_the_outer_edge_so_the_name_never_crosses_the_orbit() {
        for y in [-90.0, -40.0, 0.0, 33.0, 95.0] {
            let at = |right| on_orbit(Point::ORIGIN, 1.0, angle_at(y, right));
            let (left, right) = (at(false), at(true));
            assert!((left.y - y).abs() < 0.05 && (right.y - y).abs() < 0.05);
            assert!(left.x < right.x);
        }
    }

    #[test]
    fn projects_that_do_not_fit_are_left_to_the_list() {
        let list = planets(&[1; 40]);
        let placed = place(&list, Size::new(600.0, 500.0));
        assert!(!placed.is_empty() && placed.len() < 40);
        assert!(place(&[], Size::new(600.0, 500.0)).is_empty());
    }

    #[test]
    fn clicks_find_agents_and_projects() {
        let list = planets(&[2, 1]);
        let size = Size::new(740.0, 860.0);
        let placed = place(&list, size);
        let (agent, project) = (list[0].moons[1].id, list[1].id);
        let map = MapCanvas {
            planets: list,
            hover: None,
            only: None,
            pulse: false,
            tokens: ThemeTokens::from_resolved(
                orbit_core::ThemeCatalog::builtins_only()
                    .find("orbit-dark")
                    .unwrap(),
            ),
            font: Font::DEFAULT,
            strong_font: Font::DEFAULT,
            on_hover: |_| (),
            on_agent: |_| (),
            on_project: |_| (),
        };
        assert_eq!(
            map.hit(size, placed[0].moons[1].at),
            Some(Hit::Agent(agent))
        );
        assert_eq!(map.hit(size, placed[1].center), Some(Hit::Project(project)));
        assert_eq!(map.hit(size, Point::new(1.0, 1.0)), None);
    }

    #[test]
    fn a_project_name_does_not_reach_an_agent_beside_it() {
        let list = planets(&[2, 2, 1]);
        let small = &place(&list, Size::new(820.0, 260.0))[0];
        let moon = small.moons[1].at;
        let width = name_width(small, moon.y);
        assert!(small.center.x + width / 2.0 < moon.x);
        assert!(name_width(small, small.center.y - 200.0) > width);
    }

    #[test]
    fn long_names_are_cut() {
        assert_eq!(fit("Loja", 200.0), "Loja");
        assert_eq!(fit("Totais por cliente", 65.0), "Totais po…");
    }
}

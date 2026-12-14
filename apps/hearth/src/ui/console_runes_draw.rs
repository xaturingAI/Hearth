//! Drawing the Settings screen: one canvas in 1280×720 design units,
//! scaled uniformly to the window and letterboxed on the background.
//! Every colour comes from the theme's `[runes]` table (and your saved
//! glow/ink choices); positions and sizes are the spec's.

use super::super::super::{App, Message};
use super::super::Console;
use super::art::{self, Rgb};
use super::{GLYPHS, Hit, ROMAN, RUNES, Runes, Shown, Trans, View};
use hearth_input::PadKind;
use hearth_theme::{GlowStrength, Particle, Rgba};
use iced::alignment::Vertical;
use iced::font::{Family, Style as FontStyle, Weight};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text, gradient, stroke};
use iced::widget::text::{Alignment as TextAlign, LineHeight, Shaping};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Size, Vector};
use std::f32::consts::{PI, TAU};

pub const W: f32 = 1280.0;
pub const H: f32 = 720.0;
const CENTER: Point = Point::new(640.0, 372.0);
const RX: f32 = 300.0;
const RY: f32 = 205.0;
/// The spec's book is 580 tall, which runs 16 units into the hint bar (it
/// starts at 660); 548 keeps a 16-unit gap above it.
const BOOK: Rectangle = Rectangle { x: 152.0, y: 96.0, width: 1080.0, height: 548.0 };
/// Top of the hint bar.
const HINT_TOP: f32 = H - 60.0;
const LEFT_W: f32 = 1080.0 * 0.46;
const ROW_H: f32 = 64.0;
/// Rows of a sub-page (Equalizer: a title and seven rows).
const SUB_ROW_H: f32 = 56.0;
const RAIL_CELL: f32 = 46.0;
const RAIL_GAP: f32 = 8.0;

const CINZEL: Font = Font { family: Family::Name("Cinzel"), weight: Weight::Bold, ..Font::DEFAULT };
const CORMORANT: Font = Font { family: Family::Name("Cormorant Garamond"), weight: Weight::Semibold, ..Font::DEFAULT };
const CORMORANT_IT: Font = Font { family: Family::Name("Cormorant Garamond"), style: FontStyle::Italic, ..Font::DEFAULT };
const INTER: Font = Font { family: Family::Name("Inter"), ..Font::DEFAULT };
const INTER_MED: Font = Font { family: Family::Name("Inter"), weight: Weight::Medium, ..Font::DEFAULT };
const INTER_SEMI: Font = Font { family: Family::Name("Inter"), weight: Weight::Semibold, ..Font::DEFAULT };

fn c(x: Rgba) -> Color {
    Color { r: x.r, g: x.g, b: x.b, a: x.a }
}

fn hex(s: &str, fallback: Rgba) -> Color {
    c(Rgba::parse(s).unwrap_or(fallback))
}

fn rgb(x: Color) -> Rgb {
    Rgb { r: x.r, g: x.g, b: x.b }
}

fn a(x: Color, k: f32) -> Color {
    Color { a: x.a * k, ..x }
}

fn key(x: Color) -> String {
    format!("{:02x}{:02x}{:02x}{:02x}", (x.r * 255.0) as u8, (x.g * 255.0) as u8, (x.b * 255.0) as u8, (x.a * 255.0) as u8)
}

/// Letters spaced out (the canvas has no tracking): hair spaces between.
fn tracked(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 4);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 {
            out.push('\u{200A}');
        }
        out.push(ch);
    }
    out
}

/// Rough text width (layout of pills and hints; Inter ≈ 0.56 em).
fn est(s: &str, size: f32) -> f32 {
    s.chars().count() as f32 * size * 0.6
}

/// Mixes two colours (k = 0: `a`, 1: `b`), opaque.
fn mix3(a: Color, b: Color, k: f32) -> Color {
    Color { r: a.r + (b.r - a.r) * k, g: a.g + (b.g - a.g) * k, b: a.b + (b.b - a.b) * k, a: 1.0 }
}

fn ease_out(p: f32) -> f32 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powi(3)
}

/// Where design units land in the window.
#[derive(Debug, Clone, Copy)]
pub struct Fit {
    pub s: f32,
    pub off: Vector,
}

impl Fit {
    pub fn of(size: Size) -> Fit {
        let s = (size.width / W).min(size.height / H).max(0.01);
        Fit { s, off: Vector::new((size.width - W * s) / 2.0, (size.height - H * s) / 2.0) }
    }

    pub fn to_design(self, p: Point) -> Point {
        Point::new((p.x - self.off.x) / self.s, (p.y - self.off.y) / self.s)
    }
}

/// Colours of one frame (theme + your choices).
#[derive(Clone, Copy)]
struct Pal {
    accent: Color,
    bg: [Color; 3],
    text: Color,
    text_soft: Color,
    text_dim: Color,
    text_dimmer: Color,
    stone_idle: Color,
    stone_focus: Color,
    glyph_idle: Color,
    parchment: Color,
    edge: Color,
    ink: Color,
    ink_soft: Color,
    ink_accent: Color,
    rule: Color,
    control: Color,
}

impl Pal {
    fn of(app: &App, env: &super::Env) -> Pal {
        let t = &app.theme.theme.runes;
        let text = c(t.text);
        let dim = c(t.text_dim);
        let mix = |p: Color, q: Color, k: f32| Color { r: p.r + (q.r - p.r) * k, g: p.g + (q.g - p.g) * k, b: p.b + (q.b - p.b) * k, a: 1.0 };
        Pal {
            accent: c(t.accent),
            bg: [c(t.bg_inner), c(t.bg_mid), c(t.bg_outer)],
            text,
            text_soft: mix(text, dim, 0.5),
            text_dim: dim,
            text_dimmer: mix(dim, c(t.bg_mid), 0.12),
            stone_idle: c(t.stone_idle),
            stone_focus: c(t.stone_focus),
            glyph_idle: c(t.glyph_idle),
            parchment: c(t.page.parchment),
            edge: c(t.page.parchment_edge),
            ink: c(t.page.ink),
            ink_soft: c(t.page.ink_soft),
            ink_accent: hex(&super::ink(&app.ctx.config, env), t.page.ink_accent),
            rule: c(t.page.rule),
            control: c(t.page.control),
        }
    }
}

/// The stacked layers of the screen, bottom first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// Background, hub fire, halos, the book's shadow.
    Under,
    /// Stones, parchment, rows and controls.
    Shapes,
    /// Glyph glows (above the parchment, under the crisp glyph).
    Glow,
    /// Crisp glyphs, all text, the top and hint bars.
    Top,
    /// The confirm card over everything (and the mouse).
    Modal,
}

/// Everything one frame needs.
#[derive(Clone)]
struct Scene<'a> {
    pass: Pass,
    /// Drawing the confirm card: every call goes to the modal layer.
    modal: std::cell::Cell<bool>,
    app: &'a App,
    con: &'a Console,
    r: &'a Runes,
    env: super::Env,
    pal: Pal,
    glow: bool,
    strength: GlowStrength,
    embers: bool,
    particle: Particle,
    flicker: bool,
    reduce: bool,
    /// Seconds since Settings opened (breathing, embers).
    t: f32,
}

pub fn view<'a>(app: &'a App, con: &'a Console, r: &'a Runes) -> Element<'a, Message> {
    let env = super::env(app);
    let cfg = &app.ctx.config;
    let glow = super::glow_on(cfg, &env);
    let reduce = cfg.console.reduce_motion || !glow;
    let t = &app.theme.theme.runes;
    let scene = Scene {
        pass: Pass::Under,
        modal: std::cell::Cell::new(false),
        app,
        con,
        r,
        pal: Pal::of(app, &env),
        glow,
        strength: super::strength(cfg, &env),
        embers: glow && t.embers && !reduce,
        particle: t.particle,
        flicker: glow && super::flicker_on(cfg) && !reduce,
        reduce,
        t: r.born.elapsed().as_secs_f32(),
        env,
    };
    let mut layers = iced::widget::Stack::new().width(Length::Fill).height(Length::Fill);
    for pass in [Pass::Under, Pass::Shapes, Pass::Glow, Pass::Top, Pass::Modal] {
        let scene = Scene { pass, ..scene.clone() };
        layers = layers.push(canvas::Canvas::new(scene).width(Length::Fill).height(Length::Fill));
    }
    layers.into()
}

impl canvas::Program<Message> for Scene<'_> {
    type State = ();

    fn update(&self, _: &mut (), event: &canvas::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<Message>> {
        // The top layer takes the mouse for all of them.
        if self.pass != Pass::Modal {
            return None;
        }
        let canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event else { return None };
        let p = cursor.position_in(bounds)?;
        let d = Fit::of(bounds.size()).to_design(p);
        let hit = self.hit(d)?;
        Some(canvas::Action::publish(Message::Console(super::super::Msg::Runes(super::Msg::Click(hit)))).and_capture())
    }

    fn mouse_interaction(&self, _: &(), bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        if self.pass != Pass::Modal {
            return mouse::Interaction::default();
        }
        match cursor.position_in(bounds).map(|p| Fit::of(bounds.size()).to_design(p)).and_then(|d| self.hit(d)) {
            Some(_) => mouse::Interaction::Pointer,
            None => mouse::Interaction::default(),
        }
    }

    fn draw(&self, _: &(), renderer: &iced::Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        let fit = Fit::of(bounds.size());
        self.background(&mut f, bounds.size());
        f.translate(fit.off);
        f.scale(fit.s);
        let prog = self.r.progress(self.reduce);
        match self.r.view {
            View::Circle => {
                let (alpha, sc) = match prog {
                    Some((Trans::Close, p)) => {
                        let e = ease_out(p);
                        (e, 1.06 - 0.06 * e)
                    }
                    _ => (1.0, 1.0),
                };
                f.with_save(|f| {
                    f.translate(Vector::new(CENTER.x, CENTER.y));
                    f.scale(sc);
                    f.translate(Vector::new(-CENTER.x, -CENTER.y));
                    self.circle(f, fit.s * sc, alpha);
                });
            }
            View::Book => {
                let (alpha, sc, dy, page_a) = match prog {
                    Some((Trans::Open, p)) => {
                        let e = ease_out(p);
                        (e, 0.92 + 0.08 * e, 24.0 * (1.0 - e), 1.0)
                    }
                    Some((Trans::Turn, p)) => (1.0, 1.0, 0.0, ease_out(p)),
                    _ => (1.0, 1.0, 0.0, 1.0),
                };
                self.rail(&mut f, fit.s);
                let mid = Point::new(BOOK.center_x(), BOOK.center_y());
                f.with_save(|f| {
                    f.translate(Vector::new(mid.x, mid.y + dy));
                    f.scale(sc);
                    f.translate(Vector::new(-mid.x, -mid.y));
                    self.book(f, fit.s * sc, alpha, page_a);
                });
            }
        }
        self.top_bar(&mut f);
        self.hint_bar(&mut f);
        if let Some(q) = &self.r.confirm {
            self.confirm_card(&mut f, q);
        }
        vec![f.into_geometry()]
    }
}

impl Scene<'_> {
    // -- layers --------------------------------------------------------------
    //
    // Inside one canvas iced draws all shapes first, then all images, then
    // all text, whatever the order of the calls. So the screen is five
    // stacked canvases (each its own layer) and every call says its layer.

    fn layer(&self, want: Pass) -> bool {
        if self.modal.get() { self.pass == Pass::Modal } else { self.pass == want }
    }

    fn mesh_fill(&self, f: &mut Frame, path: &Path, fill: impl Into<canvas::Fill>) {
        if self.layer(Pass::Shapes) {
            f.fill(path, fill);
        }
    }

    fn mesh_stroke<'s>(&self, f: &mut Frame, path: &Path, stroke: impl Into<Stroke<'s>>) {
        if self.layer(Pass::Shapes) {
            f.stroke(path, stroke);
        }
    }

    fn top_stroke<'s>(&self, f: &mut Frame, path: &Path, stroke: impl Into<Stroke<'s>>) {
        if self.layer(Pass::Top) {
            f.stroke(path, stroke);
        }
    }

    fn put_text(&self, f: &mut Frame, t: Text) {
        if self.layer(Pass::Top) {
            f.fill_text(t);
        }
    }

    fn under_img(&self, f: &mut Frame, r: Rectangle, img: canvas::Image) {
        if self.layer(Pass::Under) {
            f.draw_image(r, img);
        }
    }

    fn glow_img(&self, f: &mut Frame, r: Rectangle, img: canvas::Image) {
        if self.layer(Pass::Glow) {
            f.draw_image(r, img);
        }
    }

    // -- shared ------------------------------------------------------------

    fn sprite(&self, key: String, make: impl FnOnce() -> (art::Sprite, f32)) -> (iced::widget::image::Handle, f32) {
        self.r.sprites.borrow_mut().get(key, make)
    }

    /// Breathing 0.75 → 1 → 0.75 over 2.6 s (1 when motion is reduced).
    fn breath(&self) -> f32 {
        if self.reduce {
            return 1.0;
        }
        0.75 + 0.25 * (0.5 - 0.5 * (TAU * self.t / 2.6).cos())
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&self, f: &mut Frame, s: impl Into<String>, at: Point, size: f32, font: Font, color: Color, ax: TextAlign, ay: Vertical) {
        self.put_text(f, Text {
            content: s.into(),
            position: at,
            max_width: f32::INFINITY,
            color,
            size: Pixels(size),
            line_height: LineHeight::Relative(1.25),
            font,
            align_x: ax,
            align_y: ay,
            shaping: Shaping::Advanced,
        });
    }

    /// The glyph `i` stroked at `size` (design units) with its top left at
    /// `at`.
    fn glyph(&self, f: &mut Frame, i: usize, at: Point, size: f32, stroke_w: f32, color: Color) {
        let k = size / 40.0;
        let path = Path::new(|b| {
            for s in &GLYPHS[i] {
                match *s {
                    art::Seg::Move(x, y) => b.move_to(Point::new(at.x + x * k, at.y + y * k)),
                    art::Seg::Line(x, y) => b.line_to(Point::new(at.x + x * k, at.y + y * k)),
                    art::Seg::Close => b.close(),
                }
            }
        });
        self.top_stroke(f, &path, Stroke { style: stroke::Style::Solid(color), width: stroke_w * k, line_cap: stroke::LineCap::Round, line_join: stroke::LineJoin::Round, ..Stroke::default() });
    }

    /// The glow of glyph `i` under it: cached per glyph, colour, strength and
    /// pixel size; only its opacity changes per frame.
    #[allow(clippy::too_many_arguments)]
    fn glyph_glow(&self, f: &mut Frame, px_scale: f32, i: usize, at: Point, size: f32, stroke_w: f32, color: Color, radii: (f32, f32), alphas: (f32, f32), opacity: f32) {
        if !self.glow || radii.1 <= 0.0 {
            return;
        }
        let px = (size * px_scale).round().max(4.0);
        let k = key(color);
        let (h, pad) = self.sprite(format!("glyph:{i}:{px}:{stroke_w}:{k}:{:?}:{:?}", radii, alphas), || {
            let (s, pad) = art::glyph_glow(&GLYPHS[i], px, stroke_w, (radii.0 * px_scale, alphas.0), (radii.1 * px_scale, alphas.1), rgb(color));
            (s, pad as f32)
        });
        let pad = pad / px_scale;
        let side = px / px_scale + 2.0 * pad;
        self.glow_img(f, Rectangle::new(Point::new(at.x - pad, at.y - pad), Size::new(side, side)), canvas::Image::new(h).opacity(opacity));
    }

    /// A soft disc of light (stone halos, embers).
    #[allow(clippy::too_many_arguments)]
    fn halo(&self, f: &mut Frame, px_scale: f32, center: Point, radius: f32, spread: f32, strength: f32, color: Color, opacity: f32) {
        let (rp, sp) = ((radius * px_scale).round(), (spread * px_scale).round());
        let (h, half) = self.sprite(format!("halo:{rp}:{sp}:{strength}:{}", key(color)), || art::halo(rp, sp, strength, rgb(color)));
        let half = half / px_scale;
        self.under_img(f, Rectangle::new(Point::new(center.x - half, center.y - half), Size::new(half * 2.0, half * 2.0)), canvas::Image::new(h).opacity(opacity));
    }

    fn background(&self, f: &mut Frame, size: Size) {
        let [i, m, o] = self.pal.bg;
        // Small and scaled up: a smooth gradient stays smooth.
        let (h, _) = self.sprite(format!("bg:{}{}{}", key(i), key(m), key(o)), || {
            let s = art::radial(320, 180, 0.5, 0.52, 0.72, &[(0.0, rgb(i), 1.0), (0.42, rgb(m), 1.0), (1.0, rgb(o), 1.0)]);
            (s, 0.0)
        });
        self.under_img(f, Rectangle::new(Point::ORIGIN, size), canvas::Image::new(h));
    }

    // -- circle ------------------------------------------------------------

    pub fn stone_center(i: usize) -> Point {
        let ang = i as f32 / RUNES.len() as f32 * TAU - PI / 2.0;
        Point::new(CENTER.x + RX * ang.cos(), CENTER.y + RY * ang.sin())
    }

    fn circle(&self, f: &mut Frame, px: f32, alpha: f32) {
        let p = self.pal;
        let focus = self.r.focus;
        let breath = self.breath();
        // Embers under the hub.
        if self.embers && self.particle != Particle::None {
            self.particles(f, px, alpha);
        }
        // The hub: a warm disc, flickering a little when allowed.
        let flick = if self.flicker { 0.93 + 0.07 * ((self.t * 7.3).sin() * 0.6 + (self.t * 12.9).sin() * 0.4) } else { 1.0 };
        let hp = (260.0 * px).round() as u32;
        let acc = p.accent;
        let (hub, _) = self.sprite(format!("hub:{hp}:{}", key(acc)), || {
            let s = art::radial(hp.clamp(16, 600), hp.clamp(16, 600), 0.5, 0.5, 0.707, &[(0.0, rgb(acc), 0.22), (0.55, rgb(acc), 0.08), (0.72, rgb(acc), 0.0), (1.0, rgb(acc), 0.0)]);
            (s, 0.0)
        });
        // Opening: the fire swells up while the stones light one by one.
        let open_ms = match self.r.trans {
            Some((Trans::Close, at)) if !self.reduce => Some(at.elapsed().as_secs_f32() * 1000.0),
            _ => None,
        };
        let swell = open_ms.map_or(1.0, |ms| 0.4 + 0.6 * ease_out(ms / 450.0));
        self.under_img(f, Rectangle::new(Point::new(CENTER.x - 130.0, CENTER.y - 130.0), Size::new(260.0, 260.0)), canvas::Image::new(hub).opacity(alpha * flick * swell));
        self.mesh_stroke(f, &Path::circle(CENTER, 130.0), Stroke::default().with_color(Color { a: 0.25 * alpha, ..acc }).with_width(1.0));
        // Hub column: glyph 72, name, summary, pill.
        let rune = &RUNES[focus];
        let gy = CENTER.y - 96.0;
        let gat = Point::new(CENTER.x - 36.0, gy);
        self.glyph_glow(f, px, focus, gat, 72.0, 2.2, acc, self.radii(1.3), (0.9, 0.6), alpha * breath);
        self.glyph(f, focus, gat, 72.0, 2.2, a(acc, alpha));
        self.text(f, tracked(&rune.name.to_uppercase()), Point::new(CENTER.x, gy + 80.0), 26.0, CINZEL, a(p.text, alpha), TextAlign::Center, Vertical::Top);
        self.put_text(f, Text {
            content: rune.summary.into(),
            position: Point::new(CENTER.x, gy + 118.0),
            max_width: 252.0,
            color: a(p.text_soft, alpha),
            size: Pixels(13.0),
            line_height: LineHeight::Relative(1.4),
            font: INTER,
            align_x: TextAlign::Center,
            align_y: Vertical::Top,
            shaping: Shaping::Advanced,
        });
        let pill_w = est("A · Open", 13.0) + 32.0;
        let pill = Rectangle::new(Point::new(CENTER.x - pill_w / 2.0, gy + 162.0), Size::new(pill_w, 30.0));
        self.mesh_fill(f, &Path::rounded_rectangle(pill.position(), pill.size(), 20.0.into()), a(acc, alpha));
        self.text(f, format!("{} · Open", self.btn(Btn::A)), pill.center(), 13.0, INTER_SEMI, a(p.bg[1], alpha), TextAlign::Center, Vertical::Center);

        // The stones.
        // Ley lines (theme): dashed links between neighbouring runes, under
        // the stones and stopping short of them.
        if self.app.theme.theme.runes.ley_lines {
            let n = RUNES.len();
            for i in 0..n {
                let (p0, p1) = (Self::stone_center(i), Self::stone_center((i + 1) % n));
                let d = p0.distance(p1).max(1.0);
                let (ux, uy) = ((p1.x - p0.x) / d, (p1.y - p0.y) / d);
                let gap = 44.0;
                if d > 2.0 * gap {
                    let la = open_ms.map_or(alpha, |ms| ease_out((ms - i as f32 * 22.0) / 240.0));
                    self.mesh_stroke(
                        f,
                        &Path::line(Point::new(p0.x + ux * gap, p0.y + uy * gap), Point::new(p1.x - ux * gap, p1.y - uy * gap)),
                        Stroke { style: stroke::Style::Solid(Color { a: 0.35 * la, ..p.accent }), width: 1.2, line_dash: stroke::LineDash { segments: &[6.0, 5.0], offset: 0 }, ..Stroke::default() },
                    );
                }
            }
        }
        let pop = match self.r.moved {
            Some(at) if !self.reduce => (at.elapsed().as_millis() as f32 / super::POP_MS as f32).min(1.0),
            _ => 1.0,
        };
        for (i, rune) in RUNES.iter().enumerate() {
            let at = Self::stone_center(i);
            let on = i == focus;
            // Clockwise from Display, 22 ms apart, each fading in 240 ms.
            let alpha = match open_ms {
                Some(ms) => ease_out((ms - i as f32 * 22.0) / 240.0),
                None => alpha,
            };
            let rad = if on { 38.0 * (1.0 + 0.08 * (PI * pop).sin()) } else { 30.0 };
            let sc = at;
            if on && self.glow {
                let (_, _, halo) = self.strength.radii();
                if halo > 0.0 {
                    self.halo(f, px, sc, rad, halo, 0.6, acc, alpha * breath);
                }
            }
            self.mesh_fill(f, &self.stone(sc, rad), a(if on { p.stone_focus } else { p.stone_idle }, alpha));
            let border = if on { Stroke::default().with_color(a(acc, alpha)).with_width(2.0) } else { Stroke::default().with_color(Color { a: 0.28 * alpha, ..acc }).with_width(1.0) };
            self.mesh_stroke(f, &self.stone(sc, rad), border);
            let gsz = 34.0;
            let gat = Point::new(sc.x - gsz / 2.0, sc.y - gsz / 2.0);
            if on {
                self.glyph_glow(f, px, i, gat, gsz, 2.6, acc, self.radii(1.0), (0.9, 0.6), alpha * breath);
            }
            self.glyph(f, i, gat, gsz, 2.6, a(if on { acc } else { p.glyph_idle }, alpha));
            let label = tracked(&rune.name.to_uppercase());
            self.text(f, label, Point::new(sc.x, sc.y + rad + 8.0), 13.0, if on { INTER_SEMI } else { INTER_MED }, a(if on { p.text } else { p.text_dimmer }, alpha), TextAlign::Center, Vertical::Top);
        }
    }

    /// A rune stone: a circle, or a diamond (rotated square) of the same
    /// visual weight, by theme.
    fn stone(&self, c: Point, rad: f32) -> Path {
        match self.app.theme.theme.runes.stone_shape {
            hearth_theme::StoneShape::Circle => Path::circle(c, rad),
            hearth_theme::StoneShape::Diamond => {
                let r = rad * 1.18;
                Path::new(|b| {
                    b.move_to(Point::new(c.x, c.y - r));
                    b.line_to(Point::new(c.x + r, c.y));
                    b.line_to(Point::new(c.x, c.y + r));
                    b.line_to(Point::new(c.x - r, c.y));
                    b.close();
                })
            }
        }
    }

    /// Glyph glow radii (design px) for the strength, times `k`.
    fn radii(&self, k: f32) -> (f32, f32) {
        let (r1, r2, _) = self.strength.radii();
        (r1 * k, r2 * k)
    }

    fn particles(&self, f: &mut Frame, px: f32, alpha: f32) {
        let acc = self.pal.accent;
        if self.particle == Particle::Petals {
            self.petals(f, px, alpha);
            return;
        }
        let snow = self.particle == Particle::Snow;
        let colour = if snow { self.pal.text } else { acc };
        for i in 0..12u32 {
            // Fixed per ember: start place, size, loop length, phase.
            let h1 = (i.wrapping_mul(2654435761) >> 7) as f32 / (u32::MAX >> 7) as f32;
            let h2 = ((i.wrapping_mul(40503).wrapping_add(17)) % 1000) as f32 / 1000.0;
            let period = 3.0 + 3.0 * h2;
            let ph = ((self.t + i as f32 * 0.53) / period).fract();
            let size = 3.0 + 2.0 * h1;
            let (x, y) = if snow {
                (80.0 + h1 * 1120.0 + (self.t * 0.7 + i as f32).sin() * 12.0, 90.0 + ph * 560.0)
            } else {
                (560.0 + h1 * 180.0 + (self.t * 1.3 + i as f32).sin() * 6.0, 470.0 + h2 * 90.0 - ph * 140.0)
            };
            // Fade out before reaching the hub's text (no specks on words).
            let near_text = if snow { 1.0 } else { ((Point::new(x, y).distance(Point::new(CENTER.x, CENTER.y + 10.0)) - 60.0) / 60.0).clamp(0.0, 1.0) };
            let fade = (ph * PI).sin() * near_text;
            self.halo(f, px, Point::new(x, y), size / 2.0, 8.0, 0.55, colour, alpha * fade);
            self.mesh_fill(f, &Path::circle(Point::new(x, y), size / 2.0), Color { a: alpha * fade, ..colour });
        }
    }

    /// Blossom petals: fourteen drift down across the screen, swaying and
    /// slowly turning; each is two curves meeting at a notch, in the accent
    /// with a lighter edge.
    fn petals(&self, f: &mut Frame, px: f32, alpha: f32) {
        let acc = self.pal.accent;
        let light = mix3(acc, Color::WHITE, 0.45);
        for i in 0..14u32 {
            let h1 = (i.wrapping_mul(2654435761) >> 7) as f32 / (u32::MAX >> 7) as f32;
            let h2 = ((i.wrapping_mul(40503).wrapping_add(17)) % 1000) as f32 / 1000.0;
            let period = 7.0 + 5.0 * h2;
            let ph = ((self.t + i as f32 * 0.91) / period).fract();
            let x = 60.0 + h1 * 1160.0 + (self.t * 0.6 + i as f32 * 1.7).sin() * 34.0 + ph * 60.0;
            let y = 70.0 + ph * 600.0;
            let size = 7.0 + 4.0 * h2;
            let turn = self.t * (0.6 + h1) + i as f32;
            let fade = (ph * PI).sin().min(0.85);
            let c = Point::new(x, y);
            self.halo(f, px, c, size * 0.4, 6.0, 0.35, light, alpha * fade);
            let (sn, cs) = turn.sin_cos();
            // A petal along its own axis: tip at -size, notch at +size.
            let pt = |u: f32, v: f32| Point::new(c.x + u * cs - v * sn * 0.75, c.y + u * sn + v * cs * 0.75);
            let petal = Path::new(|b| {
                b.move_to(pt(-size, 0.0));
                b.quadratic_curve_to(pt(-size * 0.1, -size * 0.95), pt(size, -size * 0.35));
                b.line_to(pt(size * 0.72, 0.0));
                b.line_to(pt(size, size * 0.35));
                b.quadratic_curve_to(pt(-size * 0.1, size * 0.95), pt(-size, 0.0));
                b.close();
            });
            self.mesh_fill(f, &petal, Color { a: 0.9 * alpha * fade, ..acc });
            self.mesh_stroke(f, &petal, Stroke::default().with_color(Color { a: 0.7 * alpha * fade, ..light }).with_width(0.8));
        }
    }

    // -- book --------------------------------------------------------------

    pub fn rail_cell(i: usize) -> Rectangle {
        let total = RUNES.len() as f32 * RAIL_CELL + (RUNES.len() as f32 - 1.0) * RAIL_GAP;
        let y0 = 84.0 + (HINT_TOP - 84.0 - total) / 2.0;
        Rectangle::new(Point::new(60.0 - RAIL_CELL / 2.0, y0 + i as f32 * (RAIL_CELL + RAIL_GAP)), Size::new(RAIL_CELL, RAIL_CELL))
    }

    fn rail(&self, f: &mut Frame, px: f32) {
        let p = self.pal;
        let breath = self.breath();
        // Opening the book: the rail runes slide in from the left, 18 ms apart.
        let open_ms = match self.r.trans {
            Some((Trans::Open, at)) if !self.reduce => Some(at.elapsed().as_secs_f32() * 1000.0),
            _ => None,
        };
        for i in 0..RUNES.len() {
            let e = open_ms.map_or(1.0, |ms| ease_out((ms - i as f32 * 18.0) / 220.0));
            let mut cell = Self::rail_cell(i);
            cell.x -= 24.0 * (1.0 - e);
            let p = Pal { accent: a(p.accent, e), stone_focus: a(p.stone_focus, e), text: a(p.text, e), glyph_idle: a(p.glyph_idle, e), ..p };
            let on = i == self.r.focus;
            let gat = Point::new(cell.center_x() - 12.0, cell.center_y() - 12.0);
            if on {
                self.mesh_fill(f, &Path::rounded_rectangle(cell.position(), cell.size(), 12.0.into()), p.stone_focus);
                let ring = if self.r.rail { p.text } else { p.accent };
                self.mesh_stroke(f, &Path::rounded_rectangle(cell.position(), cell.size(), 12.0.into()), Stroke::default().with_color(ring).with_width(2.0));
                self.glyph_glow(f, px, i, gat, 24.0, 2.6, p.accent, self.radii(0.8), (0.9, 0.6), breath * e);
            }
            self.glyph(f, i, gat, 24.0, 2.6, if on { p.accent } else { a(p.glyph_idle, 0.85) });

        }
    }

    fn right_x() -> f32 {
        BOOK.x + LEFT_W + 44.0
    }

    fn right_w() -> f32 {
        BOOK.width - LEFT_W - 88.0
    }

    pub fn row_rect(i: usize) -> Rectangle {
        Rectangle::new(Point::new(Self::right_x(), BOOK.y + 32.0 + i as f32 * ROW_H), Size::new(Self::right_w(), ROW_H))
    }

    /// A row of a sub-page (under its title, a little shorter so seven
    /// fit), or of the rune's page.
    pub fn sub_row_rect(sub: Option<super::Sub>, i: usize) -> Rectangle {
        match sub {
            None => Self::row_rect(i),
            Some(_) => Rectangle::new(Point::new(Self::right_x(), BOOK.y + 32.0 + 44.0 + i as f32 * SUB_ROW_H), Size::new(Self::right_w(), SUB_ROW_H)),
        }
    }

    pub fn back_button() -> Rectangle {
        Rectangle::new(Point::new(BOOK.x + 44.0, BOOK.y + 40.0), Size::new(est("B · Back to the circle", 13.0) + 28.0, 30.0))
    }

    /// Picker options shown at once.
    const PICKER_ROWS: usize = 6;

    pub fn option_rect(slot: usize) -> Rectangle {
        Rectangle::new(Point::new(Self::right_x(), BOOK.y + 32.0 + 48.0 + slot as f32 * 56.0), Size::new(Self::right_w(), 56.0))
    }

    fn picker_window(at: usize, n: usize) -> usize {
        at.saturating_sub(Self::PICKER_ROWS - 1).min(n.saturating_sub(Self::PICKER_ROWS))
    }

    fn book(&self, f: &mut Frame, px: f32, alpha: f32, page_a: f32) {
        let p = self.pal;
        let (sh, pad) = self.sprite(format!("bookshadow:{px:.2}"), || {
            let (w, h) = ((BOOK.width * px / 4.0) as u32, (BOOK.height * px / 4.0) as u32);
            let (s, pad) = art::shadow(w.max(8), h.max(8), 10.0 * px / 4.0, 30.0 * px / 4.0, 0.6);
            (s, pad as f32 * 4.0 / px)
        });
        self.under_img(f, Rectangle::new(Point::new(BOOK.x - pad, BOOK.y + 30.0 - pad), Size::new(BOOK.width + 2.0 * pad, BOOK.height + 2.0 * pad)), canvas::Image::new(sh).opacity(alpha));
        self.mesh_fill(f, &Path::rounded_rectangle(BOOK.position(), BOOK.size(), 10.0.into()), a(p.parchment, alpha));
        // Gutter shading over the inner 15 % of each page.
        let gx = BOOK.x + LEFT_W;
        let lw = LEFT_W * 0.15;
        let rw = (BOOK.width - LEFT_W) * 0.15;
        let left = gradient::Linear::new(Point::new(gx - lw, 0.0), Point::new(gx, 0.0)).add_stop(0.0, a(p.parchment, 0.0)).add_stop(1.0, a(p.edge, alpha));
        self.mesh_fill(f, &Path::rectangle(Point::new(gx - lw, BOOK.y), Size::new(lw, BOOK.height)), left);
        let right = gradient::Linear::new(Point::new(gx, 0.0), Point::new(gx + rw, 0.0)).add_stop(0.0, a(p.edge, alpha)).add_stop(1.0, a(p.parchment, 0.0));
        self.mesh_fill(f, &Path::rectangle(Point::new(gx, BOOK.y), Size::new(rw, BOOK.height)), right);
        self.mesh_stroke(f, &Path::line(Point::new(gx, BOOK.y + 6.0), Point::new(gx, BOOK.y + BOOK.height - 6.0)), Stroke::default().with_color(a(p.rule, 0.6 * alpha)).with_width(1.0));

        // A page turn slides the new page in from the side turned to.
        let dx = if self.reduce { 0.0 } else { self.r.turn_dir as f32 * 14.0 * (1.0 - page_a) };
        f.with_save(|f| {
            f.translate(Vector::new(dx, 0.0));
            let k = alpha * page_a;
            let i = self.r.focus;
            let rune = &RUNES[i];
            // Left page.
            let x = BOOK.x + 44.0;
            let back = Self::back_button();
            self.mesh_stroke(f, &Path::rounded_rectangle(back.position(), back.size(), 8.0.into()), Stroke::default().with_color(a(p.rule, alpha)).with_width(1.0));
            let back_to = if self.r.sub.is_some() { "Back to Audio" } else { "Back to the circle" };
            self.text(f, format!("{} · {back_to}", self.btn(Btn::B)), Point::new(back.x + 14.0, back.center_y()), 13.0, INTER, a(p.ink_soft, alpha * 0.85), TextAlign::Left, Vertical::Center);
            let mut y = back.y + back.height + 14.0;
            self.text(f, tracked(&format!("CHAPTER {}", ROMAN[i])), Point::new(x, y), 13.0, CINZEL, a(p.ink_accent, k), TextAlign::Left, Vertical::Top);
            y += 18.0 + 14.0;
            let gat = Point::new(x, y);
            // "Glowing ink": the page glyph with an ember glow when glow is on.
            self.glyph_glow(f, px, i, gat, 88.0, 2.0, p.accent, (6.0, 18.0), (0.9, 0.6), k * self.breath());
            self.glyph(f, i, gat, 88.0, 2.0, a(p.ink_accent, k));
            y += 88.0 + 14.0;
            // The page name is written in the chosen ink (Rice → Ink color).
        self.text(f, rune.name, Point::new(x, y), 40.0, CINZEL, a(p.ink_accent, k), TextAlign::Left, Vertical::Top);
            y += 50.0 + 14.0;
            self.put_text(f, Text {
                content: rune.flavor.into(),
                position: Point::new(x, y),
                max_width: LEFT_W - 88.0,
                color: a(p.ink_soft, k),
                size: Pixels(21.0),
                line_height: LineHeight::Relative(1.4),
                font: CORMORANT_IT,
                align_x: TextAlign::Left,
                align_y: Vertical::Top,
                shaping: Shaping::Advanced,
            });
            // What the page holds, honestly: built rows against stubs, on a
            // plate at a fixed place above the footer (not while a picker or the
            // controller test is open: then it would describe another view).
            let foot = BOOK.y + BOOK.height - 40.0;
            if self.r.picker.is_none() && !self.r.test && self.r.sub.is_none() {
                let oy = foot - 70.0;
                self.ornament(f, Point::new(x + 48.0, oy), k);
                let built = rune.rows.iter().filter(|r| !matches!(r.bind, super::Bind::Todo(_))).count();
                let todo = rune.rows.len() - built;
                let (head, tail) = match (built, todo) {
                    (b, 0) => (format!("All {b} settings here work"), String::new()),
                    (0, t) => ("Nothing here works yet".to_owned(), format!(" · {t} to come")),
                    (b, t) => (format!("{b} of {} settings work", b + t), format!(" · {t} still to come")),
                };
                // The Audio page credits the theme's music (its licence asks
                // for the credit inside the app): what plays, and who made it.
                let credit = &self.app.theme.theme.sounds.music_credit;
                if i == super::AUDIO_PAGE && !credit.is_empty() {
                    let playing = self.app.audio.engine.as_ref().and_then(|e| e.live.now_playing());
                    let line = match playing {
                        Some(t) if self.app.ctx.config.audio.music => format!("♪ “{t}” · {credit}"),
                        _ => format!("♪ {credit}"),
                    };
                    self.text(f, line, Point::new(x, oy - 34.0), 14.0, INTER, a(p.ink_soft, k), TextAlign::Left, Vertical::Top);
                }
                self.text(f, head.clone(), Point::new(x, oy + 16.0), 16.0, INTER_MED, a(p.ink_soft, k), TextAlign::Left, Vertical::Top);
                if !tail.is_empty() {
                    self.text(f, tail, Point::new(x + head.chars().count() as f32 * 16.0 * 0.48 + 4.0, oy + 16.0), 16.0, INTER_MED, a(p.ink_accent, k), TextAlign::Left, Vertical::Top);
                }
            }
            if let Some(sub) = self.r.sub.filter(|_| self.r.picker.is_none()) {
                let oy = foot - 128.0;
                self.ornament(f, Point::new(x + 48.0, oy), k);
                self.put_text(f, Text {
                    content: self.sub_about(sub),
                    position: Point::new(x, oy + 14.0),
                    max_width: LEFT_W - 88.0,
                    color: a(p.ink_soft, k),
                    size: Pixels(15.0),
                    line_height: LineHeight::Relative(1.35),
                    font: INTER_MED,
                    align_x: TextAlign::Left,
                    align_y: Vertical::Top,
                    shaping: Shaping::Advanced,
                });
            }
            if self.r.picker.is_some() {
            self.ornament(f, Point::new(x + 48.0, foot - 70.0), k);
            let what = self.r.picker.and_then(|(row, _)| super::rows_of(i, self.r.sub).get(row)).map_or("", |d| d.label);
            self.text(f, format!("Choosing: {what}"), Point::new(x, foot - 54.0), 16.0, INTER_MED, a(p.ink_soft, k), TextAlign::Left, Vertical::Top);
        }
        self.text(f, format!("Page {} of {}", i + 1, RUNES.len()), Point::new(x, foot), 14.0, INTER, a(p.ink_soft, alpha * 0.85), TextAlign::Left, Vertical::Bottom);

            // Right page: rows, or a picker.
            if self.r.test {
                self.pad_test(f, k);
            } else if let Some((prow, at)) = self.r.picker {
                self.picker(f, prow, at, k);
            } else if let Some(sub) = self.r.sub {
                self.sub_page(f, sub, k);
            } else {
                for (n, def) in rune.rows.iter().enumerate() {
                    self.row(f, n, def, k, n + 1 == rune.rows.len());
                }
            }
            // The right page ends on the same line as the left page's plate, so
        // the spread reads as one design (skipped where rows reach it).
        let used = if self.r.test {
            7
        } else if let Some((prow, _)) = self.r.picker {
            super::rows_of(i, self.r.sub).get(prow).map_or(0, |d| super::options(&self.app.ctx.config, &self.env, d.bind).len().min(Self::PICKER_ROWS))
        } else if self.r.sub.is_some() {
            7
        } else {
            rune.rows.len()
        };
        let plate_y = BOOK.y + BOOK.height - 40.0 - 70.0;
        let bottom = if self.r.picker.is_some() { Self::option_rect(used.max(1) - 1).y + 56.0 } else { Self::row_rect(used.max(1) - 1).y + ROW_H };
        if !self.r.test && self.r.sub.is_none() && bottom + 16.0 < plate_y {
            self.ornament(f, Point::new(Self::right_x() + Self::right_w() / 2.0, plate_y), k);
        }
            let note_k = match self.r.note_at {
                Some(at) => 1.0 - ((at.elapsed().as_millis() as f32 - super::SAVED_MS as f32) / 400.0).clamp(0.0, 1.0),
                None => 1.0,
            };
            let saved = self.r.note.as_deref() == Some("Saved");
            if saved && note_k > 0.0 && self.r.picker.is_none() && !self.r.test
                && let Some((pg, row, _)) = self.r.changed
                && pg == self.r.focus
            {
                // "✓ Saved" under the label of the row that changed.
                let rect = Self::sub_row_rect(self.r.sub, row);
                self.text(f, "✓ Saved", Point::new(rect.x, rect.y + rect.height - 4.0), 12.0, INTER_SEMI, a(p.control, k * note_k), TextAlign::Left, Vertical::Bottom);
            }
            if let Some(note) = self.r.note.as_ref().filter(|_| note_k > 0.0 && !saved) {
                let k = k * note_k;
                let ny = BOOK.y + BOOK.height - 40.0;
                self.put_text(f, Text {
                    content: note.clone(),
                    position: Point::new(Self::right_x(), ny),
                    max_width: Self::right_w(),
                    color: a(p.ink_soft, k),
                    size: Pixels(14.0),
                    line_height: LineHeight::Relative(1.3),
                    font: INTER,
                    align_x: TextAlign::Left,
                    align_y: Vertical::Bottom,
                    shaping: Shaping::Advanced,
                });
            }
        });
    }

    /// A small ink ornament: two rules and a diamond, centred on `c`.
    fn ornament(&self, f: &mut Frame, c: Point, k: f32) {
        let p = self.pal;
        let ink_line = Stroke::default().with_color(a(p.ink_accent, 0.55 * k)).with_width(1.2);
        self.mesh_stroke(f, &Path::line(Point::new(c.x - 48.0, c.y), Point::new(c.x - 8.0, c.y)), ink_line);
        self.mesh_stroke(f, &Path::line(Point::new(c.x + 8.0, c.y), Point::new(c.x + 48.0, c.y)), ink_line);
        let d = Path::new(|b| {
            b.move_to(Point::new(c.x, c.y - 5.0));
            b.line_to(Point::new(c.x + 5.0, c.y));
            b.line_to(Point::new(c.x, c.y + 5.0));
            b.line_to(Point::new(c.x - 5.0, c.y));
            b.close();
        });
        self.mesh_fill(f, &d, a(p.ink_accent, 0.7 * k));
    }

    fn row(&self, f: &mut Frame, n: usize, def: &super::RowDef, k: f32, last: bool) {
        let p = self.pal;
        let rect = Self::sub_row_rect(self.r.sub, n);
        let focused = n == self.r.row && !self.r.rail;
        if focused {
            let tint = Rectangle::new(Point::new(rect.x - 14.0, rect.y + 4.0), Size::new(rect.width + 28.0, rect.height - 8.0));
            // Pressed: the tint flashes stronger for a moment.
            let flash = match self.r.pressed {
                Some((pg, row, at)) if pg == self.r.focus && row == n => 1.0 - (at.elapsed().as_millis() as f32 / super::PRESS_MS as f32).clamp(0.0, 1.0),
                _ => 0.0,
            };
            self.mesh_fill(f, &Path::rounded_rectangle(tint.position(), tint.size(), 10.0.into()), Color { a: (0.10 + 0.22 * flash) * k, ..p.control });
            self.mesh_stroke(f, &Path::rounded_rectangle(tint.position(), tint.size(), 10.0.into()), Stroke::default().with_color(a(p.control, k)).with_width(2.0));
        }
        if !last {
            self.mesh_stroke(
                f,
                &Path::line(Point::new(rect.x, rect.y + rect.height), Point::new(rect.x + rect.width, rect.y + rect.height)),
                Stroke { style: stroke::Style::Solid(a(p.rule, k)), width: 1.0, line_dash: stroke::LineDash { segments: &[4.0, 4.0], offset: 0 }, ..Stroke::default() },
            );
        }
        let mid = rect.center_y();
        // Rows not built yet step back so the working ones lead.
        let stub = matches!(def.bind, super::Bind::Todo(_));
        self.text(f, def.label, Point::new(rect.x, mid), 22.0, CORMORANT, a(p.ink, if stub { 0.68 * k } else { k }), TextAlign::Left, Vertical::Center);
        let right = rect.x + rect.width;
        match super::shown(&self.app.ctx.config, &self.env, def.bind) {
            Shown::Value(v) | Shown::Action(v) => {
                self.text(f, format!("{} ›", clip(&v, 30)), Point::new(right, mid), 15.0, INTER, a(p.ink_soft, k), TextAlign::Right, Vertical::Center);
            }
            Shown::Info(v) => {
                self.text(f, clip(&v, 34), Point::new(right, mid), 15.0, INTER, a(p.ink_soft, k), TextAlign::Right, Vertical::Center);
            }
            Shown::Toggle(on) => {
                let track = Rectangle::new(Point::new(right - 56.0, mid - 15.0), Size::new(56.0, 30.0));
                // Off track: the page rule a little darker (from the theme).
                let off_col = mix3(p.rule, p.ink, 0.08);
                // A toggle that just changed slides its knob (180 ms).
                let t = match self.r.changed {
                    Some((pg, row, at)) if pg == self.r.focus && row == n && !self.reduce => ease_out(at.elapsed().as_millis() as f32 / super::SLIDE_MS as f32),
                    _ => 1.0,
                };
                let pos = if on { t } else { 1.0 - t };
                let mix = |p0: Color, p1: Color, k: f32| Color { r: p0.r + (p1.r - p0.r) * k, g: p0.g + (p1.g - p0.g) * k, b: p0.b + (p1.b - p0.b) * k, a: 1.0 };
                let off_col = mix(off_col, p.ink, 0.22);
                self.mesh_fill(f, &Path::rounded_rectangle(track.position(), track.size(), 15.0.into()), a(mix(off_col, p.control, pos), k));
                if pos < 0.5 {
                    // Off: an ink outline, so it reads on the focused band too.
                    self.mesh_stroke(f, &Path::rounded_rectangle(track.position(), track.size(), 15.0.into()), Stroke::default().with_color(a(p.ink_soft, 0.55 * k)).with_width(1.5));
                }
                let kx = track.x + 3.0 + 12.0 + pos * (track.width - 6.0 - 24.0);
                self.mesh_fill(f, &Path::circle(Point::new(kx, mid), 12.0), a(mix3(p.parchment, Color::WHITE, 0.6), k));
            }
            Shown::Slider { at, of, label } => {
                // Equalizer rows step back while the equalizer is off.
                let k = if matches!(def.bind, super::Bind::EqPreset | super::Bind::EqBand(_)) && !self.app.ctx.config.audio.eq { k * 0.5 } else { k };
                let tx = right - 84.0 - 160.0;
                let track = Rectangle::new(Point::new(tx, mid - 3.0), Size::new(160.0, 6.0));
                self.mesh_fill(f, &Path::rounded_rectangle(track.position(), track.size(), 3.0.into()), a(p.rule, k));
                let frac = if of > 1 { at as f32 / (of - 1) as f32 } else { 0.0 };
                if matches!(def.bind, super::Bind::EqBand(_)) {
                    // Gain: filled from 0 dB in the middle, with a centre mark.
                    let (x0, x1) = if frac < 0.5 { (frac, 0.5) } else { (0.5, frac) };
                    self.mesh_stroke(f, &Path::line(Point::new(tx + 80.0, mid - 8.0), Point::new(tx + 80.0, mid + 8.0)), Stroke::default().with_color(a(p.rule, k)).with_width(1.5));
                    self.mesh_fill(f, &Path::rounded_rectangle(Point::new(tx + 160.0 * x0, mid - 3.0), Size::new(160.0 * (x1 - x0), 6.0), 3.0.into()), a(p.control, k));
                } else {
                    self.mesh_fill(f, &Path::rounded_rectangle(track.position(), Size::new(160.0 * frac, 6.0), 3.0.into()), a(p.control, k));
                }
                self.mesh_fill(f, &Path::circle(Point::new(tx + 160.0 * frac, mid), 8.0), a(p.control, k));
                self.text(f, label, Point::new(right, mid), 15.0, INTER, a(p.ink_soft, k), TextAlign::Right, Vertical::Center);
            }
            Shown::Swatches { colors, at } => {
                let n = colors.len() as f32;
                let x0 = right - (n * 24.0 + (n - 1.0) * 8.0);
                for (j, col) in colors.iter().enumerate() {
                    let cpt = Point::new(x0 + j as f32 * 32.0 + 12.0, mid);
                    self.mesh_fill(f, &Path::circle(cpt, 12.0), a(hex(col, Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), k));
                    if at == Some(j) {
                        self.mesh_stroke(f, &Path::circle(cpt, 13.0), Stroke::default().with_color(a(p.parchment, k)).with_width(2.0));
                        self.mesh_stroke(f, &Path::circle(cpt, 15.0), Stroke::default().with_color(a(p.ink, k)).with_width(2.0));
                    }
                }
            }
            Shown::Todo(key) => {
                // Not built yet: said plainly, in the page's own italic, once.
                self.text(f, format!("not yet · TODO(settings): {key}"), Point::new(right, mid), 18.0, CORMORANT_IT, a(p.ink_soft, 0.95 * k), TextAlign::Right, Vertical::Center);
            }
        }
    }

    fn picker(&self, f: &mut Frame, prow: usize, at: usize, k: f32) {
        let p = self.pal;
        let Some(def) = super::rows_of(self.r.focus, self.r.sub).get(prow) else { return };
        let opts = super::options(&self.app.ctx.config, &self.env, def.bind);
        let now = super::current(&self.app.ctx.config, &self.env, def.bind);
        let x = Self::right_x();
        self.text(f, def.label, Point::new(x, BOOK.y + 32.0 + 18.0), 26.0, CINZEL, a(p.ink, k), TextAlign::Left, Vertical::Center);
        let start = Self::picker_window(at, opts.len());
        for (slot, (n, (label, value))) in opts.iter().enumerate().skip(start).take(Self::PICKER_ROWS).enumerate() {
            let rect = Self::option_rect(slot);
            if n == at {
                let tint = Rectangle::new(Point::new(rect.x - 14.0, rect.y + 4.0), Size::new(rect.width + 28.0, rect.height - 8.0));
                self.mesh_fill(f, &Path::rounded_rectangle(tint.position(), tint.size(), 10.0.into()), Color { a: 0.10 * k, ..p.control });
                self.mesh_stroke(f, &Path::rounded_rectangle(tint.position(), tint.size(), 10.0.into()), Stroke::default().with_color(a(p.control, k)).with_width(2.0));
            }
            let mark = if *value == now { "●" } else { "○" };
            self.text(f, mark, Point::new(rect.x + 6.0, rect.center_y()), 16.0, INTER, a(p.control, k), TextAlign::Left, Vertical::Center);
            self.text(f, clip(label, 48), Point::new(rect.x + 34.0, rect.center_y()), 21.0, CORMORANT, a(p.ink, k), TextAlign::Left, Vertical::Center);
        }
    }

    /// What a sub-page does, honestly (the left page, under the flavour).
    fn sub_about(&self, sub: super::Sub) -> String {
        let audio = &self.app.audio;
        match sub {
            super::Sub::Eq => {
                let scope = match audio.kind() {
                    hearth_audio::Kind::PipeWire => "Every program plays through it, games too, and it keeps working after Hearth closes.",
                    hearth_audio::Kind::PulseAudio => "It shapes Hearth's own sounds. For games too, use PipeWire (Hearth's login session starts it).",
                    _ => "It shapes Hearth's own sounds.",
                };
                match &audio.eq_problem {
                    Some(p) => format!("{scope}\nNot working right now: {p}"),
                    None => scope.to_owned(),
                }
            }
            super::Sub::Mic => "The microphone for voice chat. Speak and watch the bar. On speakers, keep Hear yourself off: it echoes.".to_owned(),
        }
    }

    /// Settings → Audio → Equalizer / Microphone: a title, the rows, and
    /// for the microphone a live level bar.
    fn sub_page(&self, f: &mut Frame, sub: super::Sub, k: f32) {
        let p = self.pal;
        let x0 = Self::right_x();
        let w = Self::right_w();
        self.text(f, sub.title(), Point::new(x0, BOOK.y + 32.0 + 18.0), 26.0, CINZEL, a(p.ink, k), TextAlign::Left, Vertical::Center);
        if let Some(s) = &self.app.audio.status {
            self.text(f, s.kind.label(), Point::new(x0 + w, BOOK.y + 32.0 + 18.0), 13.0, INTER_MED, a(p.ink_soft, k), TextAlign::Right, Vertical::Center);
        }
        let rows = super::sub_rows(sub);
        for (n, def) in rows.iter().enumerate() {
            self.row(f, n, def, k, n + 1 == rows.len());
        }
        if sub != super::Sub::Mic {
            return;
        }
        let live = self.app.audio.engine.as_ref().map(|e| e.live.clone());
        let top = Self::sub_row_rect(Some(sub), rows.len()).y + 22.0;
        // Level in dB, -60..0 across the bar.
        let level = live.as_ref().map_or(0.0, |l| l.level());
        let frac = if level <= 0.001 { 0.0 } else { ((20.0 * level.log10() + 60.0) / 60.0).clamp(0.0, 1.0) };
        let bar = Rectangle::new(Point::new(x0, top), Size::new(w, 16.0));
        self.mesh_stroke(f, &Path::rounded_rectangle(bar.position(), bar.size(), 8.0.into()), Stroke::default().with_color(a(p.rule, k)).with_width(1.5));
        if frac > 0.0 {
            self.mesh_fill(f, &Path::rounded_rectangle(bar.position(), Size::new((w * frac).max(16.0), 16.0), 8.0.into()), a(p.control, k));
        }
        // Ticks every 12 dB.
        for t in 1..5 {
            let tx = x0 + w * t as f32 / 5.0;
            self.mesh_stroke(f, &Path::line(Point::new(tx, top + 18.0), Point::new(tx, top + 23.0)), Stroke::default().with_color(a(p.rule, k)).with_width(1.0));
        }
        let (msg, good) = match live {
            None => ("Sound is still starting.".to_owned(), false),
            Some(l) if !l.mic_open() => (l.problem().unwrap_or_else(|| "Opening the microphone…".into()), false),
            // Silence because the input is turned down, not broken.
            Some(_) if self.app.audio.status.as_ref().is_some_and(|s| s.in_volume == Some(0) || s.in_muted) => ("Input volume is at 0 %: turn it up (right on Input volume) so you can be heard.".to_owned(), false),
            Some(l) if l.heard() => ("✓ Your microphone works: Hearth hears you.".to_owned(), true),
            Some(_) => ("Say something: the bar moves when Hearth hears you.".to_owned(), false),
        };
        self.put_text(f, Text {
            content: msg,
            position: Point::new(x0, top + 34.0),
            max_width: w,
            color: a(if good { p.control } else { p.ink_soft }, k),
            size: Pixels(if good { 20.0 } else { 19.0 }),
            line_height: LineHeight::Relative(1.3),
            font: if good { CORMORANT } else { CORMORANT_IT },
            align_x: TextAlign::Left,
            align_y: Vertical::Top,
            shaping: Shaping::Advanced,
        });
    }

    /// Settings → Controllers → Test and calibrate: live sticks and
    /// triggers of the first pad, with Hearth's thresholds drawn in.
    fn pad_test(&self, f: &mut Frame, k: f32) {
        let p = self.pal;
        let x0 = Self::right_x();
        let w = Self::right_w();
        self.text(f, "Test and calibrate", Point::new(x0, BOOK.y + 32.0 + 18.0), 26.0, CINZEL, a(p.ink, k), TextAlign::Left, Vertical::Center);
        let Some(&(_, left, right, trig)) = self.con.axes.first() else {
            let msg = match (&self.con.pad_note, self.con.pads.first()) {
                (Some(why), _) => why.clone(),
                (None, Some(pad)) => format!("{}: move a stick or press a trigger.", pad.1),
                (None, None) => "No controller connected. Plug one in and it shows up here.".into(),
            };
            self.put_text(f, Text {
                content: msg,
                position: Point::new(x0, BOOK.y + 100.0),
                max_width: w,
                color: a(p.ink_soft, k),
                size: Pixels(21.0),
                line_height: LineHeight::Relative(1.4),
                font: CORMORANT_IT,
                align_x: TextAlign::Left,
                align_y: Vertical::Top,
                shaping: Shaping::Advanced,
            });
            return;
        };
        // Which pad is shown (the one that pressed last, else the first).
        if let Some(name) = self.con.pads.iter().find(|p| Some(p.0) == self.con.last_pad).or(self.con.pads.first()).map(|p| p.1.clone()) {
            self.text(f, name, Point::new(x0 + w, BOOK.y + 32.0 + 18.0), 15.0, INTER_MED, a(p.ink_soft, k), TextAlign::Right, Vertical::Center);
        }
        let cal = &self.app.ctx.config.controllers;
        let full = 32767.0f32;
        let rad = 66.0;
        let top = BOOK.y + 92.0;
        let stick = |f: &mut Frame, cx: f32, label: &str, xy: (i16, i16), centre: (i16, i16), ring: Option<f32>| {
            let c = Point::new(cx, top + rad);
            self.mesh_stroke(f, &Path::circle(c, rad), Stroke::default().with_color(a(p.rule, k)).with_width(1.5));
            self.mesh_stroke(f, &Path::line(Point::new(c.x - rad, c.y), Point::new(c.x + rad, c.y)), Stroke::default().with_color(a(p.rule, 0.5 * k)).with_width(1.0));
            self.mesh_stroke(f, &Path::line(Point::new(c.x, c.y - rad), Point::new(c.x, c.y + rad)), Stroke::default().with_color(a(p.rule, 0.5 * k)).with_width(1.0));
            let cc = Point::new(c.x + centre.0 as f32 / full * rad, c.y + centre.1 as f32 / full * rad);
            if let Some(r) = ring {
                // Past this ring the stick moves Hearth's focus.
                self.mesh_stroke(f, &Path::circle(cc, r * rad), Stroke { style: stroke::Style::Solid(a(p.control, 0.7 * k)), width: 1.5, line_dash: stroke::LineDash { segments: &[4.0, 3.0], offset: 0 }, ..Stroke::default() });
                self.mesh_fill(f, &Path::circle(cc, 3.0), a(p.control, k));
            }
            let dot = Point::new(c.x + xy.0 as f32 / full * rad, c.y + xy.1 as f32 / full * rad);
            self.mesh_fill(f, &Path::circle(dot, 9.0), a(p.ink, k));
            self.text(f, label, Point::new(c.x, top + 2.0 * rad + 12.0), 15.0, INTER_MED, a(p.ink_soft, k), TextAlign::Center, Vertical::Top);
            self.text(f, format!("{}  {}", pct(xy.0), pct(xy.1)), Point::new(c.x, top + 2.0 * rad + 34.0), 15.0, INTER_MED, a(p.ink_soft, k), TextAlign::Center, Vertical::Top);
        };
        let lc = (cal.left_center[0], cal.left_center[1]);
        stick(f, x0 + rad + 4.0, "Left stick", left, lc, Some(cal.stick_percent as f32 / 100.0));
        stick(f, x0 + 3.0 * rad + 40.0, "Right stick", right, (0, 0), None);
        // Triggers: fill = how far pressed, line = Hearth's trigger point.
        let bar_h = 2.0 * rad;
        for (n, (v, label)) in [(trig.0, "LT"), (trig.1, "RT")].into_iter().enumerate() {
            let bx = x0 + 4.0 * rad + 86.0 + n as f32 * 54.0;
            let r = Rectangle::new(Point::new(bx, top), Size::new(24.0, bar_h));
            self.mesh_stroke(f, &Path::rounded_rectangle(r.position(), r.size(), 6.0.into()), Stroke::default().with_color(a(p.rule, k)).with_width(1.5));
            let frac = (v.max(0) as f32 / full).clamp(0.0, 1.0);
            if frac > 0.01 {
                self.mesh_fill(f, &Path::rounded_rectangle(Point::new(bx, top + bar_h * (1.0 - frac)), Size::new(24.0, bar_h * frac), 6.0.into()), a(p.control, k));
            }
            let ty = top + bar_h * (1.0 - cal.trigger_percent as f32 / 100.0);
            self.mesh_stroke(f, &Path::line(Point::new(bx - 6.0, ty), Point::new(bx + 30.0, ty)), Stroke::default().with_color(a(p.ink, k)).with_width(2.0));
            self.text(f, label, Point::new(bx + 12.0, top + bar_h + 12.0), 15.0, INTER_MED, a(p.ink_soft, k), TextAlign::Center, Vertical::Top);
        }
        let mut y = top + bar_h + 70.0;
        if let Some(b) = &self.con.last_button {
            self.text(f, format!("Last button: {b}"), Point::new(x0, y), 22.0, CORMORANT, a(p.ink, k), TextAlign::Left, Vertical::Top);
        }
        y += 34.0;
        self.put_text(f, Text {
            content: format!(
                "Hands off, then {} sets the left stick's centre (fixes drift). {} resets it. The dashed ring and the trigger lines are where Hearth reacts. Games read the controller themselves.",
                self.btn(Btn::A),
                self.btn(Btn::X)
            ),
            position: Point::new(x0, y),
            max_width: w,
            color: a(p.ink_soft, k),
            size: Pixels(19.0),
            line_height: LineHeight::Relative(1.35),
            font: CORMORANT_IT,
            align_x: TextAlign::Left,
            align_y: Vertical::Top,
            shaping: Shaping::Advanced,
        });
    }

    // -- chrome --------------------------------------------------------------

    fn top_bar(&self, f: &mut Frame) {
        let p = self.pal;
        self.text(f, tracked("HEARTH"), Point::new(48.0, 42.0), 26.0, CINZEL, p.text, TextAlign::Left, Vertical::Center);
        let crumb = match self.r.view {
            View::Circle => "SETTINGS".to_owned(),
            View::Book => match self.r.sub {
                Some(sub) => format!("SETTINGS · {} · {}", RUNES[self.r.focus].name.to_uppercase(), sub.title().to_uppercase()),
                None => format!("SETTINGS · {}", RUNES[self.r.focus].name.to_uppercase()),
            },
        };
        self.text(f, tracked(&crumb), Point::new(48.0 + 150.0, 43.0), 15.0, INTER, p.text_dim, TextAlign::Left, Vertical::Center);
        let clock = &self.con.clock;
        self.text(f, clock.as_str(), Point::new(W - 48.0, 42.0), 15.0, INTER, p.text_soft, TextAlign::Right, Vertical::Center);
        let pill = self.pill_rect();
        self.top_stroke(f, &Path::rounded_rectangle(pill.position(), pill.size(), 10.0.into()), Stroke::default().with_color(Color { a: 0.3, ..p.accent }).with_width(1.0));
        let label = format!("{} · Glow {}", self.btn(Btn::Y), if self.glow { "on" } else { "off" });
        self.text(f, label, pill.center(), 13.0, INTER_MED, if self.glow { p.accent } else { p.text_dim }, TextAlign::Center, Vertical::Center);
    }

    pub fn pill_rect(&self) -> Rectangle {
        let w = est("Y · Glow off", 13.0) + 28.0;
        Rectangle::new(Point::new(W - 48.0 - est("00:00", 15.0) - 24.0 - w, 42.0 - 15.0), Size::new(w, 30.0))
    }

    fn hint_bar(&self, f: &mut Frame) {
        let p = self.pal;
        let top = HINT_TOP;
        self.top_stroke(f, &Path::line(Point::new(0.0, top), Point::new(W, top)), Stroke::default().with_color(Color { a: 0.12, ..p.accent }).with_width(1.0));
        let hints: Vec<(Btn, &str)> = if self.r.confirm.is_some() {
            vec![(Btn::A, "Confirm"), (Btn::B, "Cancel")]
        } else if self.r.test {
            vec![(Btn::A, "Set centre"), (Btn::X, "Reset centre"), (Btn::B, "Back")]
        } else if self.r.picker.is_some() {
            vec![(Btn::A, "Choose"), (Btn::B, "Back"), (Btn::Y, "Toggle glow")]
        } else {
            match self.r.view {
                View::Circle => vec![(Btn::A, "Open"), (Btn::B, "Back"), (Btn::Y, "Toggle glow"), (Btn::Ls, "Spin the circle")],
                View::Book => vec![(Btn::A, "Choose"), (Btn::B, "Back"), (Btn::Y, "Toggle glow"), (Btn::Pages, "Turn the page")],
            }
        };
        let mid = top + 30.0;
        let mut x = W - 48.0;
        for (b, label) in hints.iter().rev() {
            let lw = est(label, 14.0);
            self.text(f, *label, Point::new(x, mid), 14.0, INTER, p.text_dim, TextAlign::Right, Vertical::Center);
            x -= lw + 12.0;
            // The page pair is two badges (RB drawn first: right to left).
            let badges: Vec<Btn> = if *b == Btn::Pages { vec![Btn::Rb, Btn::Lb] } else { vec![*b] };
            for (n, one) in badges.iter().enumerate() {
                let glyph = self.btn(*one);
                let wide = glyph.chars().count() > 1;
                let bw = if wide { est(&glyph, 11.0) + 14.0 } else { 24.0 };
                let r = Rectangle::new(Point::new(x - bw, mid - 12.0), Size::new(bw.max(24.0), 24.0));
                self.top_stroke(f, &Path::rounded_rectangle(r.position(), r.size(), 12.0.into()), Stroke::default().with_color(p.text_dim).with_width(1.2));
                self.text(f, glyph, r.center(), 11.0, INTER_SEMI, p.text_dim, TextAlign::Center, Vertical::Center);
                x -= bw + if n + 1 < badges.len() { 6.0 } else { 28.0 };
            }
        }
        if let Some(e) = &self.app.theme_error {
            self.text(f, format!("Theme not applied: {e}"), Point::new(48.0, mid), 13.0, INTER, c(self.app.theme.theme.colors.warning), TextAlign::Left, Vertical::Center);
        }
    }

    pub fn confirm_rects() -> (Rectangle, Rectangle, Rectangle) {
        let card = Rectangle::new(Point::new(640.0 - 200.0, 360.0 - 95.0), Size::new(400.0, 190.0));
        let yes = Rectangle::new(Point::new(card.x + 40.0, card.y + 130.0), Size::new(150.0, 36.0));
        let no = Rectangle::new(Point::new(card.x + 210.0, card.y + 130.0), Size::new(150.0, 36.0));
        (card, yes, no)
    }

    fn confirm_card(&self, f: &mut Frame, q: &super::Confirm) {
        self.modal.set(true);
        let p = self.pal;
        self.mesh_fill(f, &Path::rectangle(Point::ORIGIN, Size::new(W, H)), Color { a: 0.45, ..Color::BLACK });
        let (card, yes, no) = Self::confirm_rects();
        self.mesh_fill(f, &Path::rounded_rectangle(card.position(), card.size(), 10.0.into()), p.parchment);
        self.mesh_stroke(f, &Path::rounded_rectangle(card.position(), card.size(), 10.0.into()), Stroke::default().with_color(p.rule).with_width(1.5));
        self.text(f, q.title.as_str(), Point::new(card.center_x(), card.y + 34.0), 24.0, CINZEL, p.ink, TextAlign::Center, Vertical::Center);
        self.put_text(f, Text {
            content: q.body.clone(),
            position: Point::new(card.center_x(), card.y + 62.0),
            max_width: card.width - 60.0,
            color: p.ink_soft,
            size: Pixels(19.0),
            line_height: LineHeight::Relative(1.3),
            font: CORMORANT_IT,
            align_x: TextAlign::Center,
            align_y: Vertical::Top,
            shaping: Shaping::Advanced,
        });
        self.mesh_fill(f, &Path::rounded_rectangle(yes.position(), yes.size(), 8.0.into()), p.control);
        self.text(f, format!("{} · {}", self.btn(Btn::A), q.yes), yes.center(), 14.0, INTER_SEMI, p.parchment, TextAlign::Center, Vertical::Center);
        self.mesh_stroke(f, &Path::rounded_rectangle(no.position(), no.size(), 8.0.into()), Stroke::default().with_color(p.rule).with_width(1.0));
        self.text(f, format!("{} · Cancel", self.btn(Btn::B)), no.center(), 14.0, INTER, p.ink_soft, TextAlign::Center, Vertical::Center);
        self.modal.set(false);
    }

    /// The button's name in the words of the input in use.
    fn btn(&self, b: Btn) -> String {
        if b == Btn::Pages {
            return format!("{} {}", self.btn(Btn::Lb), self.btn(Btn::Rb));
        }
        let s = match (self.con.last_input, b) {
            (None, Btn::X) => "M",
            (Some(PadKind::PlayStation), Btn::X) => "□",
            (Some(PadKind::Nintendo), Btn::X) => "Y",
            (Some(_), Btn::X) => "X",
            (None, Btn::A) => "Enter",
            (None, Btn::B) => "Esc",
            (None, Btn::Y) => "Y",
            (None, Btn::Ls) => "←→",
            (None, Btn::Lb) => "PgUp",
            (None, Btn::Rb) => "PgDn",
            (Some(PadKind::PlayStation), Btn::A) => "✕",
            (Some(PadKind::PlayStation), Btn::B) => "○",
            (Some(PadKind::PlayStation), Btn::Y) => "△",
            (Some(PadKind::PlayStation), Btn::Ls) => "L",
            (Some(PadKind::PlayStation), Btn::Lb) => "L1",
            (Some(PadKind::PlayStation), Btn::Rb) => "R1",
            (Some(PadKind::Nintendo), Btn::A) => "B",
            (Some(PadKind::Nintendo), Btn::B) => "A",
            (Some(PadKind::Nintendo), Btn::Y) => "X",
            (Some(PadKind::Nintendo), Btn::Ls) => "L",
            (Some(PadKind::Nintendo), Btn::Lb) => "L",
            (Some(PadKind::Nintendo), Btn::Rb) => "R",
            (Some(_), Btn::A) => "A",
            (Some(_), Btn::B) => "B",
            (Some(_), Btn::Y) => "Y",
            (Some(_), Btn::Ls) => "LS",
            (Some(_), Btn::Lb) => "LB",
            (Some(_), Btn::Rb) => "RB",
            (_, Btn::Pages) => "",
        };
        s.to_owned()
    }

    /// What is under a point (design units).
    fn hit(&self, d: Point) -> Option<Hit> {
        if self.r.confirm.is_some() {
            let (_, yes, no) = Self::confirm_rects();
            return if yes.contains(d) {
                Some(Hit::ConfirmYes)
            } else if no.contains(d) {
                Some(Hit::ConfirmNo)
            } else {
                None
            };
        }
        if self.pill_rect().contains(d) {
            return Some(Hit::GlowPill);
        }
        match self.r.view {
            View::Circle => {
                for i in 0..RUNES.len() {
                    let at = Self::stone_center(i);
                    let rad = if i == self.r.focus { 38.0 } else { 30.0 };
                    // The stone and its label.
                    if d.distance(at) <= rad + 4.0 || Rectangle::new(Point::new(at.x - 60.0, at.y + rad), Size::new(120.0, 26.0)).contains(d) {
                        return Some(Hit::Stone(i));
                    }
                }
                (d.distance(CENTER) <= 110.0).then_some(Hit::Hub)
            }
            View::Book => {
                if Self::back_button().contains(d) {
                    return Some(Hit::BackButton);
                }
                if let Some(i) = (0..RUNES.len()).find(|&i| Self::rail_cell(i).contains(d)) {
                    return Some(Hit::Rail(i));
                }
                if let Some((prow, at)) = self.r.picker {
                    let n = super::rows_of(self.r.focus, self.r.sub).get(prow).map_or(0, |def| super::options(&self.app.ctx.config, &self.env, def.bind).len());
                    let start = Self::picker_window(at, n);
                    return (0..Self::PICKER_ROWS.min(n.saturating_sub(start))).find(|&s| Self::option_rect(s).contains(d)).map(|s| Hit::Option(start + s));
                }
                (0..super::rows_of(self.r.focus, self.r.sub).len()).find(|&i| Self::sub_row_rect(self.r.sub, i).contains(d)).map(Hit::Row)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Btn {
    A,
    B,
    X,
    /// The page-turn pair (LB/RB).
    Pages,
    Y,
    Ls,
    Lb,
    Rb,
}

/// An axis value as a percent of full tilt, with a real minus sign.
fn pct(v: i16) -> String {
    let p = (v as i32 * 100) / 32767;
    if p < 0 { format!("\u{2212}{} %", -p) } else { format!("+{p} %") }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stones_sit_on_the_ellipse_display_on_top_clockwise() {
        let top = Scene::stone_center(0);
        assert!((top.x - 640.0).abs() < 0.01 && (top.y - (372.0 - 205.0)).abs() < 0.01);
        let next = Scene::stone_center(1);
        assert!(next.x > 640.0, "clockwise: the second rune is to the right");
        let bottom = Scene::stone_center(5);
        assert!((bottom.y - (372.0 + 205.0)).abs() < 0.01);
        // No two stones (76 px focused) overlap.
        for i in 0..10 {
            for j in i + 1..10 {
                assert!(Scene::stone_center(i).distance(Scene::stone_center(j)) > 76.0, "{i} {j}");
            }
        }
    }

    #[test]
    fn fit_letterboxes_and_maps_back() {
        let f = Fit::of(Size::new(1920.0, 1200.0));
        assert!((f.s - 1.5).abs() < 1e-6);
        assert!((f.off.y - 60.0).abs() < 1e-3 && f.off.x.abs() < 1e-3);
        let p = f.to_design(Point::new(960.0, 60.0 + 372.0 * 1.5));
        assert!((p.x - 640.0).abs() < 1e-3 && (p.y - 372.0).abs() < 1e-3);
    }

    #[test]
    fn rail_and_rows_fit_on_the_page() {
        let last = Scene::rail_cell(9);
        assert!(Scene::rail_cell(0).y >= 84.0 && last.y + last.height <= HINT_TOP, "rail clears the hint bar");
        const { assert!(BOOK.y + BOOK.height <= HINT_TOP - 8.0, "book clears the hint bar") };
        let row = Scene::row_rect(5);
        assert!(row.y + row.height <= BOOK.y + BOOK.height - 40.0, "six rows leave room for the note");
        assert!(Scene::option_rect(Scene::PICKER_ROWS - 1).y + 56.0 <= BOOK.y + BOOK.height - 40.0);
        assert_eq!(Scene::picker_window(0, 10), 0);
        assert_eq!(Scene::picker_window(9, 10), 4);
        assert_eq!(Scene::picker_window(3, 3), 0);
    }
}

#[cfg(test)]
mod font_tests {
    use iced::advanced::graphics::text::cosmic_text as ct;

    /// The bundled fonts are the ones the text engine really uses for the
    /// families and weights the screen asks for (cosmic-text falls back to
    /// another font silently when the weight is not an exact match).
    #[test]
    fn bundled_fonts_are_used_at_the_weights_asked_for() {
        use iced::advanced::graphics::text::font_system;
        let mut fs = font_system().write().unwrap();
        for bytes in [
            include_bytes!("../../assets/fonts/Cinzel-Bold.ttf").as_slice(),
            include_bytes!("../../assets/fonts/CormorantGaramond-SemiBold.otf").as_slice(),
            include_bytes!("../../assets/fonts/CormorantGaramond-Italic.otf").as_slice(),
            include_bytes!("../../assets/fonts/Inter-Regular.ttf").as_slice(),
            include_bytes!("../../assets/fonts/Inter-Medium.ttf").as_slice(),
            include_bytes!("../../assets/fonts/Inter-SemiBold.ttf").as_slice(),
        ] {
            fs.load_font(std::borrow::Cow::Borrowed(bytes));
        }
        let raw = fs.raw();
        for font in [super::CINZEL, super::CORMORANT, super::CORMORANT_IT, super::INTER, super::INTER_MED, super::INTER_SEMI] {
            let iced::font::Family::Name(fam) = font.family else { panic!("named family") };
            let weight = match font.weight {
                iced::font::Weight::Bold => 700,
                iced::font::Weight::Semibold => 600,
                iced::font::Weight::Medium => 500,
                _ => 400,
            };
            let style = if font.style == iced::font::Style::Italic { ct::Style::Italic } else { ct::Style::Normal };
            let mut buf = ct::Buffer::new(raw, ct::Metrics::new(20.0, 24.0));
            let attrs = ct::Attrs::new().family(ct::Family::Name(fam)).weight(ct::Weight(weight)).style(style);
            buf.set_text(raw, "Rice HEARTH", &attrs, ct::Shaping::Advanced, None);
            buf.shape_until_scroll(raw, false);
            let used: Vec<String> = buf.layout_runs().flat_map(|r| r.glyphs.iter().map(|g| g.font_id).collect::<Vec<_>>()).filter_map(|id| raw.db().face(id).map(|f| f.families[0].0.clone())).collect();
            assert!(!used.is_empty() && used.iter().all(|u| u == fam), "{fam} {weight}: shaped with {used:?}");
        }
    }
}

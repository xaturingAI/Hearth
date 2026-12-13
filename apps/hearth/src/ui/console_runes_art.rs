//! Pictures for the Settings screen ("Hearth Runes") that the canvas cannot
//! draw itself: blurred glyph glows, soft halos, embers and the radial
//! background. Each is rendered once on the CPU with tiny-skia, blurred
//! with a separable Gaussian (three box passes) and cached by the caller;
//! the screen only animates their opacity, so nothing is blurred per frame.

/// One piece of a rune glyph on the 40×40 grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Close,
}

/// Parses the glyph paths of the spec: absolute `M x y`, `L x y`, `H x`,
/// `V y` and `Z`. Anything else is an error (glyphs stay simple strokes).
pub fn parse_path(d: &str) -> Result<Vec<Seg>, String> {
    let mut out = Vec::new();
    let mut toks = d.split_whitespace().peekable();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let num = |t: Option<&str>| -> Result<f32, String> {
        let t = t.ok_or("path ends in the middle of a command")?;
        t.parse::<f32>().map_err(|_| format!("{t:?} is not a number"))
    };
    while let Some(t) = toks.next() {
        let (cmd, rest) = t.split_at(1);
        // "M20" and "M 20" are both fine.
        let first = if rest.is_empty() { None } else { Some(rest) };
        let arg = |toks: &mut std::iter::Peekable<std::str::SplitWhitespace>, first: &mut Option<&str>| -> Result<f32, String> {
            match first.take() {
                Some(v) => num(Some(v)),
                None => num(toks.next()),
            }
        };
        let mut first = first;
        match cmd {
            "M" => {
                x = arg(&mut toks, &mut first)?;
                y = arg(&mut toks, &mut first)?;
                out.push(Seg::Move(x, y));
            }
            "L" => {
                x = arg(&mut toks, &mut first)?;
                y = arg(&mut toks, &mut first)?;
                out.push(Seg::Line(x, y));
            }
            "H" => {
                x = arg(&mut toks, &mut first)?;
                out.push(Seg::Line(x, y));
            }
            "V" => {
                y = arg(&mut toks, &mut first)?;
                out.push(Seg::Line(x, y));
            }
            "Z" | "z" => out.push(Seg::Close),
            c => return Err(format!("path command {c:?} is not supported (M L H V Z)")),
        }
    }
    if !matches!(out.first(), Some(Seg::Move(..))) {
        return Err("a glyph path starts with M".into());
    }
    Ok(out)
}

/// A straight RGBA picture (not premultiplied), ready for an image handle.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Linear colour 0..1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

/// Coverage mask of the glyph stroked at `px` pixels for the 40-unit grid,
/// with `pad` pixels of room on each side.
fn glyph_mask(segs: &[Seg], px: f32, stroke: f32, pad: u32) -> (Vec<f32>, u32, u32) {
    let side = px.ceil() as u32 + 2 * pad;
    let mut pb = tiny_skia::PathBuilder::new();
    let k = px / 40.0;
    let off = pad as f32;
    for s in segs {
        match *s {
            Seg::Move(x, y) => pb.move_to(off + x * k, off + y * k),
            Seg::Line(x, y) => pb.line_to(off + x * k, off + y * k),
            Seg::Close => pb.close(),
        }
    }
    let mut mask = vec![0.0; (side * side) as usize];
    let (Some(path), Some(mut pm)) = (pb.finish(), tiny_skia::Pixmap::new(side, side)) else { return (mask, side, side) };
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    let stroke = tiny_skia::Stroke { width: stroke * k, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..tiny_skia::Stroke::default() };
    pm.stroke_path(&path, &paint, &stroke, tiny_skia::Transform::identity(), None);
    for (m, p) in mask.iter_mut().zip(pm.pixels()) {
        *m = p.alpha() as f32 / 255.0;
    }
    (mask, side, side)
}

/// Box blur widths whose three passes approximate a Gaussian of `sigma`.
fn boxes(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let ideal = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m = ((12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n) / (-4.0 * wl as f32 - 4.0)).round() as i32;
    let mut out = [0usize; 3];
    for (i, o) in out.iter_mut().enumerate() {
        *o = if (i as i32) < m { wl as usize } else { wu as usize };
    }
    out
}

fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let at = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    let norm = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut acc = 0.0f32;
        // Outside the picture counts as empty.
        for i in 0..=r.min(len - 1) {
            acc += src[at(line, i)];
        }
        for i in 0..len {
            dst[at(line, i)] = acc * norm;
            if i + r + 1 < len {
                acc += src[at(line, i + r + 1)];
            }
            if i >= r {
                acc -= src[at(line, i - r)];
            }
        }
    }
}

/// Gaussian blur of a coverage mask (separable, three box passes).
pub fn blur(mask: &mut [f32], w: u32, h: u32, sigma: f32) {
    if sigma < 0.3 || w == 0 || h == 0 {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    let mut tmp = vec![0.0f32; mask.len()];
    for b in boxes(sigma) {
        let r = (b - 1) / 2;
        box_pass(mask, &mut tmp, w, h, r, true);
        box_pass(&tmp, mask, w, h, r, false);
    }
}

fn to_sprite(alpha: &[f32], w: u32, h: u32, c: Rgb) -> Sprite {
    let mut rgba = Vec::with_capacity(alpha.len() * 4);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for &a in alpha {
        rgba.extend_from_slice(&[byte(c.r), byte(c.g), byte(c.b), byte(a)]);
    }
    Sprite { width: w, height: h, rgba }
}

/// The glow of a glyph: two blurred copies (radii `r1`, `r2` in pixels, at
/// `a1`/`a2` strength) added together. Returns the sprite and the padding
/// (pixels) around the glyph box, so the caller can place it.
pub fn glyph_glow(segs: &[Seg], px: f32, stroke: f32, (r1, a1): (f32, f32), (r2, a2): (f32, f32), c: Rgb) -> (Sprite, u32) {
    let pad = (r1.max(r2) * 2.2).ceil() as u32 + 2;
    let (mask, w, h) = glyph_mask(segs, px, stroke, pad);
    let mut near = mask.clone();
    blur(&mut near, w, h, r1 / 2.0);
    let mut far = mask;
    blur(&mut far, w, h, r2 / 2.0);
    // Blurring spreads a thin stroke thin; lift it so the glow reads.
    let lift = 2.4;
    let alpha: Vec<f32> = near.iter().zip(&far).map(|(n, f)| (n * a1 * lift + f * a2 * lift).min(1.0)).collect();
    (to_sprite(&alpha, w, h, c), pad)
}

/// A soft round glow: a disc of `radius` pixels blurred by `spread`, at
/// `strength` opacity. Returns the sprite and its half size.
pub fn halo(radius: f32, spread: f32, strength: f32, c: Rgb) -> (Sprite, f32) {
    let half = (radius + spread * 2.2).ceil() + 2.0;
    let side = (half * 2.0) as u32;
    let mut mask = vec![0.0f32; (side * side) as usize];
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let d = (dx * dx + dy * dy).sqrt();
            mask[(y * side + x) as usize] = (radius + 0.5 - d).clamp(0.0, 1.0);
        }
    }
    blur(&mut mask, side, side, spread / 2.0);
    for m in &mut mask {
        *m *= strength;
    }
    (to_sprite(&mask, side, side, c), half)
}

/// A radial gradient picture of `w`×`h` (small; the screen scales it up,
/// which keeps a smooth gradient smooth). `stops` are (offset 0..1 of the
/// farthest corner distance, colour, alpha); centre at (`cx`, `cy`) 0..1.
pub fn radial(w: u32, h: u32, cx: f32, cy: f32, radius: f32, stops: &[(f32, Rgb, f32)]) -> Sprite {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..h {
        for x in 0..w {
            // Normalised both ways: an ellipse on a wide picture, as CSS
            // draws a radial gradient by default.
            let (dx, dy) = ((x as f32 + 0.5) / w as f32 - cx, (y as f32 + 0.5) / h as f32 - cy);
            let t = ((dx * dx + dy * dy).sqrt() / radius).clamp(0.0, 1.0);
            let (c, a) = sample(stops, t);
            rgba.extend_from_slice(&[byte(c.r), byte(c.g), byte(c.b), byte(a)]);
        }
    }
    Sprite { width: w, height: h, rgba }
}

fn sample(stops: &[(f32, Rgb, f32)], t: f32) -> (Rgb, f32) {
    let Some(first) = stops.first() else { return (Rgb { r: 0.0, g: 0.0, b: 0.0 }, 0.0) };
    if t <= first.0 {
        return (first.1, first.2);
    }
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= b.0 {
            let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 1.0 };
            let mix = |p: f32, q: f32| p + (q - p) * k;
            return (Rgb { r: mix(a.1.r, b.1.r), g: mix(a.1.g, b.1.g), b: mix(a.1.b, b.1.b) }, mix(a.2, b.2));
        }
    }
    let last = stops[stops.len() - 1];
    (last.1, last.2)
}

/// A blurred rounded-rectangle shadow (`w`×`h` box, `blur` pixels), with
/// `pad` pixels around it.
pub fn shadow(w: u32, h: u32, radius: f32, blur_px: f32, strength: f32) -> (Sprite, u32) {
    let pad = (blur_px * 2.2).ceil() as u32 + 2;
    let (sw, sh) = (w + 2 * pad, h + 2 * pad);
    let mut mask = vec![0.0f32; (sw * sh) as usize];
    if let (Some(mut pm), Some(rect)) = (tiny_skia::Pixmap::new(sw, sh), tiny_skia::Rect::from_xywh(pad as f32, pad as f32, w as f32, h as f32)) {
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(0, 0, 0, 255);
        paint.anti_alias = true;
        let path = rounded(rect, radius);
        if let Some(path) = path {
            pm.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        }
        for (m, p) in mask.iter_mut().zip(pm.pixels()) {
            *m = p.alpha() as f32 / 255.0;
        }
    }
    blur(&mut mask, sw, sh, blur_px / 2.0);
    for m in &mut mask {
        *m *= strength;
    }
    (to_sprite(&mask, sw, sh, Rgb { r: 0.0, g: 0.0, b: 0.0 }), pad)
}

fn rounded(r: tiny_skia::Rect, rad: f32) -> Option<tiny_skia::Path> {
    let rad = rad.min(r.width() / 2.0).min(r.height() / 2.0);
    let (x0, y0, x1, y1) = (r.left(), r.top(), r.right(), r.bottom());
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(x0 + rad, y0);
    pb.line_to(x1 - rad, y0);
    pb.quad_to(x1, y0, x1, y0 + rad);
    pb.line_to(x1, y1 - rad);
    pb.quad_to(x1, y1, x1 - rad, y1);
    pb.line_to(x0 + rad, y1);
    pb.quad_to(x0, y1, x0, y1 - rad);
    pb.line_to(x0, y0 + rad);
    pb.quad_to(x0, y0, x0 + rad, y0);
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_parse() {
        let s = parse_path("M20 4 L32 20 L20 36 L8 20 Z M20 4 V36").unwrap();
        assert_eq!(s.len(), 7);
        assert_eq!(s[5], Seg::Move(20.0, 4.0));
        assert_eq!(s[6], Seg::Line(20.0, 36.0), "V keeps x");
        assert_eq!(parse_path("M14 5 H26").unwrap()[1], Seg::Line(26.0, 5.0), "H keeps y");
        assert!(parse_path("C1 2 3 4").is_err());
        assert!(parse_path("L1 2").is_err(), "must start with M");
        assert!(parse_path("M1").is_err());
    }

    #[test]
    fn blur_keeps_mass_and_spreads() {
        let (w, h) = (41u32, 41u32);
        let mut m = vec![0.0f32; (w * h) as usize];
        m[(20 * w + 20) as usize] = 1.0;
        blur(&mut m, w, h, 4.0);
        let sum: f32 = m.iter().sum();
        assert!((sum - 1.0).abs() < 0.02, "mass {sum}");
        assert!(m[(20 * w + 20) as usize] < 0.1, "peak spread out");
        assert!(m[(20 * w + 26) as usize] > 0.0, "reaches 6 px");
        // Symmetric.
        assert!((m[(20 * w + 15) as usize] - m[(20 * w + 25) as usize]).abs() < 1e-4);
    }

    #[test]
    fn glow_sprite_is_padded_and_coloured() {
        let segs = parse_path("M20 4 V36").unwrap();
        let ember = Rgb { r: 1.0, g: 0.6, b: 0.24 };
        let (s, pad) = glyph_glow(&segs, 34.0, 2.6, (4.0, 0.9), (13.0, 0.6), ember);
        assert_eq!(s.width, 34 + 2 * pad);
        assert_eq!(s.rgba.len() as u32, s.width * s.height * 4);
        // Glow on the stroke, nothing in the far corner.
        let centre = ((s.height / 2) * s.width + s.width / 2) as usize * 4;
        assert!(s.rgba[centre + 3] > 100);
        assert_eq!(s.rgba[3], 0);
        assert_eq!(s.rgba[centre], 255, "ember red");
    }

    #[test]
    fn radial_goes_from_inner_to_outer() {
        let a = Rgb { r: 1.0, g: 0.0, b: 0.0 };
        let b = Rgb { r: 0.0, g: 0.0, b: 1.0 };
        let s = radial(20, 20, 0.5, 0.5, 0.7, &[(0.0, a, 1.0), (1.0, b, 1.0)]);
        let px = |x: u32, y: u32| &s.rgba[((y * 20 + x) * 4) as usize..][..4];
        assert!(px(10, 10)[0] > 240);
        assert!(px(0, 0)[2] > px(10, 10)[2]);
    }
}

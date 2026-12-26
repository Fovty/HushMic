// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! Draws what egui hands over with the processor alone, for a window without
//! OpenGL (`software`). Colors come out as egui's shaders mix them:
//! premultiplied, in gamma space, smooth ones with the same fine noise
//! against banding.

use eframe::egui::epaint::textures::{TextureFilter, TextureWrapMode, TexturesDelta};
use eframe::egui::epaint::{ClippedPrimitive, ImageData, ImageDelta, Mesh, Primitive, Vertex};
use eframe::egui::{Color32, Rect, TextureId};
use std::array::from_fn;
use std::collections::HashMap;
use std::ops::Range;

/// Rows that are drawn again together, once something in them changed.
const BAND: usize = 16;
/// The noise repeats after so many pixels, in both directions.
const NOISE: usize = 64;

/// The picture, and what the next one needs to know about it.
pub struct Raster {
    size: [usize; 2],
    /// 0x00RRGGBB, the top row first.
    px: Vec<u32>,
    /// What each band shows, as a hash.
    shows: Vec<u64>,
    textures: HashMap<TextureId, Texture>,
    uploads: u64,
    noise: Vec<f32>,
}

impl Raster {
    pub fn new() -> Raster {
        // egui's dither_interleaved()
        let noise = |i: usize| {
            let (x, y) = ((i % NOISE) as f32 + 0.5, (i / NOISE) as f32 + 0.5);
            let n = (52.982_92 * (0.067_110_56 * x + 0.005_837_15 * y).fract()).fract();
            (n - 0.5) * 0.95
        };
        Raster {
            size: [0, 0],
            px: Vec::new(),
            shows: Vec::new(),
            textures: HashMap::new(),
            uploads: 0,
            noise: (0..NOISE * NOISE).map(noise).collect(),
        }
    }

    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    /// The pixels of some rows.
    pub fn rows(&self, rows: Range<usize>) -> &[u32] {
        &self.px[rows.start * self.size[0]..rows.end * self.size[0]]
    }

    /// Draw a frame, `scale` pixels to a point, on black. Says which rows
    /// are new.
    pub fn draw(
        &mut self,
        size: [usize; 2],
        scale: f32,
        shapes: &[ClippedPrimitive],
        textures: &TexturesDelta,
    ) -> Vec<Range<usize>> {
        for (id, delta) in &textures.set {
            self.upload(*id, delta);
        }
        if self.size != size {
            self.size = size;
            self.px = vec![0; size[0] * size[1]];
            self.shows = vec![0; size[1].div_ceil(BAND)];
        }
        let pieces: Vec<Piece> = shapes
            .iter()
            .filter_map(|shape| Piece::new(shape, size, scale, &self.textures))
            .collect();

        let mut shows = vec![mix(1, scale.to_bits().into()); self.shows.len()];
        for piece in &pieces {
            for triangle in piece.triangles() {
                let rows = triangle.rows(&piece.clip);
                if !rows.is_empty() {
                    let look = piece.look(&triangle);
                    for band in &mut shows[rows.start / BAND..=(rows.end - 1) / BAND] {
                        *band = mix(*band, look);
                    }
                }
            }
        }
        let changed: Vec<bool> = shows.iter().zip(&self.shows).map(|(a, b)| a != b).collect();
        self.shows = shows;
        let changed_rows = joined(&changed, size[1]);
        for rows in &changed_rows {
            self.px[rows.start * size[0]..rows.end * size[0]].fill(0);
        }
        for piece in &pieces {
            for triangle in piece.triangles() {
                triangle.fill(&mut self.px, size[0], piece, &changed, &self.noise);
            }
        }
        for id in &textures.free {
            self.textures.remove(id);
        }
        changed_rows
    }

    fn upload(&mut self, id: TextureId, delta: &ImageDelta) {
        let ImageData::Color(image) = &delta.image;
        let [w, h] = image.size;
        self.uploads += 1;
        let texture = match delta.pos {
            None => self.textures.entry(id).insert_entry(Texture {
                size: image.size,
                px: vec![0; w * h],
                smooth: true,
                wrap: TextureWrapMode::default(),
                version: 0,
            }),
            // a patch for a texture nobody made
            Some(_) => match self.textures.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => e,
                std::collections::hash_map::Entry::Vacant(_) => return,
            },
        }
        .into_mut();
        texture.smooth = delta.options.magnification == TextureFilter::Linear;
        texture.wrap = delta.options.wrap_mode;
        texture.version = self.uploads;
        let [x, y] = delta.pos.unwrap_or_default();
        if w == 0 || x + w > texture.size[0] || y + h > texture.size[1] {
            return;
        }
        for (i, from) in image.pixels.chunks_exact(w).enumerate() {
            let to = (y + i) * texture.size[0] + x;
            for (to, from) in texture.px[to..to + w].iter_mut().zip(from) {
                *to = packed(*from);
            }
        }
    }
}

/// Bands next to each other as one range of rows.
fn joined(changed: &[bool], height: usize) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = Vec::new();
    for (band, _) in changed.iter().enumerate().filter(|(_, c)| **c) {
        let rows = band * BAND..((band + 1) * BAND).min(height);
        match all.last_mut() {
            Some(last) if last.end == rows.start => last.end = rows.end,
            _ => all.push(rows),
        }
    }
    all
}

fn mix(hash: u64, value: u64) -> u64 {
    let x = (hash ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^ (x >> 29)
}

struct Texture {
    size: [usize; 2],
    /// 0xAARRGGBB, premultiplied.
    px: Vec<u32>,
    smooth: bool,
    wrap: TextureWrapMode,
    /// Which upload it got last.
    version: u64,
}

impl Texture {
    /// Which of `n` texels in a row or column stands at `i`.
    fn wrapped(&self, i: i32, n: usize) -> usize {
        let n = n as i32;
        if (0..n).contains(&i) {
            return i as usize;
        }
        let i = match self.wrap {
            TextureWrapMode::ClampToEdge => i.clamp(0, n - 1),
            TextureWrapMode::Repeat => i.rem_euclid(n),
            TextureWrapMode::MirroredRepeat => {
                let i = i.rem_euclid(2 * n);
                i.min(2 * n - 1 - i)
            }
        };
        i as usize
    }

    /// The texels where these columns and rows meet, row by row.
    fn texels<const N: usize>(&self, x: [i32; N], y: [i32; N]) -> [[[f32; 4]; N]; N] {
        let [w, h] = self.size;
        let x = x.map(|x| self.wrapped(x, w));
        y.map(|y| {
            let y = self.wrapped(y, h) * w;
            x.map(|x| channels(self.px[y + x]))
        })
    }

    /// The color at a place given in texels. `last` holds the texels of the
    /// place before: pixels next to each other mostly lie between the same
    /// ones. (The call alone would be a sixth of the time.)
    #[inline(always)]
    fn sample(&self, [u, v]: [f32; 2], last: &mut Between) -> [f32; 4] {
        if !self.smooth {
            return self.texels([floor(u)], [floor(v)])[0][0];
        }
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (floor(u), floor(v));
        if last.at != Some([x, y]) {
            last.at = Some([x, y]);
            last.texels = self.texels([x, x + 1], [y, y + 1]);
        }
        let (right, down) = (u - x as f32, v - y as f32);
        let [[a, b], [c, d]] = &last.texels;
        from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * right;
            let bottom = c[i] + (d[i] - c[i]) * right;
            top + (bottom - top) * down
        })
    }
}

/// The four texels around a place.
#[derive(Default)]
struct Between {
    at: Option<[i32; 2]>,
    texels: [[[f32; 4]; 2]; 2],
}

/// `f32::floor` is a call into a library on the processors we build for.
fn floor(v: f32) -> i32 {
    let i = v as i32;
    i - i32::from(v < i as f32)
}

fn packed(color: Color32) -> u32 {
    let [r, g, b, a] = color.to_array();
    u32::from_be_bytes([a, r, g, b])
}

/// Red, green, blue and alpha, 0 to 255.
fn channels(packed: u32) -> [f32; 4] {
    let [a, r, g, b] = packed.to_be_bytes();
    [r, g, b, a].map(f32::from)
}

/// One of egui's shapes, with the pixels it may touch.
struct Piece<'a> {
    mesh: &'a Mesh,
    clip: [Range<usize>; 2],
    scale: f32,
    texture: &'a Texture,
}

impl<'a> Piece<'a> {
    fn new(
        shape: &'a ClippedPrimitive,
        size: [usize; 2],
        scale: f32,
        textures: &'a HashMap<TextureId, Texture>,
    ) -> Option<Piece<'a>> {
        let Primitive::Mesh(mesh) = &shape.primitive else {
            return None;
        };
        Some(Piece {
            mesh,
            clip: clip(shape.clip_rect, size, scale),
            scale,
            texture: textures
                .get(&mesh.texture_id)
                .filter(|t| !t.px.is_empty())?,
        })
    }

    fn triangles(&self) -> impl Iterator<Item = Triangle> + '_ {
        let (triangles, _) = self.mesh.indices.as_chunks::<3>();
        triangles.iter().filter_map(|[a, b, c]| {
            let corner = |i: &u32| self.mesh.vertices.get(*i as usize);
            let corners = [corner(a)?, corner(b)?, corner(c)?];
            Some(Triangle {
                at: corners.map(|v| [v.pos.x * self.scale, v.pos.y * self.scale]),
                corners: corners.map(|v| *v),
            })
        })
    }

    /// A hash of all that a triangle's pixels come from.
    fn look(&self, triangle: &Triangle) -> u64 {
        let pair = |a: f32, b: f32| u64::from(a.to_bits()) << 32 | u64::from(b.to_bits());
        let mut hash = mix(self.texture.version, self.clip[0].start as u64);
        for edge in [self.clip[0].end, self.clip[1].start, self.clip[1].end] {
            hash = mix(hash, edge as u64);
        }
        for v in &triangle.corners {
            hash = mix(hash, pair(v.pos.x, v.pos.y));
            hash = mix(hash, pair(v.uv.x, v.uv.y));
            hash = mix(hash, packed(v.color).into());
        }
        hash
    }
}

/// The pixels a shape may touch, rounded as egui's OpenGL painter does it.
fn clip(rect: Rect, size: [usize; 2], scale: f32) -> [Range<usize>; 2] {
    // from f32 to usize: nothing below zero
    let edge = |v: f32, max: usize| ((v * scale).round() as usize).min(max);
    [
        edge(rect.min.x, size[0])..edge(rect.max.x, size[0]),
        edge(rect.min.y, size[1])..edge(rect.max.y, size[1]),
    ]
}

/// The first pixel whose middle is not before `v`.
fn first(v: f32) -> usize {
    (v - 0.5).ceil() as usize
}

struct Triangle {
    /// The corners in pixels.
    at: [[f32; 2]; 3],
    corners: [Vertex; 3],
}

impl Triangle {
    fn rows(&self, clip: &[Range<usize>; 2]) -> Range<usize> {
        let [a, b, c] = self.at.map(|p| p[1]);
        first(a.min(b).min(c)).max(clip[1].start)..first(a.max(b).max(c)).min(clip[1].end)
    }

    /// Draw it in the changed bands. A pixel belongs to it when its middle
    /// does, so triangles side by side share no pixel and leave none out.
    fn fill(&self, px: &mut [u32], width: usize, piece: &Piece, changed: &[bool], noise: &[f32]) {
        let rows = self.rows(&piece.clip);
        let mut rows = rows.filter(|y| changed[y / BAND]).peekable();
        if rows.peek().is_none() {
            return;
        }
        let [a, b, c] = self.at;
        let edges = [Edge::new(a, b), Edge::new(b, c), Edge::new(c, a)];
        let shade = Shade::new(self, piece.texture);
        for y in rows {
            let middle = y as f32 + 0.5;
            let mut crossed = edges.iter().filter_map(|e| e.at(middle));
            let (Some(a), Some(b)) = (crossed.next(), crossed.next()) else {
                continue;
            };
            let from = first(a.min(b)).max(piece.clip[0].start);
            let to = first(a.max(b)).min(piece.clip[0].end);
            if from < to {
                let noise = &noise[y % NOISE * NOISE..][..NOISE];
                shade.row(&mut px[y * width + from..y * width + to], from, y, noise);
            }
        }
    }
}

/// An edge, from its upper end down.
struct Edge {
    top: f32,
    bottom: f32,
    x: f32,
    slope: f32,
}

impl Edge {
    /// Two triangles with this edge in common get the very same one.
    fn new(a: [f32; 2], b: [f32; 2]) -> Edge {
        let (a, b) = if (a[1], a[0]) <= (b[1], b[0]) {
            (a, b)
        } else {
            (b, a)
        };
        Edge {
            top: a[1],
            bottom: b[1],
            x: a[0],
            slope: (b[0] - a[0]) / (b[1] - a[1]),
        }
    }

    fn at(&self, y: f32) -> Option<f32> {
        (self.top <= y && y < self.bottom).then_some(self.x + (y - self.top) * self.slope)
    }
}

/// Values that run evenly over a triangle.
struct Slope<const N: usize> {
    from: [f32; 2],
    value: [f32; N],
    right: [f32; N],
    down: [f32; N],
}

impl<const N: usize> Slope<N> {
    fn new(at: &[[f32; 2]; 3], values: [[f32; N]; 3]) -> Slope<N> {
        let [a, b, c] = at;
        let (b, c) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
        let area = b[0] * c[1] - c[0] * b[1];
        let part = if area == 0.0 { 0.0 } else { 1.0 / area };
        let [of_a, of_b, of_c] = values;
        Slope {
            from: *a,
            value: of_a,
            right: from_fn(|i| ((of_b[i] - of_a[i]) * c[1] - (of_c[i] - of_a[i]) * b[1]) * part),
            down: from_fn(|i| ((of_c[i] - of_a[i]) * b[0] - (of_b[i] - of_a[i]) * c[0]) * part),
        }
    }

    /// The values in the middle of a pixel.
    fn at(&self, x: usize, y: usize) -> [f32; N] {
        let (x, y) = (x as f32 + 0.5 - self.from[0], y as f32 + 0.5 - self.from[1]);
        from_fn(|i| self.value[i] + self.right[i] * x + self.down[i] * y)
    }

    fn step(&self, values: &mut [f32; N]) {
        for (value, right) in values.iter_mut().zip(self.right) {
            *value += right;
        }
    }
}

/// How a triangle's pixels get their color.
enum Shade<'a> {
    /// All the same.
    Plain(u32),
    /// From corner to corner.
    Smooth { color: Slope<4>, opaque: bool },
    /// A picture, mostly a letter, in a color.
    Picture {
        texture: &'a Texture,
        /// The place in the picture, in texels.
        place: Slope<2>,
        color: Slope<4>,
    },
}

impl<'a> Shade<'a> {
    fn new(triangle: &Triangle, texture: &'a Texture) -> Shade<'a> {
        let [a, b, c] = &triangle.corners;
        let [w, h] = texture.size.map(|n| n as f32);
        let place = |v: &Vertex| [v.uv.x * w, v.uv.y * h];
        let color = |tint: [f32; 4]| {
            Slope::new(
                &triangle.at,
                [a, b, c].map(|v| {
                    let color = channels(packed(v.color));
                    from_fn(|i| color[i] * tint[i] / 255.0)
                }),
            )
        };
        if a.uv != b.uv || b.uv != c.uv {
            return Shade::Picture {
                texture,
                place: Slope::new(&triangle.at, [place(a), place(b), place(c)]),
                color: color([1.0; 4]),
            };
        }
        // one texel for all: the white one, for everything but pictures
        let tint = texture.sample(place(a), &mut Between::default());
        if a.color == b.color && b.color == c.color {
            let [r, g, b, a] = color(tint).value.map(|c| (c + 0.5) as u32);
            return Shade::Plain(a << 24 | r << 16 | g << 8 | b);
        }
        Shade::Smooth {
            color: color(tint),
            opaque: tint[3] == 255.0 && [a, b, c].iter().all(|v| v.color.is_opaque()),
        }
    }

    /// Color the pixels from (`x`, `y`) on.
    fn row(&self, row: &mut [u32], x: usize, y: usize, noise: &[f32]) {
        let noise = noise.iter().cycle().skip(x % NOISE);
        match self {
            Shade::Plain(0) => {}
            Shade::Plain(color) if color >> 24 == 255 => row.fill(color & 0xff_ffff),
            Shade::Plain(color) => row.iter_mut().for_each(|px| *px = over(*color, *px)),
            Shade::Smooth { color, opaque } => {
                let mut c = color.at(x, y);
                for (px, noise) in row.iter_mut().zip(noise) {
                    *px = if *opaque {
                        rounded(c, *noise)
                    } else {
                        laid(c, *noise, *px)
                    };
                    color.step(&mut c);
                }
            }
            Shade::Picture {
                texture,
                place,
                color,
            } => {
                let (mut at, mut c) = (place.at(x, y), color.at(x, y));
                if color.right == [0.0; 4] && color.down == [0.0; 4] {
                    if let Some(texels) = texture.straight(at, place, row.len()) {
                        let tint = c.map(|c| (c * 255.0 + 0.5) as u32);
                        for (px, texel) in row.iter_mut().zip(texels) {
                            if *texel != 0 {
                                *px = over(tinted(*texel, tint), *px);
                            }
                        }
                        return;
                    }
                }
                let mut last = Between::default();
                for (px, noise) in row.iter_mut().zip(noise) {
                    let texel = texture.sample(at, &mut last);
                    *px = laid(from_fn(|i| c[i] * texel[i]), *noise, *px);
                    place.step(&mut at);
                    color.step(&mut c);
                }
            }
        }
    }
}

impl Texture {
    /// The texels of a row, where each lies on a pixel of its own: most
    /// letters.
    fn straight(&self, at: [f32; 2], place: &Slope<2>, len: usize) -> Option<&[u32]> {
        const NEAR: f32 = 0.02;
        let [x, y] = at.map(|v| (v - 0.5).round());
        let on = (at[0] - 0.5 - x).abs() < NEAR && (at[1] - 0.5 - y).abs() < NEAR;
        let even = (place.right[0] - 1.0).abs() * (len as f32) < NEAR
            && place.right[1].abs() * (len as f32) < NEAR;
        if !on || !even || x < 0.0 || y < 0.0 {
            return None;
        }
        let (x, y) = (x as usize, y as usize);
        if x + len > self.size[0] || y >= self.size[1] {
            return None;
        }
        self.px
            .get(y * self.size[0] + x..y * self.size[0] + x + len)
    }
}

/// `a * b / 255`, rounded.
fn part(a: u32, b: u32) -> u32 {
    let x = a * b + 128;
    (x + (x >> 8)) >> 8
}

/// A texel in a color.
fn tinted(texel: u32, [r, g, b, a]: [u32; 4]) -> u32 {
    let channel = |shift: u32, by: u32| part(texel >> shift & 255, by) << shift;
    channel(24, a) | channel(16, r) | channel(8, g) | channel(0, b)
}

/// A color laid over a pixel. One without alpha only adds its light.
fn over(color: u32, px: u32) -> u32 {
    let rest = 255 - (color >> 24);
    // red and blue in one go
    let x = (px & 0xff_00ff) * rest + 0x80_0080;
    let red_blue = (color & 0xff_00ff) + ((x + (x >> 8 & 0xff_00ff)) >> 8 & 0xff_00ff);
    let green = (color >> 8 & 255) + part(px >> 8 & 255, rest);
    // full is full
    let past = red_blue & 0x100_0100;
    ((red_blue | (past - (past >> 8))) & 0xff_00ff) | green.min(255) << 8
}

/// [`over`] for colors between the steps of 8 bits.
fn laid(color: [f32; 4], noise: f32, px: u32) -> u32 {
    let (rest, px) = (1.0 - color[3] * (1.0 / 255.0), channels(px));
    rounded(from_fn(|i| color[i] + px[i] * rest), noise)
}

fn rounded(color: [f32; 4], noise: f32) -> u32 {
    // from here on a step of f32 is 1: adding it rounds, and the lowest
    // byte is the number
    const WHOLE: f32 = 8_388_608.0;
    let [r, g, b, _] = color.map(|c| ((c + noise).clamp(0.0, 255.0) + WHOLE).to_bits() & 255);
    r << 16 | g << 8 | b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appstate::mock::{self, Scenario};
    use crate::appstate::Page;
    use crate::pages::Pages;
    use crate::window::link::Link;
    use eframe::egui::epaint::ColorImage;
    use eframe::egui::{self, pos2, vec2, TextureOptions};

    const SIZE: [usize; 2] = [64, 48];
    const HALF: Color32 = Color32::from_rgba_premultiplied(100, 50, 0, 128);

    fn everywhere() -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 1000.0))
    }

    /// The white texture egui's plain shapes use, and `more`.
    fn textures(more: Vec<(TextureId, ImageDelta)>) -> TexturesDelta {
        let white = ColorImage::filled([4, 4], Color32::WHITE);
        let mut set = vec![(
            TextureId::default(),
            ImageDelta::full(white, TextureOptions::LINEAR),
        )];
        set.extend(more);
        TexturesDelta { set, free: vec![] }
    }

    fn drawn(clip_rect: Rect, mesh: Mesh) -> Raster {
        let mut raster = Raster::new();
        let shape = ClippedPrimitive {
            clip_rect,
            primitive: Primitive::Mesh(mesh),
        };
        raster.draw(SIZE, 1.0, &[shape], &textures(vec![]));
        assert_eq!(raster.size(), SIZE);
        raster
    }

    fn px(raster: &Raster, x: usize, y: usize) -> u32 {
        raster.rows(y..y + 1)[x]
    }

    fn quad(rect: Rect, color: Color32) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(rect, color);
        mesh
    }

    #[test]
    fn a_rect_covers_its_pixels_once() {
        let rect = Rect::from_min_max(pos2(3.0, 5.0), pos2(20.0, 9.0));
        let raster = drawn(everywhere(), quad(rect, HALF));
        for y in 0..SIZE[1] {
            for x in 0..SIZE[0] {
                let inside = (3..20).contains(&x) && (5..9).contains(&y);
                let want = if inside { 0x64_3200 } else { 0 };
                assert_eq!(px(&raster, x, y), want, "{x} {y}");
            }
        }
    }

    /// Triangles that meet in crooked corners: every pixel gets exactly one.
    #[test]
    fn neighbors_share_no_pixel_and_leave_none_out() {
        let (columns, rows) = (17, 13);
        let mut seed = 7u32;
        let mut wobble = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 / 65_536.0 * 3.0 - 1.5
        };
        let mut mesh = Mesh::default();
        for row in 0..rows {
            for column in 0..columns {
                let edge = row == 0 || column == 0 || row == rows - 1 || column == columns - 1;
                let (dx, dy) = if edge {
                    (0.0, 0.0)
                } else {
                    (wobble(), wobble())
                };
                mesh.colored_vertex(pos2(column as f32 * 4.0 + dx, row as f32 * 4.0 + dy), HALF);
            }
        }
        for row in 0..rows - 1 {
            for column in 0..columns - 1 {
                let i = row * columns + column;
                mesh.add_triangle(i, i + 1, i + columns);
                mesh.add_triangle(i + columns, i + columns + 1, i + 1);
            }
        }
        let raster = drawn(everywhere(), mesh);
        assert!(raster.rows(0..SIZE[1]).iter().all(|px| *px == 0x64_3200));
    }

    #[test]
    fn nothing_is_drawn_outside_the_clip() {
        let clip = Rect::from_min_max(pos2(10.4, -5.0), pos2(20.6, 7.5));
        let raster = drawn(clip, quad(everywhere(), Color32::WHITE));
        for (x, y, lit) in [
            (9, 0, false),
            (10, 0, true),
            (20, 7, true),
            (21, 7, false),
            (20, 8, false),
        ] {
            assert_eq!(px(&raster, x, y) != 0, lit, "{x} {y}");
        }
    }

    #[test]
    fn colors_add_up_to_white_and_no_further() {
        assert_eq!(over(0xff_12_34_56, 0x99_9999), 0x12_3456);
        assert_eq!(over(0, 0x12_3456), 0x12_3456);
        // light only
        assert_eq!(over(0x00_80_10_ff, 0x90_2001), 0xff_30ff);
        assert_eq!(over(0x80_80_80_80, 0xff_ffff), 0xff_ffff);
        assert_eq!(laid([0.0, 0.0, 0.0, 0.0], 0.47, 0x12_3456), 0x12_3456);
        assert_eq!(laid([300.0, 16.0, 0.0, 255.0], 0.0, 0xff_ffff), 0xff_1000);
        for (color, under) in [(0x80_40_20_7f, 0xc8_3207), (0x11_11_00_11, 0xfe_01ff)] {
            assert_eq!(over(color, under), laid(channels(color), 0.0, under));
        }
    }

    /// A color that runs from left to right gets there evenly, with no step
    /// more than the noise makes.
    #[test]
    fn a_smooth_color_runs_evenly() {
        let mut mesh = Mesh::default();
        for (x, color) in [(0.0, Color32::BLACK), (64.0, Color32::from_gray(128))] {
            mesh.colored_vertex(pos2(x, 0.0), color);
            mesh.colored_vertex(pos2(x, 48.0), color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(2, 1, 3);
        let raster = drawn(everywhere(), mesh);
        for y in 0..SIZE[1] {
            for x in 0..SIZE[0] {
                let gray = (px(&raster, x, y) & 255) as f32;
                assert!(
                    (gray - (x as f32 + 0.5) * 2.0).abs() <= 1.0,
                    "{x} {y}: {gray}"
                );
            }
        }
    }

    /// Four texels, drawn pixel by pixel, and four times as large.
    #[test]
    fn a_picture_keeps_its_texels_and_blends_between_them() {
        let id = TextureId::User(1);
        let gray = [10, 90, 170, 250].map(Color32::from_gray);
        let picture = |options| {
            let image = ColorImage::new([2, 2], gray.to_vec());
            textures(vec![(id, ImageDelta::full(image, options))])
        };
        let draw = |to: Rect, options| {
            let mut mesh = Mesh::with_texture(id);
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            mesh.add_rect_with_uv(to, all, Color32::WHITE);
            let shape = ClippedPrimitive {
                clip_rect: everywhere(),
                primitive: Primitive::Mesh(mesh),
            };
            let mut raster = Raster::new();
            raster.draw(SIZE, 1.0, &[shape], &picture(options));
            move |x, y| px(&raster, x, y) & 255
        };
        let small = draw(
            Rect::from_min_size(pos2(5.0, 6.0), vec2(2.0, 2.0)),
            TextureOptions::LINEAR,
        );
        assert_eq!(
            [small(5, 6), small(6, 6), small(5, 7), small(6, 7)],
            [10, 90, 170, 250]
        );
        assert_eq!([small(4, 6), small(7, 6), small(5, 8)], [0, 0, 0]);

        let large = Rect::from_min_size(pos2(0.0, 0.0), vec2(8.0, 8.0));
        let hard = draw(large, TextureOptions::NEAREST);
        assert_eq!(
            [hard(3, 3), hard(4, 3), hard(3, 4), hard(4, 4)],
            [10, 90, 170, 250]
        );
        let soft = draw(large, TextureOptions::LINEAR);
        assert_eq!(
            [soft(0, 0), soft(7, 0), soft(0, 7), soft(7, 7)],
            [10, 90, 170, 250]
        );
        // three eighths of the way to the right, and down
        let between = soft(3, 3);
        assert!((99..=101).contains(&between), "{between}");
    }

    #[test]
    fn a_place_outside_a_picture_follows_its_wrap_mode() {
        let texture = |wrap| Texture {
            size: [3, 2],
            px: vec![1, 2, 3, 11, 12, 13],
            smooth: false,
            wrap,
            version: 0,
        };
        let row = |wrap| {
            let blue = |x, y| texture(wrap).texels([x], [y])[0][0][2];
            let up = (-2..4).map(|y| blue(0, y) as u32).collect::<Vec<_>>();
            let row = (-3..6).map(|x| blue(x, 0) as u32).collect::<Vec<_>>();
            (row, up)
        };
        let want = |row: [u32; 9], up: [u32; 6]| (row.to_vec(), up.to_vec());
        assert_eq!(
            row(TextureWrapMode::ClampToEdge),
            want([1, 1, 1, 1, 2, 3, 3, 3, 3], [1, 1, 1, 11, 11, 11])
        );
        assert_eq!(
            row(TextureWrapMode::Repeat),
            want([1, 2, 3, 1, 2, 3, 1, 2, 3], [1, 11, 1, 11, 1, 11])
        );
        assert_eq!(
            row(TextureWrapMode::MirroredRepeat),
            want([3, 2, 1, 1, 2, 3, 3, 2, 1], [11, 1, 1, 11, 11, 1])
        );
    }

    #[test]
    fn only_what_changed_is_drawn_again() {
        let mut raster = Raster::new();
        let white = ColorImage::filled([4, 4], Color32::WHITE);
        let white = ImageDelta::full(white, TextureOptions::LINEAR);
        let mut rows = |size, y: f32, upload: bool| -> Vec<(usize, usize)> {
            let rect = Rect::from_min_size(pos2(0.0, y), vec2(9.0, 2.0));
            let shape = ClippedPrimitive {
                clip_rect: everywhere(),
                primitive: Primitive::Mesh(quad(rect, Color32::WHITE)),
            };
            let set = Vec::from_iter(upload.then(|| (TextureId::default(), white.clone())));
            let new = raster.draw(size, 1.0, &[shape], &TexturesDelta { set, free: vec![] });
            for (at, row) in raster.px.chunks_exact(size[0]).enumerate() {
                let lit = (y as usize..y as usize + 2).contains(&at);
                assert_eq!(row[0] != 0, lit, "row {at}");
            }
            new.into_iter().map(|r| (r.start, r.end)).collect()
        };
        assert_eq!(rows(SIZE, 4.0, true), [(0, 48)]);
        assert_eq!(rows(SIZE, 4.0, false), []);
        assert_eq!(rows(SIZE, 5.0, false), [(0, 16)]);
        assert_eq!(rows(SIZE, 36.0, false), [(0, 16), (32, 48)]);
        // the same shape, from a texture that came again
        assert_eq!(rows(SIZE, 36.0, true), [(32, 48)]);
        assert_eq!(rows([64, 40], 36.0, false), [(0, 40)]);
    }

    type Frame = (Vec<ClippedPrimitive>, TexturesDelta);

    /// A page as the window runs it, a tenth of a second between frames.
    fn frames(mut page: Page, scale: f32, count: usize) -> Vec<Frame> {
        crate::i18n::pin_english();
        let ctx = egui::Context::default();
        let link = Link::recording(mock::state(Scenario::OnInCall));
        let mut pages = Pages::new(&ctx, crate::pages::Feed::Demo);
        (0..count)
            .map(|i| {
                let mut input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(960.0, 640.0))),
                    time: Some(i as f64 * 0.1),
                    ..Default::default()
                };
                let window = input.viewports.entry(egui::ViewportId::ROOT).or_default();
                window.native_pixels_per_point = Some(scale);
                let out = ctx.run(input, |ctx| pages.show(ctx, &link, &mut page));
                assert_eq!(out.pixels_per_point, scale);
                (ctx.tessellate(out.shapes, scale), out.textures_delta)
            })
            .collect()
    }

    /// Frame after frame, with only the changed rows drawn, ends in the
    /// picture that is drawn in one go.
    #[test]
    fn a_running_page_leaves_nothing_old_behind() {
        for (page, scale) in [(Page::Live, 1.0), (Page::Settings, 1.25)] {
            let size = [960.0 * scale, 640.0 * scale].map(|n| n as usize);
            let frames = frames(page, scale, 12);
            let (mut kept, mut fresh) = (Raster::new(), Raster::new());
            for (shapes, textures) in &frames {
                kept.draw(size, scale, shapes, textures);
                fresh.shows.fill(0);
                fresh.draw(size, scale, shapes, textures);
                assert!(kept.px == fresh.px);
            }
            let colors: std::collections::HashSet<u32> = kept.px.iter().copied().collect();
            assert!(colors.len() > 200, "{} colors", colors.len());
        }
    }

    /// `cargo test --release … -- --ignored --nocapture`: how long a frame
    /// takes, and the last one as a picture in the folder RASTER_PNG names.
    #[test]
    #[ignore = "prints times"]
    fn how_long_a_frame_takes() {
        for page in [Page::Live, Page::Settings, Page::About, Page::Files] {
            for scale in [1.0, 1.25, 2.0] {
                let size = [960.0 * scale, 640.0 * scale].map(|n| n as usize);
                let frames = frames(page, scale, 40);
                let mut raster = Raster::new();
                let mut times: Vec<(f64, usize)> = Vec::new();
                for (shapes, textures) in &frames {
                    let from = std::time::Instant::now();
                    let rows = raster.draw(size, scale, shapes, textures);
                    let ms = from.elapsed().as_secs_f64() * 1000.0;
                    times.push((ms, rows.iter().map(|r| r.len()).sum()));
                }
                let later = &times[20..];
                let mean = later.iter().map(|t| t.0).sum::<f64>() / later.len() as f64;
                let rows = later.iter().map(|t| t.1).sum::<usize>() / later.len();
                raster.shows.fill(0);
                let from = std::time::Instant::now();
                raster.draw(size, scale, &frames[39].0, &TexturesDelta::default());
                let whole = from.elapsed().as_secs_f64() * 1000.0;
                println!(
                    "{page:?} at {scale}: {mean:.1} ms a frame ({rows} of {} rows), the whole window {whole:.1} ms",
                    size[1]
                );
                if let Ok(folder) = std::env::var("RASTER_PNG") {
                    let path = format!("{folder}/{page:?}-{scale}.png");
                    let file = std::fs::File::create(path).unwrap();
                    let mut png = png::Encoder::new(file, size[0] as u32, size[1] as u32);
                    png.set_color(png::ColorType::Rgb);
                    let rgb: Vec<u8> = raster
                        .px
                        .iter()
                        .flat_map(|px| px.to_be_bytes()[1..].to_vec())
                        .collect();
                    png.write_header().unwrap().write_image_data(&rgb).unwrap();
                }
            }
        }
    }
}

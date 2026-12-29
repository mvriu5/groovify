//! Bewegter Farbraum der Vollbildansicht: große, weiche Farbflecken aus dem Cover.
//!
//! Gerechnet wird eine kleine Textur, die die Grafikkarte weich vergrößert.

use std::{f32::consts::TAU, sync::Arc};

use gpui::{Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use image::{Frame, RgbaImage};

const WIDTH: usize = 96;
const HEIGHT: usize = 54;
const BLOBS: usize = 7;
const GRAIN: usize = 256;
/// Das Korn darunter scheint minimal durch. Das glättet Farbstufen feiner, als acht Bit es könnten.
const ALPHA: u8 = 252;

/// Farbe in Oklab, darin mischen sich auch gegensätzliche Töne ohne Grauschleier.
type Lab = [f32; 3];

pub struct Ambient {
    colors: [Lab; BLOBS],
    target: [Lab; BLOBS],
    /// Eigene Zeit, die in der Pause langsamer läuft.
    time: f32,
    pace: f32,
    gamma: Vec<u8>,
    jitter: Vec<f32>,
    grain: Arc<RenderImage>,
    image: Option<Arc<RenderImage>>,
    /// Mitte und halbe Kantenlänge des Covers, gemessen an der Fensterhöhe.
    halo: [f32; 3],
    dirty: bool,
}

impl Ambient {
    pub fn new(palette: &[u32]) -> Self {
        let colors = blob_colors(palette);
        let mut random = Random(0x9e37_79b9);
        // Summe zweier Zufallswerte: gleichmäßiges Korn ohne sichtbares Muster.
        let jitter = (0..WIDTH * HEIGHT * 3).map(|_| random.next() - random.next()).collect();
        let grain = image(GRAIN, GRAIN, |_, pixel| {
            let value = ((random.next() + random.next()) * 127.5) as u8;
            pixel.copy_from_slice(&[value, value, value, 255]);
        });
        Self {
            colors,
            target: colors,
            time: 40.,
            pace: 0.,
            gamma: (0..=4096).map(|i| (to_gamma(i as f32 / 4096.) * 255.).round() as u8).collect(),
            jitter,
            grain,
            image: None,
            halo: [0.; 3],
            dirty: true,
        }
    }

    pub fn set_palette(&mut self, palette: &[u32]) {
        self.target = blob_colors(palette);
    }

    /// Farben noch auf dem Weg zum neuen Cover?
    pub fn settling(&self) -> bool {
        self.colors.iter().flatten().zip(self.target.iter().flatten()).any(|(a, b)| (a - b).abs() > 0.002)
    }

    pub fn advance(&mut self, seconds: f32, playing: bool, motion: bool) {
        let seconds = seconds.min(0.1);
        if self.settling() {
            let step = 1. - (-seconds * 2.6).exp();
            for (color, target) in self.colors.iter_mut().flatten().zip(self.target.iter().flatten()) {
                *color += (target - *color) * step;
            }
            self.dirty = true;
        }
        if motion {
            let pace = if playing { 1. } else { 0.22 };
            self.pace += (pace - self.pace) * (1. - (-seconds * 1.5).exp());
            self.time += seconds * self.pace;
            self.dirty = true;
        }
    }

    /// `cover`: Fläche des Covers, sie bekommt einen weichen Schein.
    pub fn paint(&mut self, bounds: Bounds<Pixels>, cover: Bounds<Pixels>, window: &mut Window) {
        let tile = px(GRAIN as f32 / window.scale_factor());
        let mut y = bounds.top();
        while y < bounds.bottom() {
            let mut x = bounds.left();
            while x < bounds.right() {
                let area = Bounds::new(point(x, y), size(tile, tile));
                let _ = window.paint_image(area, area, Corners::default(), self.grain.clone(), 0, false);
                x += tile;
            }
            y += tile;
        }
        let height = bounds.size.height.max(px(1.));
        let center = cover.center() - bounds.center();
        let halo = [center.x / height, center.y / height, cover.size.width / height / 2.];
        if self.dirty || self.image.is_none() || self.halo != halo {
            self.dirty = false;
            self.halo = halo;
            let image = self.render(bounds.size.width / height);
            if let Some(old) = self.image.replace(image) {
                let _ = window.drop_image(old);
            }
        }
        if let Some(image) = &self.image {
            // Der Rand der Textur bleibt außerhalb, dort mischen sich fremde Bilder hinein.
            let texel = size(bounds.size.width / (WIDTH - 2) as f32, bounds.size.height / (HEIGHT - 2) as f32);
            let area = Bounds::new(
                point(bounds.left() - texel.width, bounds.top() - texel.height),
                size(texel.width * WIDTH as f32, texel.height * HEIGHT as f32),
            );
            let _ = window.paint_image(area, area, Corners::default(), image.clone(), 0, false);
        }
    }

    /// Gibt die Texturen frei.
    pub fn release(&mut self, window: &mut Window) {
        let _ = window.drop_image(self.grain.clone());
        if let Some(image) = self.image.take() {
            let _ = window.drop_image(image);
        }
    }

    fn render(&self, aspect: f32) -> Arc<RenderImage> {
        let t = self.time;
        let wide = aspect.max(0.5);
        let blobs: [(f32, f32, f32); BLOBS] = std::array::from_fn(|i| {
            let n = i as f32;
            // Rundum verteilt, jede mit eigenem Takt, damit sich nichts sichtbar wiederholt.
            let angle = n / BLOBS as f32 * TAU * 2. + t * (0.045 + n * 0.004) * if i % 2 == 0 { 1. } else { -1. };
            let reach = 0.62 + 0.24 * (t * (0.11 + n * 0.013) + n * 2.1).sin();
            let radius = 0.50 + 0.07 * (t * (0.31 + n * 0.037) + n * 1.7).sin() + 0.02 * (t * 1.3 + n * 2.4).sin();
            (angle.cos() * reach * wide * 0.62, angle.sin() * reach * 0.62, 1. / (radius * radius))
        });
        let base = self.colors[0].map(|c| c * 0.42);
        let [halo_x, halo_y, halo_size] = self.halo;
        let glow = self.colors[0].map(|c| c * (0.66 / self.colors[0][0].max(0.1)).clamp(1., 1.4));
        let glow_strength = 0.46 + 0.07 * (t * 0.7).sin();
        let pull = 1. / wide.max(1.).powf(0.5);
        image(WIDTH, HEIGHT, |index, pixel| {
            let u = ((index % WIDTH) as f32 + 0.5) / WIDTH as f32 * 2. - 1.;
            let v = ((index / WIDTH) as f32 + 0.5) / HEIGHT as f32 * 2. - 1.;
            // Verbogener Raum: aus runden Flecken werden ineinanderfließende Schlieren.
            let (x, y) = (u * wide * 0.5, v * 0.5);
            let x = x + 0.13 * (y * 5.1 + t * 0.23).sin() + 0.05 * (y * 10.3 - t * 0.31).sin();
            let y = y + 0.12 * (x * 4.3 - t * 0.19).sin() + 0.05 * (x * 8.7 + t * 0.27).sin();
            let mut total = 0.10;
            let mut lab = base.map(|c| c * total);
            for ((bx, by, sharp), color) in blobs.iter().zip(&self.colors) {
                let (dx, dy) = ((x - bx) * pull, y - by);
                let weight = (-(dx * dx + dy * dy) * sharp * 3.4).exp();
                total += weight;
                for (sum, c) in lab.iter_mut().zip(color) {
                    *sum += c * weight;
                }
            }
            // Zum Rand und nach unten dunkler, dort stehen Schrift und Regler.
            let edge = (u * u * 0.55 + v * v * 0.45).min(1.);
            let shade = (1. - 0.36 * edge * edge) * (1. - 0.24 * (v * 0.5 + 0.5));
            // Schein um das Cover, als Teil der Textur, damit er keine Stufen bildet.
            let outside = |at: f32, center: f32| ((at - center).abs() - halo_size * 0.5).max(0.);
            let gap = outside(u * wide * 0.5, halo_x).hypot(outside(v * 0.5, halo_y));
            let near = glow_strength * (-gap * gap * 26.).exp();
            let lab = std::array::from_fn(|i| {
                let color = lab[i] / total * shade;
                color + (glow[i] * shade - color) * near
            });
            let rgb = to_linear_rgb(lab);
            for channel in 0..3 {
                let place = rgb[2 - channel].clamp(0., 1.) * 4096.;
                let low = place as usize;
                let (a, b) = (self.gamma[low] as f32, self.gamma[(low + 1).min(4096)] as f32);
                let value = a + (b - a) * (place - low as f32) + self.jitter[index * 3 + channel] * 0.5;
                pixel[channel] = (value + 0.5) as u8;
            }
            pixel[3] = ALPHA;
        })
    }
}

/// Bild in der Reihenfolge Blau, Grün, Rot, Deckkraft.
fn image(width: usize, height: usize, mut fill: impl FnMut(usize, &mut [u8])) -> Arc<RenderImage> {
    let mut data = vec![0; width * height * 4];
    data.chunks_exact_mut(4).enumerate().for_each(|(index, pixel)| fill(index, pixel));
    let buffer = RgbaImage::from_raw(width as u32, height as u32, data).expect("Größe passt");
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}

struct Random(u32);

impl Random {
    /// Wert zwischen 0 und 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1 << 24) as f32
    }
}

/// Verteilt ein bis vier Coverfarben auf alle Flecken. Wiederholungen werden leicht abgewandelt,
/// damit auch einfarbige Cover Tiefe bekommen.
fn blob_colors(palette: &[u32]) -> [Lab; BLOBS] {
    let palette = if palette.is_empty() { &[0x5e5d5a][..] } else { palette };
    std::array::from_fn(|i| {
        let [l, a, b] = from_rgb(palette[i % palette.len()]);
        let (chroma, mut hue) = (a.hypot(b), b.atan2(a));
        let round = i / palette.len();
        let light = [1., 0.68, 0.86, 0.56, 0.94, 0.62, 0.78][round];
        // Hell genug zum Leuchten, dunkel genug für weiße Schrift.
        let lifted = l.clamp(0.38, 0.68) * light;
        // Abgedunkeltes Gelb wirkt oliv und trüb, zu Orange hin gedreht bleibt es warm.
        let yellow = (1. - (hue - 1.75).abs() / 0.6).max(0.);
        hue -= yellow * (l - lifted).clamp(0., 0.4) * 2.2;
        hue += [0., 0.3, -0.35, 0.15, -0.2, 0.4, -0.1][round];
        let chroma = (chroma * (lifted / l.max(0.05)).clamp(0.75, 1.25) * 1.12).min(0.21);
        [lifted, chroma * hue.cos(), chroma * hue.sin()]
    })
}

fn from_rgb(rgb: u32) -> Lab {
    let [r, g, b] = [rgb >> 16, rgb >> 8, rgb].map(|c| {
        let c = (c & 0xff) as f32 / 255.;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn to_linear_rgb([l, a, b]: Lab) -> [f32; 3] {
    let cube = |x: f32| x * x * x;
    let (l, m, s) = (
        cube(l + 0.396_337_78 * a + 0.215_803_76 * b),
        cube(l - 0.105_561_346 * a - 0.063_854_17 * b),
        cube(l - 0.089_484_18 * a - 1.291_485_5 * b),
    );
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn to_gamma(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_colors_back_and_forth() {
        for rgb in [0x000000, 0xffffff, 0xc3a6e8, 0x1db954] {
            let back = to_linear_rgb(from_rgb(rgb)).map(|c| (to_gamma(c.max(0.)) * 255.).round() as i32);
            for (channel, shift) in back.iter().zip([16, 8, 0]) {
                assert!((channel - (rgb >> shift & 0xff) as i32).abs() <= 1, "{rgb:06x}");
            }
        }
    }

    #[test]
    fn grey_covers_stay_grey_and_dark_enough_for_text() {
        for [l, a, b] in blob_colors(&[0xf5f5f5, 0x8c8a86]) {
            assert!(l <= 0.68 && a.abs() < 0.01 && b.abs() < 0.02);
        }
        assert_eq!(blob_colors(&[]).len(), BLOBS);
    }

    #[test]
    fn colors_settle_on_the_new_cover() {
        let mut ambient = Ambient::new(&[0xff0000]);
        ambient.set_palette(&[0x0000ff]);
        assert!(ambient.settling());
        for _ in 0..240 {
            ambient.advance(1. / 60., true, false);
        }
        assert!(!ambient.settling());
    }
}

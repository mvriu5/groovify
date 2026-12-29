//! Leitet aus einem Cover eine Akzentfarbe ab, die auf dunklem Grund lesbar ist.

/// Akzentfarbe und dazu bis zu vier kräftige Farben, die stärkste zuerst.
pub fn from_cover(jpeg: &[u8]) -> Option<(u32, Vec<u32>)> {
    let image = image::load_from_memory(jpeg).ok()?.to_rgb8();
    // Farbtöne in zwölf Gruppen sammeln, kräftige Pixel zählen mehr.
    let mut hues = [(0f32, 0f32, 0f32, 0f32); 12];
    let mut total = 0f32;
    for pixel in image.pixels() {
        let [r, g, b] = pixel.0.map(|c| c as f32 / 255.);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let chroma = max - min;
        total += 1.;
        if chroma < 0.12 {
            continue;
        }
        let group = &mut hues[(hue(r, g, b) * 12.) as usize % 12];
        let weight = chroma * chroma;
        *group = (group.0 + r * weight, group.1 + g * weight, group.2 + b * weight, group.3 + weight);
    }
    hues.sort_by(|a, b| b.3.total_cmp(&a.3));
    let (r, g, b, weight) = hues[0];
    if weight / total < 0.004 {
        // Schwarzweiß-Cover bekommen ein ruhiges Hellgrau.
        return Some((0xd8d6d2, vec![0x8c8a86, 0x5e5d5a, 0x3b3a39]));
    }
    let (r, g, b) = (r / weight, g / weight, b / weight);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let lightness = (max + min) / 2.;
    let saturation = (max - min) / (1. - (2. * lightness - 1.).abs()).max(0.001);
    let palette = hues
        .iter()
        .take(4)
        .filter(|group| group.3 > weight * 0.03)
        .map(|&(r, g, b, weight)| {
            let part = |c: f32| (c / weight * 255.).round() as u32;
            part(r) << 16 | part(g) << 8 | part(b)
        })
        .collect();
    Some((to_rgb(hue(r, g, b), saturation.clamp(0.35, 0.8), lightness.clamp(0.68, 0.78)), palette))
}

fn hue(r: f32, g: f32, b: f32) -> f32 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let chroma = (max - min).max(f32::EPSILON);
    let sector = if max == r {
        ((g - b) / chroma).rem_euclid(6.)
    } else if max == g {
        (b - r) / chroma + 2.
    } else {
        (r - g) / chroma + 4.
    };
    sector / 6.
}

fn to_rgb(hue: f32, saturation: f32, lightness: f32) -> u32 {
    let channel = |n: f32| {
        let k = (n + hue * 12.) % 12.;
        let a = saturation * lightness.min(1. - lightness);
        let value = lightness - a * (k - 3.).min(9. - k).clamp(-1., 1.);
        (value * 255.).round() as u32
    };
    channel(0.) << 16 | channel(8.) << 8 | channel(4.)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(color: [u8; 3]) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(16, 16, image::Rgb(color))
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        bytes.into_inner()
    }

    #[test]
    fn keeps_hue_and_lifts_dark_covers() {
        let (rgb, palette) = from_cover(&cover([90, 10, 10])).unwrap();
        assert_eq!(palette.len(), 1);
        let (r, g, b) = (rgb >> 16, rgb >> 8 & 0xff, rgb & 0xff);
        assert!(r > 0xb0 && r > g + 40 && r > b + 40, "{rgb:06x}");
    }

    #[test]
    fn grey_covers_get_neutral_accent() {
        assert_eq!(from_cover(&cover([120, 120, 120])).map(|c| c.0), Some(0xd8d6d2));
        assert_eq!(from_cover(b"kein Bild"), None);
    }
}

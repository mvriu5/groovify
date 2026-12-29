//! Farben. Bewusst neutral, die einzige Buntheit kommt aus dem laufenden Cover.

use gpui::Rgba;

const fn hex(rgb: u32, alpha: f32) -> Rgba {
    Rgba {
        r: (rgb >> 16 & 0xff) as f32 / 255.,
        g: (rgb >> 8 & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a: alpha,
    }
}

pub const BACKGROUND: Rgba = hex(0x121213, 1.);
pub const SIDEBAR: Rgba = hex(0x0c0c0d, 1.);
/// Menüs und Dialoge.
pub const PANEL: Rgba = hex(0x202022, 1.);
pub const TEXT: Rgba = hex(0xf0efed, 1.);
pub const MUTED: Rgba = hex(0x9b9a97, 1.);
pub const FAINT: Rgba = hex(0x7d7c79, 1.);
pub const LINE: Rgba = hex(0xffffff, 0.07);
pub const HOVER: Rgba = hex(0xffffff, 0.05);
pub const ACTIVE: Rgba = hex(0xffffff, 0.09);
pub const TRACK: Rgba = hex(0xffffff, 0.14);
pub const SELECTION: Rgba = hex(0xffffff, 0.2);
pub const DANGER: Rgba = hex(0xc42b1c, 1.);
pub const ACCENT: u32 = 0xd8d6d2;
/// Grundton der Lieblingssongs, passend zu deren Bild.
pub const LIKED: u32 = 0x2fb98a;
/// Fehlertexte und löschende Aktionen.
pub const WARNING: u32 = 0xf0a39a;

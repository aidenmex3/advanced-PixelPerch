//! The panes' colours and how solid they are, worked out from the settings.

use crate::config::{Backdrop, Gradient, PaneCfg, Rgba, Theme, hex_colour};

/// The two ends of the chosen background; `None` keeps the theme's.
pub fn gradient(cfg: &PaneCfg) -> Option<(Rgba, Rgba)> {
    let pair = |a: u32, b: u32| {
        let c = |v: u32| Rgba((v >> 16) as u8, (v >> 8) as u8, v as u8, 0xFF);
        Some((c(a), c(b)))
    };
    match cfg.gradient {
        Gradient::Theme => None,
        Gradient::Ocean => pair(0x0F2A4A, 0x0E5A6B),
        Gradient::Sunset => pair(0x4A1D3F, 0x9A4A22),
        Gradient::Forest => pair(0x10291F, 0x2D5A3A),
        Gradient::Violet => pair(0x23184A, 0x5B2A7A),
        Gradient::Custom => Some((hex_colour(&cfg.color)?, hex_colour(&cfg.color2)?)),
    }
}

/// How solid the panes are (alpha): the more shows through, the less.
pub fn solidness(blur: f32) -> u8 {
    255 - (blur.clamp(0.0, 100.0) * 2.0) as u8
}

fn brightness(c: Rgba) -> u32 {
    (u32::from(c.0) * 3 + u32::from(c.1) * 6 + u32::from(c.2)) / 10
}

/// The theme the panes are drawn with.
pub fn theme(base: &Theme, cfg: &PaneCfg) -> Theme {
    let mut t = base.clone();
    if cfg.blur <= 0.0 {
        t.backdrop = Backdrop::Solid;
    }
    t.tint.3 = solidness(cfg.blur);
    t.chosen = true;
    if let Some((a, b)) = gradient(cfg) {
        t.tint = Rgba(a.0, a.1, a.2, t.tint.3);
        // Text that reads on the chosen colours.
        let ink = (brightness(a) + brightness(b)) / 2 > 150;
        let v = if ink { 0x1C } else { 0xFF };
        t.text = Rgba(v, v, v, 0xFF);
        t.subtext = Rgba(v, v, v, 0x99);
    }
    if let Some(a) = hex_colour(&cfg.accent) {
        t.accent = a;
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_blur_is_solid_and_more_blur_shows_more() {
        assert_eq!(solidness(0.0), 255);
        assert_eq!(solidness(100.0), 55);
        let cfg = PaneCfg { blur: 0.0, ..PaneCfg::default() };
        assert_eq!(theme(&Theme::default(), &cfg).backdrop, Backdrop::Solid);
    }

    #[test]
    fn light_colours_get_dark_text() {
        let cfg = PaneCfg { gradient: Gradient::Custom, color: "#FFFFFF".into(), color2: "#EEEEEE".into(), ..PaneCfg::default() };
        assert_eq!(theme(&Theme::default(), &cfg).text, Rgba(0x1C, 0x1C, 0x1C, 0xFF));
    }
}

//! How solid the panes are, over the colours the settings give every glass.

use crate::config::{Backdrop, PaneCfg, Rgba, Theme};

/// The alpha of panes `opacity` percent solid.
pub fn alpha(opacity: f32) -> u8 {
    (opacity.clamp(crate::config::OPACITY_MIN, 100.0) * 2.55).round() as u8
}

/// The theme the panes are drawn with.
pub fn theme(base: &Theme, cfg: &PaneCfg) -> Theme {
    let a = alpha(cfg.opacity);
    let mut t = base.clone();
    t.backdrop = if a == 0xFF { Backdrop::Solid } else { Backdrop::Glass };
    t.tint.3 = a;
    t.tint2 = t.tint2.map(|c| Rgba(c.0, c.1, c.2, a));
    t.chosen = true;
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_solid_pane_needs_no_blur_and_a_thinner_one_shows_through() {
        assert_eq!((alpha(100.0), alpha(0.0)), (255, 51));
        let solid = PaneCfg { opacity: 100.0, ..PaneCfg::default() };
        assert_eq!(theme(&Theme::default(), &solid).backdrop, Backdrop::Solid);
        assert_eq!(theme(&Theme::default(), &PaneCfg::default()).backdrop, Backdrop::Glass);
    }

    #[test]
    fn chosen_colours_reach_every_theme_with_text_that_reads_on_them() {
        let c = crate::config::parse("[pane]\ngradient = \"custom\"\ncolor = \"#FFFFFF\"\ncolor2 = \"#EEEEEE\"").unwrap();
        let t = c.active_theme();
        assert_eq!((t.tint.0, t.tint2.map(|c| c.0), t.text), (0xFF, Some(0xEE), Rgba(0x1C, 0x1C, 0x1C, 0xFF)));
    }
}

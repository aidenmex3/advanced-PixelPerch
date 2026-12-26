//! The pane for the panes' own look: colours, blur, sizes and layouts. Each
//! change goes into the settings file, which applies it at once.

use crate::config::{Columns, Gradient, PaneCfg, Rgba, StartStyle, TileShape, hex_colour};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Painter, TextStyle};

/// Which colour the three sliders change.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Which {
    #[default]
    First,
    Second,
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LookAction {
    Preset(Gradient),
    Pick(Which),
    ResetAccent,
    /// A slider's region; dragging it reports `Slide`.
    Slider(Knob),
    Slide(Knob, f32, bool),
    Style(StartStyle),
    Shape(TileShape),
    Columns(Columns),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Knob {
    Hue,
    Strength,
    Light,
    Blur,
    Height,
}

/// Hue, saturation and value (0..=1) as "#RRGGBB".
pub fn hex_of(h: f32, s: f32, v: f32) -> String {
    let h = h.rem_euclid(1.0) * 6.0;
    let f = h.fract();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match h as u32 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let byte = |x: f32| (x * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

/// A colour's hue, saturation and value.
pub fn hsv_of(c: Rgba) -> (f32, f32, f32) {
    let (r, g, b) = (f32::from(c.0) / 255.0, f32::from(c.1) / 255.0, f32::from(c.2) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

const HEIGHTS: (f32, f32) = (600.0, 1000.0);

#[derive(Default)]
pub struct Personalize {
    cfg: PaneCfg,
    which: Which,
    /// The sliders' own values: a grey has no hue to read back.
    hsv: (f32, f32, f32),
}

fn save(key: &str, value: &str) {
    if let Err(e) = crate::settings::edit::save_key("pane", key, value) {
        crate::log::debug(&format!("look not saved: {e:?}"));
    }
}

fn save_text(key: &str, value: &str) {
    save(key, &crate::settings::edit::toml_string(value));
}

impl Personalize {
    fn colour(&self) -> Rgba {
        let text = match self.which {
            Which::First => &self.cfg.color,
            Which::Second => &self.cfg.color2,
            Which::Accent => &self.cfg.accent,
        };
        hex_colour(text).unwrap_or(Rgba(0x2B, 0xE4, 0xEA, 0xFF))
    }

    fn slide(&mut self, knob: Knob, f: f32, done: bool) {
        let f = f.clamp(0.0, 1.0);
        match knob {
            Knob::Blur => self.cfg.opacity = (f * 100.0).round().max(crate::config::OPACITY_MIN),
            Knob::Height => self.cfg.hardware_height = (HEIGHTS.0 + f * (HEIGHTS.1 - HEIGHTS.0)).round(),
            Knob::Hue => self.hsv.0 = f * 0.999,
            Knob::Strength => self.hsv.1 = f,
            Knob::Light => self.hsv.2 = f,
        }
        if matches!(knob, Knob::Hue | Knob::Strength | Knob::Light) {
            let hex = hex_of(self.hsv.0, self.hsv.1, self.hsv.2);
            match self.which {
                Which::First => self.cfg.color = hex,
                Which::Second => self.cfg.color2 = hex,
                Which::Accent => self.cfg.accent = hex,
            }
            if self.which != Which::Accent {
                self.cfg.gradient = Gradient::Custom;
            }
        }
        // The file is written once, on release.
        if !done {
            return;
        }
        match knob {
            Knob::Blur => save("opacity", &format!("{}", self.cfg.opacity)),
            Knob::Height => save("hardware_height", &format!("{}", self.cfg.hardware_height)),
            _ if self.which == Which::Accent => save_text("accent", &self.cfg.accent),
            _ => {
                save_text("color", &self.cfg.color);
                save_text("color2", &self.cfg.color2);
                save_text("gradient", self.cfg.gradient.name());
            }
        }
    }

    /// The settings as they are being changed, for a live look.
    pub fn now(&self) -> &PaneCfg {
        &self.cfg
    }

    fn pills(p: &mut Painter, r: RectF, items: &[(&str, bool, LookAction)], hits: &mut Vec<HitRegion>) {
        let c = p.theme.text;
        let accent = p.theme.accent;
        let w = (r.w - 6.0 * (items.len() - 1) as f32) / items.len() as f32;
        for (i, (text, on, a)) in items.iter().enumerate() {
            let cell = RectF { x: r.x + i as f32 * (w + 6.0), w, ..r };
            p.round_rect(cell, cell.h / 2.0, Rgba(c.0, c.1, c.2, 0x14));
            if *on {
                p.round_rect_stroke(cell, cell.h / 2.0, 2.0, accent);
            }
            let t = TextStyle { size: 11.5, color: c, align: crate::ui::painter::Align::Center, ..TextStyle::default() };
            p.text(text, cell, &t);
            hits.push(HitRegion { rect: cell, action: Action::Look(*a), drag: false });
        }
    }

    fn knob(p: &mut Painter, r: RectF, name: &str, value: f32, knob: Knob, hits: &mut Vec<HitRegion>) {
        let c = p.theme.text;
        let accent = p.theme.accent;
        p.text(name, RectF { w: 120.0, ..r }, &TextStyle { size: 12.0, color: c, ..TextStyle::default() });
        let bar = RectF { x: r.x + 126.0, y: r.y + r.h / 2.0 - 4.0, w: r.w - 134.0, h: 8.0 };
        p.slider(bar, value.clamp(0.0, 1.0), accent);
        hits.push(HitRegion { rect: RectF { y: r.y, h: r.h, ..bar }, action: Action::Look(LookAction::Slider(knob)), drag: true });
    }
}

impl Panel for Personalize {
    fn id(&self) -> PanelId {
        PanelId::Controls
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.cfg = ctx.cfg.pane.clone();
        self.hsv = hsv_of(self.colour());
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {}

    fn on_event(&mut self, _e: &crate::events::AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let r = area.inset(18.0);
        let c = p.theme.text;
        let head = |p: &mut Painter, y: f32, text: &str| {
            p.text(text, RectF { x: r.x, y, w: r.w, h: 22.0 }, &TextStyle { size: 12.5, weight: 700, color: c, ..TextStyle::default() });
        };
        let line = |y: f32, h: f32| RectF { x: r.x, y, w: r.w, h };
        let mut y = r.y;
        head(p, y, tr("Background"));
        y += 26.0;
        let g = self.cfg.gradient;
        let presets = [
            (tr("Theme"), Gradient::Theme),
            (tr("Ocean"), Gradient::Ocean),
            (tr("Sunset"), Gradient::Sunset),
            (tr("Forest"), Gradient::Forest),
            (tr("Violet"), Gradient::Violet),
            (tr("Custom"), Gradient::Custom),
        ];
        Self::pills(p, line(y, 28.0), &presets.map(|(t, v)| (t, g == v, LookAction::Preset(v))), hits);
        y += 36.0;
        let w = self.which;
        let picks = [(tr("Top colour"), Which::First), (tr("Bottom colour"), Which::Second), (tr("Accent"), Which::Accent)];
        Self::pills(p, line(y, 28.0), &picks.map(|(t, v)| (t, w == v, LookAction::Pick(v))), hits);
        y += 34.0;
        p.round_rect(line(y, 14.0), 7.0, self.colour());
        y += 20.0;
        for (name, value, knob) in [(tr("Hue"), self.hsv.0, Knob::Hue), (tr("Strength"), self.hsv.1, Knob::Strength), (tr("Brightness"), self.hsv.2, Knob::Light)] {
            Self::knob(p, line(y, 26.0), name, value, knob, hits);
            y += 28.0;
        }
        Self::pills(p, line(y, 26.0), &[(tr("Theme's own accent"), self.cfg.accent.is_empty(), LookAction::ResetAccent)], hits);
        y += 36.0;
        let solid = trf("Opacity {}%", &[&format!("{}", self.cfg.opacity)]);
        Self::knob(p, line(y, 26.0), &solid, self.cfg.opacity / 100.0, Knob::Blur, hits);
        y += 36.0;
        head(p, y, tr("Start layout"));
        y += 26.0;
        let s = self.cfg.start_style;
        let styles = [("Windows", StartStyle::Windows), (tr("Grid"), StartStyle::Grid), (tr("List"), StartStyle::List)];
        Self::pills(p, line(y, 28.0), &styles.map(|(t, v)| (t, s == v, LookAction::Style(v))), hits);
        y += 36.0;
        head(p, y, tr("Icon shape"));
        y += 26.0;
        let t = self.cfg.tile_shape;
        let shapes = [("Windows", TileShape::Windows), (tr("Circle"), TileShape::Circle), (tr("Square"), TileShape::Square)];
        Self::pills(p, line(y, 28.0), &shapes.map(|(n, v)| (n, t == v, LookAction::Shape(v))), hits);
        y += 36.0;
        head(p, y, tr("Hardware pane"));
        y += 26.0;
        let height = (self.cfg.hardware_height - HEIGHTS.0) / (HEIGHTS.1 - HEIGHTS.0);
        Self::knob(p, line(y, 26.0), tr("Height"), height, Knob::Height, hits);
        y += 32.0;
        let n = self.cfg.columns;
        let cols = [(tr("3 tiles a row"), Columns::Three), (tr("4 tiles a row"), Columns::Four)];
        Self::pills(p, line(y, 28.0), &cols.map(|(t, v)| (t, n == v, LookAction::Columns(v))), hits);
    }

    fn on_action(&mut self, a: &Action, _ctx: &mut Ctx) -> bool {
        let Action::Look(a) = *a else { return false };
        match a {
            LookAction::Preset(g) => {
                self.cfg.gradient = g;
                save_text("gradient", g.name());
            }
            LookAction::Pick(w) => {
                self.which = w;
                self.hsv = hsv_of(self.colour());
            }
            LookAction::ResetAccent => {
                self.cfg.accent.clear();
                save_text("accent", "");
            }
            LookAction::Slider(_) => {}
            LookAction::Slide(k, f, done) => self.slide(k, f, done),
            LookAction::Style(s) => {
                self.cfg.start_style = s;
                save_text("start_style", s.name());
            }
            LookAction::Shape(s) => {
                self.cfg.tile_shape = s;
                save_text("tile_shape", s.name());
            }
            LookAction::Columns(n) => {
                self.cfg.columns = n;
                save_text("columns", n.name());
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_survives_the_trip_through_its_sliders() {
        for hex in ["#1E3A5F", "#FF0000", "#00FF80", "#808080"] {
            let (h, s, v) = hsv_of(hex_colour(hex).unwrap());
            assert_eq!(hex_of(h, s, v), hex);
        }
    }
}

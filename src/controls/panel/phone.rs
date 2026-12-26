//! The hardware pane as a phone lays out its quick settings: two large
//! switches beside two upright sliders, and round switches under them.

use super::*;

const PAD: f32 = 18.0;
const HEAD: f32 = 26.0;
const TOP_H: f32 = 148.0;
const CARD_RADIUS: f32 = 24.0;
const OUTPUT_H: f32 = 30.0;
const ROUND: f32 = 50.0;
const CELL_H: f32 = 76.0;
const PER_ROW: usize = 4;

/// A slider standing up, filled from the bottom in its own shape.
fn upright(p: &mut Painter, r: RectF, level: Option<f32>, glyph: char, slider: Slider, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    p.round_rect(r, CARD_RADIUS, fade(theme.text, 0x16));
    let fill = r.h * level.unwrap_or(0.0).clamp(0.0, 1.0);
    p.push_clip(RectF { y: r.y + r.h - fill, h: fill, ..r });
    p.round_rect(r, CARD_RADIUS, fade(theme.accent, 0xE0));
    p.pop_clip();
    let icon = RectF { y: r.y + r.h - 40.0, h: 32.0, ..r };
    p.icon(glyph, icon, 16.0, if fill > 36.0 { ON_ICON } else { theme.text });
    if level.is_some() {
        hits.push(HitRegion { rect: r, action: Action::Ctl(CtlAction::Slider(slider)), drag: true });
    }
}

/// A large switch with its name; `more` opens its page.
fn big(p: &mut Painter, r: RectF, t: &TileSpec, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let on = t.state == TileState::On;
    p.round_rect(r, CARD_RADIUS, if on { theme.accent } else { fade(theme.text, 0x16) });
    let fg = if on { ON_ICON } else { theme.text };
    let icon = RectF { x: r.x + 10.0, w: 30.0, ..r };
    p.icon(t.glyph, icon, 17.0, fg);
    let st = TextStyle { size: 12.0, weight: 600, color: fg, ..TextStyle::default() };
    p.text(&t.label, RectF { x: r.x + 44.0, w: r.w - 68.0, ..r }, &st);
    let more = RectF { x: r.x + r.w - 26.0, w: 22.0, ..r };
    p.icon(GLYPH_CHEVRON, more, 10.0, fg);
    hits.push(HitRegion { rect: RectF { w: r.w - 30.0, ..r }, action: Action::Ctl(CtlAction::Toggle(t.id)), drag: false });
    hits.push(HitRegion { rect: more, action: Action::Ctl(CtlAction::More(t.id)), drag: false });
}

/// A round switch with its name under it.
fn round(p: &mut Painter, cell: RectF, t: &TileSpec, hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    let d = ROUND.min(cell.h - 20.0);
    let c = RectF { x: cell.x + (cell.w - d) / 2.0, y: cell.y, w: d, h: d };
    let (bg, fg) = match t.state {
        TileState::On => (theme.accent, ON_ICON),
        TileState::Off => (fade(theme.text, 0x16), theme.text),
        TileState::Missing => (fade(theme.text, 0x08), fade(theme.subtext, 0x70)),
    };
    p.round_rect(c, d / 2.0, bg);
    p.icon(t.glyph, c, 16.0, fg);
    let label = TextStyle { size: 10.5, color: theme.text, align: Align::Center, ..TextStyle::default() };
    p.text(&t.label, RectF { y: c.y + d + 3.0, h: 15.0, ..cell }, &label);
    if t.state != TileState::Missing {
        let action = match t.kind {
            TileKind::Open(_) => CtlAction::More(t.id),
            _ => CtlAction::Toggle(t.id),
        };
        hits.push(HitRegion { rect: c, action: Action::Ctl(action), drag: false });
    }
}

impl ControlsPanel {
    pub(super) fn draw_phone(&mut self, p: &mut Painter, area: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        // Arranging looks the same in both styles.
        if self.editing {
            return self.draw_tall(p, area, st, hits);
        }
        let theme = p.theme.clone();
        let inner = area.inset(PAD);
        self.draw_head(p, inner, hits);
        let mut y = inner.y + HEAD + 8.0;
        let rest = RectF { y, h: inner.y + inner.h - y, ..inner };
        if self.apps_open {
            return self.draw_apps(p, rest, st, hits);
        }
        if self.outputs_open {
            return self.draw_outputs(p, rest, st, hits);
        }
        let mut others = self.arranged(st).0;
        let half = (inner.w - GAP) / 2.0;
        let big_h = (TOP_H - GAP) / 2.0;
        let mut big_y = y;
        for id in [TileId::Wifi, TileId::Bluetooth] {
            if let Some(i) = others.iter().position(|t| t.id == id) {
                big(p, RectF { x: inner.x, y: big_y, w: half, h: big_h }, &others.remove(i), hits);
                big_y += big_h + GAP;
            }
        }
        let w = (half - GAP) / 2.0;
        let left = RectF { x: inner.x + half + GAP, y, w, h: TOP_H };
        let (level, muted) = st.volume.map_or((None, false), |(v, m)| (Some(v), m));
        upright(p, left, st.brightness, '\u{E706}', Slider::Brightness, hits);
        upright(p, RectF { x: left.x + w + GAP, ..left }, level, volume_glyph(level.unwrap_or(0.0), muted), Slider::Volume, hits);
        y += TOP_H + GAP;

        if let Some(o) = st.outputs.iter().find(|o| o.default) {
            let chip = RectF { y, h: OUTPUT_H, ..inner };
            p.round_rect(chip, OUTPUT_H / 2.0, fade(theme.text, 0x10));
            let name = TextStyle { size: 11.5, color: theme.text, align: Align::Center, ..TextStyle::default() };
            p.text(&o.name, RectF { x: chip.x + 14.0, w: chip.w - 40.0, ..chip }, &name);
            p.icon(GLYPH_CHEVRON, RectF { x: chip.x + chip.w - 26.0, w: 20.0, ..chip }, 9.0, theme.subtext);
            hits.push(HitRegion { rect: chip, action: Action::Ctl(CtlAction::ShowOutputs), drag: false });
            y += OUTPUT_H + GAP;
        }

        let cw = inner.w / PER_ROW as f32;
        let rows = others.len().div_ceil(PER_ROW).max(1);
        let ch = ((inner.y + inner.h - FOOT_H - y) / rows as f32).min(CELL_H);
        for (i, t) in others.iter().enumerate() {
            round(p, RectF { x: inner.x + (i % PER_ROW) as f32 * cw, y: y + (i / PER_ROW) as f32 * ch, w: cw, h: ch }, t, hits);
        }
        self.draw_footer(p, RectF { y: inner.y + inner.h - FOOT_H, h: FOOT_H, ..inner }, st, hits);
    }
}

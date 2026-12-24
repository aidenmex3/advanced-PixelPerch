//! The hardware pane: the same controls as the island's tab, stacked for a
//! tall window of its own, with tiles the user can hide and reorder.

use super::*;
use crate::music::MusicAction;

const PAD: f32 = 14.0;
const COLS: usize = 4;
const CELL_H: f32 = 58.0;
const HEAD: f32 = 26.0;

/// A tile's name in the settings file.
fn key(id: TileId) -> String {
    format!("{id:?}").to_lowercase()
}

impl ControlsPanel {
    /// The tiles as arranged: the saved ones in order, or all of them.
    fn arranged(&self, st: &ControlsState) -> (Vec<TileSpec>, Vec<TileSpec>) {
        let mut rest = present_first(tiles(st));
        if self.order.is_empty() {
            return (rest, Vec::new());
        }
        let mut shown = Vec::new();
        for name in &self.order {
            if let Some(i) = rest.iter().position(|t| key(t.id) == *name) {
                shown.push(rest.remove(i));
            }
        }
        (shown, rest)
    }

    /// Edit mode: hides or shows a tile, or moves it (`by` -1 or 1).
    pub(super) fn arrange(&mut self, id: TileId, by: i8) {
        let Some(st) = &self.state else { return };
        let mut order: Vec<String> = self.arranged(st).0.iter().map(|t| key(t.id)).collect();
        let name = key(id);
        match order.iter().position(|n| *n == name) {
            Some(i) if by == 0 && order.len() > 1 => {
                order.remove(i);
            }
            Some(i) if by != 0 => {
                let to = i.saturating_add_signed(by.into()).min(order.len() - 1);
                order.swap(i, to);
            }
            None => order.push(name),
            _ => return,
        }
        let list = crate::settings::edit::toml_array(&order);
        if let Err(e) = crate::settings::edit::save_key("pane", "tiles", &list) {
            crate::log::debug(&format!("tiles not saved: {e:?}"));
        }
        self.order = order;
    }

    pub(super) fn draw_tall(&mut self, p: &mut Painter, area: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let inner = area.inset(PAD);
        let bold = TextStyle { size: 14.0, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text("Quick settings", RectF { h: HEAD, ..inner }, &bold);
        let edit = RectF { x: inner.x + inner.w - 56.0, w: 56.0, h: HEAD, ..inner };
        p.round_rect(edit, 8.0, fade(theme.text, if self.editing { 0x30 } else { 0x14 }));
        let mid = TextStyle { size: 11.5, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(if self.editing { "Done" } else { "Edit" }, edit, &mid);
        hits.push(HitRegion { rect: edit, action: Action::Ctl(CtlAction::Edit), drag: false });

        let (shown, hidden) = self.arranged(st);
        let visible = shown.len();
        let all: Vec<TileSpec> = if self.editing { shown.into_iter().chain(hidden).collect() } else { shown };
        let cw = (inner.w - GAP * (COLS - 1) as f32) / COLS as f32;
        let mut y = inner.y + HEAD + 8.0;
        let rows = all.len().div_ceil(COLS);
        for (i, t) in all.iter().enumerate() {
            let cell = RectF { x: inner.x + (i % COLS) as f32 * (cw + GAP), y: y + (i / COLS) as f32 * CELL_H, w: cw, h: CELL_H - TILE_ROW_GAP };
            if !self.editing {
                draw_tile(p, cell, t, hits);
                continue;
            }
            let on = i < visible;
            p.round_rect(cell, TILE_RADIUS, fade(theme.text, if on { 0x20 } else { 0x08 }));
            p.icon(t.glyph, RectF { h: 24.0, ..cell }, 13.0, theme.text);
            p.text(&t.label, RectF { y: cell.y + 22.0, h: 16.0, ..cell }, &mid);
            hits.push(HitRegion { rect: cell, action: Action::Ctl(CtlAction::Arrange(t.id, 0)), drag: false });
            if on {
                for (x, w, text, by) in [(cell.x, 26.0, "<", -1), (cell.x + cell.w - 26.0, 26.0, ">", 1)] {
                    let r = RectF { x, y: cell.y + cell.h - 18.0, w, h: 18.0 };
                    p.text(text, r, &mid);
                    hits.push(HitRegion { rect: r, action: Action::Ctl(CtlAction::Arrange(t.id, by)), drag: false });
                }
            }
        }
        y += rows as f32 * CELL_H + 4.0;
        if self.editing {
            p.text("Click a tile to show or hide it; < > moves it.", RectF { y, h: 20.0, ..inner }, &mid);
            return;
        }

        // The mixer on its own, for screens too short to show it below.
        if self.apps_open {
            self.draw_apps(p, RectF { y, h: inner.y + inner.h - y, ..inner }, st, hits);
            return;
        }
        let (volume, brightness) = (RectF { y, h: VOLUME_CARD_H, ..inner }, RectF { y: y + VOLUME_CARD_H + GAP, h: BRIGHTNESS_BODY_H + 2.0 * CARD_PAD, ..inner });
        if self.outputs_open {
            self.draw_outputs(p, RectF { h: inner.y + inner.h - y, y, ..inner }, st, hits);
            return;
        }
        self.draw_volume(p, volume, st, hits);
        self.draw_brightness(p, brightness, st, hits);
        y = brightness.y + brightness.h + GAP;

        let media = RectF { y, h: 30.0, ..inner };
        let w = media.w / 3.0;
        for (i, (glyph, a)) in [('\u{E892}', MusicAction::Prev), ('\u{E768}', MusicAction::PlayPause), ('\u{E893}', MusicAction::Next)].into_iter().enumerate() {
            let r = RectF { x: media.x + i as f32 * w + 2.0, w: w - 4.0, ..media };
            p.round_rect(r, 8.0, fade(theme.text, 0x14));
            p.icon(glyph, r, 13.0, theme.text);
            hits.push(HitRegion { rect: r, action: Action::Music(a), drag: false });
        }
        y += media.h + GAP;

        let apps = RectF { y, h: (inner.y + inner.h - FOOT_H - GAP - y).max(0.0), ..inner };
        if apps.h > 60.0 {
            self.draw_apps(p, apps, st, hits);
        }
        self.draw_footer(p, RectF { y: inner.y + inner.h - FOOT_H, h: FOOT_H, ..inner }, st, hits);
    }
}

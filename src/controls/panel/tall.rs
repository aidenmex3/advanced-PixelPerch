//! The hardware pane: the same controls as the island's tab, stacked for a
//! tall window of its own, with tiles the user can hide and reorder.

use super::*;

const PAD: f32 = 18.0;
const CELL_H: f32 = 70.0;
const HEAD: f32 = 26.0;

/// A tile's name in the settings file.
fn key(id: TileId) -> String {
    format!("{id:?}").to_lowercase()
}

impl ControlsPanel {
    /// The tiles as arranged: those shown, in the saved order with any the
    /// list doesn't name after them, and the hidden ones ("-name").
    pub(super) fn arranged(&self, st: &ControlsState) -> (Vec<TileSpec>, Vec<TileSpec>) {
        arranged(&self.order, present_first(tiles(st)))
    }

    /// Edit mode: hides or shows a tile (`by` 0), or moves it (`by` -1 or 1).
    pub(super) fn arrange(&mut self, id: TileId, by: i8) {
        let Some(st) = &self.state else { return };
        let (shown, hidden) = self.arranged(st);
        let mut shown: Vec<String> = shown.iter().map(|t| key(t.id)).collect();
        let mut hidden: Vec<String> = hidden.iter().map(|t| key(t.id)).collect();
        let name = key(id);
        match shown.iter().position(|n| *n == name) {
            Some(i) if by == 0 && shown.len() > 1 => hidden.push(shown.remove(i)),
            Some(i) if by != 0 => {
                let to = i.saturating_add_signed(by.into()).min(shown.len() - 1);
                shown.swap(i, to);
            }
            None => {
                hidden.retain(|n| *n != name);
                shown.push(name);
            }
            _ => return,
        }
        let order: Vec<String> = shown.into_iter().chain(hidden.into_iter().map(|n| format!("-{n}"))).collect();
        let list = crate::settings::edit::toml_array(&order);
        if let Err(e) = crate::settings::edit::save_key("pane", "tiles", &list) {
            crate::log::debug(&format!("tiles not saved: {e:?}"));
        }
        self.order = order;
    }

    /// The title of the pane or the island's edit page, with Edit or Done.
    pub(super) fn draw_head(&self, p: &mut Painter, inner: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let bold = TextStyle { size: 14.0, weight: 700, color: theme.text, ..TextStyle::default() };
        p.text(tr("Quick settings"), RectF { h: HEAD, ..inner }, &bold);
        let edit = RectF { x: inner.x + inner.w - 56.0, w: 56.0, h: HEAD, ..inner };
        p.round_rect(edit, 8.0, fade(theme.text, if self.editing { 0x30 } else { 0x14 }));
        let mid = TextStyle { size: 11.5, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(if self.editing { tr("Done") } else { tr("Edit") }, edit, &mid);
        hits.push(HitRegion { rect: edit, action: Action::Ctl(CtlAction::Edit), drag: false });
    }

    /// Every tile: a click shows or hides it, the arrows move it.
    fn draw_arrange(&self, p: &mut Painter, r: RectF, st: &ControlsState, cols: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mid = TextStyle { size: 11.5, color: theme.text, align: Align::Center, ..TextStyle::default() };
        let (shown, hidden) = self.arranged(st);
        let visible = shown.len();
        let all: Vec<TileSpec> = shown.into_iter().chain(hidden).collect();
        let cw = (r.w - GAP * (cols - 1) as f32) / cols as f32;
        let rows = all.len().div_ceil(cols);
        let ch = ((r.h - 22.0) / rows as f32).min(CELL_H);
        for (i, t) in all.iter().enumerate() {
            let cell = RectF { x: r.x + (i % cols) as f32 * (cw + GAP), y: r.y + (i / cols) as f32 * ch, w: cw, h: ch - TILE_ROW_GAP };
            let on = i < visible;
            p.round_rect(cell, TILE_RADIUS, fade(theme.text, if on { 0x20 } else { 0x08 }));
            p.icon(t.glyph, RectF { h: cell.h * 0.4, ..cell }, 13.0, theme.text);
            p.text(&t.label, RectF { y: cell.y + cell.h * 0.38, h: 16.0, ..cell }, &mid);
            hits.push(HitRegion { rect: cell, action: Action::Ctl(CtlAction::Arrange(t.id, 0)), drag: false });
            if on {
                for (x, text, by) in [(cell.x, "<", -1), (cell.x + cell.w - 26.0, ">", 1)] {
                    let a = RectF { x, y: cell.y + cell.h - 18.0, w: 26.0, h: 18.0 };
                    p.text(text, a, &mid);
                    hits.push(HitRegion { rect: a, action: Action::Ctl(CtlAction::Arrange(t.id, by)), drag: false });
                }
            }
        }
        let below = RectF { y: r.y + rows as f32 * ch, h: 20.0, ..r };
        p.text(tr("Click a tile to show or hide it; < > moves it."), below, &mid);
    }

    /// The island's page for arranging its tiles.
    pub(super) fn draw_island_edit(&mut self, p: &mut Painter, area: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        self.draw_head(p, area, hits);
        let body = RectF { y: area.y + HEAD + 6.0, h: area.h - HEAD - 6.0, ..area };
        self.draw_arrange(p, body, st, 7, hits);
    }

    pub(super) fn draw_tall(&mut self, p: &mut Painter, area: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let inner = area.inset(PAD);
        self.draw_head(p, inner, hits);
        let cols = self.columns.max(3);
        let mut y = inner.y + HEAD + 8.0;
        if self.editing {
            return self.draw_arrange(p, RectF { y, h: inner.y + inner.h - y, ..inner }, st, cols, hits);
        }
        let all = self.arranged(st).0;
        let cw = (inner.w - GAP * (cols - 1) as f32) / cols as f32;
        let rows = all.len().div_ceil(cols);
        // Tiles give way first: the sliders under them keep their size.
        let below = VOLUME_CARD_H + BRIGHTNESS_BODY_H + 2.0 * CARD_PAD + FOOT_H + 2.0 * GAP + 4.0;
        let ch = ((inner.y + inner.h - y - below) / rows.max(1) as f32).clamp(52.0, CELL_H);
        for (i, t) in all.iter().enumerate() {
            let cell = RectF { x: inner.x + (i % cols) as f32 * (cw + GAP), y: y + (i / cols) as f32 * ch, w: cw, h: ch - TILE_ROW_GAP };
            draw_tile(p, cell, t, hits);
        }
        y += rows as f32 * ch + 4.0;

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
        self.draw_footer(p, RectF { y: inner.y + inner.h - FOOT_H, h: FOOT_H, ..inner }, st, hits);
    }
}

fn arranged(order: &[String], mut rest: Vec<TileSpec>) -> (Vec<TileSpec>, Vec<TileSpec>) {
    let (mut shown, mut hidden) = (Vec::new(), Vec::new());
    for name in order {
        let (list, name) = match name.strip_prefix('-') {
            Some(n) => (&mut hidden, n),
            None => (&mut shown, name.as_str()),
        };
        if let Some(i) = rest.iter().position(|t| key(t.id) == name) {
            list.push(rest.remove(i));
        }
    }
    // A tile the list doesn't name, such as a new one, is shown.
    shown.append(&mut rest);
    (shown, hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tiles_stay_hidden_and_new_ones_appear() {
        let order = ["camera", "-wifi"].map(String::from);
        let (shown, hidden) = arranged(&order, tiles(&ControlsState::default()));
        assert_eq!(shown[0].id, TileId::Camera);
        assert!(shown.iter().any(|t| t.id == TileId::DarkMode));
        assert_eq!(hidden.iter().map(|t| t.id).collect::<Vec<_>>(), [TileId::Wifi]);
    }
}

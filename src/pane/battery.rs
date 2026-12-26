//! The battery pane: a large battery that moves while it charges, how long it
//! lasts, how long the PC has been on, and what it was used for (the screen
//! time, which the app draws below).

use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::config::Rgba;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

/// The height of the battery's part of the pane (DIP).
pub const HEAD_H: f32 = 250.0;

/// Hours and minutes, as "3 h 05 min".
pub fn hours(seconds: u64) -> String {
    let (h, m) = (seconds / 3600, seconds / 60 % 60);
    if h == 0 { format!("{m} min") } else { format!("{h} h {m:02} min") }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct State {
    /// `None` on a PC without a battery.
    pub percent: Option<u8>,
    pub plugged: bool,
    pub charging: bool,
    pub left_s: Option<u64>,
    pub saver: bool,
}

pub fn read() -> State {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return State { percent: None, plugged: true, charging: false, left_s: None, saver: false };
    }
    let has = s.BatteryFlag != 128 && s.BatteryLifePercent <= 100;
    State {
        percent: has.then_some(s.BatteryLifePercent),
        plugged: s.ACLineStatus == 1,
        charging: s.BatteryFlag != 255 && s.BatteryFlag & 8 != 0,
        left_s: (s.BatteryLifeTime != u32::MAX).then_some(u64::from(s.BatteryLifeTime)),
        saver: s.SystemStatusFlag == 1,
    }
}

/// The body's corners, inside its wall.
const INNER_RADIUS: f32 = 18.0;

/// Where a rounded rectangle starts and ends on the upright line at `x`.
fn column(r: RectF, radius: f32, x: f32) -> (f32, f32) {
    let into = (r.x + radius - x).max(x - (r.x + r.w - radius)).clamp(0.0, radius);
    let cut = radius - (radius * radius - into * into).sqrt();
    (r.y + cut, r.y + r.h - cut)
}

/// `tick` counts up while the pane is open: it moves the liquid.
pub fn draw(p: &mut Painter, area: RectF, tick: u32) {
    let st = read();
    let theme = p.theme.clone();
    let level = f32::from(st.percent.unwrap_or(100)) / 100.0;
    let colour = match st.percent {
        _ if st.charging => Rgba(0x34, 0xD1, 0x7A, 0xFF),
        Some(n) if n <= 20 => Rgba(0xF0, 0x4A, 0x4A, 0xFF),
        _ if st.saver => Rgba(0xF5, 0xB3, 0x2E, 0xFF),
        _ => theme.accent,
    };
    let c = theme.text;
    let body = RectF { x: area.x + 40.0, y: area.y + 24.0, w: 110.0, h: 200.0 };
    p.round_rect(RectF { x: body.x + 35.0, y: body.y - 10.0, w: 40.0, h: 14.0 }, 5.0, Rgba(c.0, c.1, c.2, 0x50));
    p.round_rect(body, 24.0, Rgba(c.0, c.1, c.2, 0x18));
    p.round_rect_stroke(body, 24.0, 2.0, Rgba(c.0, c.1, c.2, 0x60));
    // The liquid: thin columns whose tops ride a wave.
    let inner = body.inset(7.0);
    let surface = inner.y + inner.h * (1.0 - level);
    let phase = tick as f32 * 0.18;
    let swell = if level >= 1.0 { 0.0 } else if st.charging { 6.0 } else { 3.0 };
    p.push_clip(inner);
    // The body of it in one smooth shape, and only the waves in columns.
    let low = surface + swell;
    p.push_clip(RectF { y: low, h: (inner.y + inner.h - low).max(0.0), ..inner });
    p.round_rect(inner, INNER_RADIUS, colour);
    p.pop_clip();
    let n = 64;
    let w = inner.w / n as f32;
    for i in 0..n {
        let x = inner.x + i as f32 * w;
        // Each column ends where the body's round corners do.
        let (roof, floor) = column(inner, INNER_RADIUS, x + w / 2.0);
        let top = (surface + (i as f32 * 0.22 + phase).sin() * swell).max(roof);
        p.round_rect(RectF { x, y: top, w: w + 0.6, h: (floor.min(low + 0.5) - top).max(0.0) }, 0.0, colour);
    }
    if st.charging {
        // Bubbles rising.
        for k in 0..5u32 {
            let t = ((tick + k * 23) % 90) as f32 / 90.0;
            let y = inner.y + inner.h - t * (inner.y + inner.h - surface);
            p.circle(inner.x + 14.0 + k as f32 * 17.0, y, 2.0 + (k % 3) as f32, Rgba(0xFF, 0xFF, 0xFF, 0x70));
        }
    }
    p.pop_clip();
    if st.charging {
        p.icon('\u{E945}', body, 40.0, Rgba(0xFF, 0xFF, 0xFF, 0xF0));
    }

    let x = body.x + body.w + 40.0;
    let w = area.x + area.w - x - 10.0;
    let big = TextStyle { size: 56.0, weight: 700, color: theme.text, ..TextStyle::default() };
    let percent = st.percent.map_or_else(|| tr("Plugged in").to_string(), |n| format!("{n}%"));
    // Words instead of a number are set smaller, to fit.
    let big = if st.percent.is_some() { big } else { TextStyle { size: 30.0, ..big } };
    p.text(&percent, RectF { x, y: area.y + 30.0, w, h: 70.0 }, &big);
    let line = TextStyle { size: 14.0, color: theme.subtext, align: Align::Left, ..TextStyle::default() };
    let status = if st.charging {
        tr("Charging").to_string()
    } else if st.plugged {
        tr("Plugged in").to_string()
    } else {
        st.left_s.map_or_else(|| tr("On battery").to_string(), |s| trf("About {} left", &[&hours(s)]))
    };
    p.text(&status, RectF { x, y: area.y + 104.0, w, h: 22.0 }, &line);
    let up = unsafe { GetTickCount64() } / 1000;
    p.text(&trf("Up time: {}", &[&hours(up)]), RectF { x, y: area.y + 132.0, w, h: 22.0 }, &line);
    if st.saver {
        p.text(tr("Energy saver is on"), RectF { x, y: area.y + 160.0, w, h: 22.0 }, &line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_hours_and_minutes() {
        assert_eq!(hours(300), "5 min");
        assert_eq!(hours(3 * 3600 + 300), "3 h 05 min");
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    #[test]
    fn the_liquid_follows_the_round_corners() {
        let r = RectF { x: 0.0, y: 0.0, w: 100.0, h: 200.0 };
        assert_eq!(column(r, 18.0, 50.0), (0.0, 200.0));
        assert_eq!(column(r, 18.0, 0.0), (18.0, 182.0));
        assert_eq!(column(r, 18.0, 100.0), (18.0, 182.0));
    }
}

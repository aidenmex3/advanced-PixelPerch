//! The app's side of the dock's panes: opening, drawing and input.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_ESCAPE, VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, KillTimer, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer, SetWindowPos, HWND_TOPMOST,
    WM_CHAR, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER,
};

use super::{App, allows_island_action};
use crate::config::Rgba;
use crate::events::{AppEvent, DockOpen};
use crate::layout::{RectF, SizeClass};
use crate::pane::start::{Mode, StartAction};
use crate::pane::{Pane, PaneKind, WM_PANE_CLOSE, battery, look};
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, drag_action, hit_test};
use crate::ui::painter::draw_on;
use crate::taskbar::geometry;

/// A click on the dock first takes the focus from the pane (closing it); this
/// long after, the same button doesn't open it again.
const REOPEN_AFTER_MS: u64 = 300;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ANIM: usize = 1;
/// How often the battery moves, and a highlight fades in.
const BATTERY_FRAME_MS: u32 = 60;
const GLOW_FRAME_MS: u32 = 16;
/// How far the wheel turns a slider in one notch.
const WHEEL_SLIDE: f32 = 0.04;
/// How far above and below a slider the wheel still turns it (DIP).
const ABOVE_SLIDER: f32 = 34.0;
const BELOW_SLIDER: f32 = 14.0;

fn point(lp: LPARAM) -> (i32, i32) {
    (i32::from(lp.0 as u16 as i16), i32::from((lp.0 >> 16) as u16 as i16))
}

impl App {
    pub(super) fn open_at_dock(&mut self, what: DockOpen, at: Option<(i32, i32)>) {
        let kind = match what {
            DockOpen::Controls => PaneKind::Hardware,
            DockOpen::Calendar => PaneKind::Calendar,
            DockOpen::Notifications => PaneKind::Notifications,
            DockOpen::Start => PaneKind::Start,
            DockOpen::Search => PaneKind::Search,
            DockOpen::StartMenu => PaneKind::Menu,
            DockOpen::Battery => PaneKind::Battery,
            DockOpen::Personalize => PaneKind::Personalize,
        };
        let at = at.unwrap_or_else(|| {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_err() {
                return (0, 0);
            }
            (pt.x, pt.y)
        });
        if !self.toggle_pane(kind, at) {
            // Windows' own panel, when ours can't open.
            match what {
                DockOpen::Controls | DockOpen::Battery => crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(b'A')]),
                DockOpen::Calendar | DockOpen::Notifications => crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(b'N')]),
                DockOpen::Start => crate::taskbar::winwatch::open_start(),
                DockOpen::Search => crate::taskbar::winwatch::open_search(),
                DockOpen::StartMenu => crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(b'X')]),
                DockOpen::Personalize => {}
            }
        }
    }

    /// The Windows key: our Start pane in the middle of the dock's edge.
    pub(super) fn on_win_key(&mut self) {
        let r = self.monitor.rect;
        if !self.toggle_pane(PaneKind::Start, ((r.left + r.right) / 2, r.bottom - 1)) {
            crate::taskbar::winwatch::open_start();
        }
    }

    fn pane_panel_index(&self, kind: PaneKind) -> Option<usize> {
        let id = match kind {
            PaneKind::Hardware => PanelId::Controls,
            PaneKind::Calendar => PanelId::Calendar,
            PaneKind::Notifications => PanelId::Notifications,
            PaneKind::Battery => PanelId::ScreenTime,
            _ => return None,
        };
        self.panels.iter().position(|p| p.id() == id)
    }

    fn with_pane_panel<R>(&mut self, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> Option<R> {
        let pane = self.pane.as_ref()?;
        let (kind, hwnd) = (pane.kind, pane.hwnd);
        let idx = self.pane_panel_index(kind);
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        match kind {
            PaneKind::Start | PaneKind::Search | PaneKind::Menu => Some(f(&mut self.start_panel, &mut ctx)),
            PaneKind::Personalize => Some(f(&mut self.personalize, &mut ctx)),
            _ => match idx {
                Some(i) => Some(f(self.panels[i].as_mut(), &mut ctx)),
                // The screen time, while it has no tab on the island.
                None if kind == PaneKind::Battery => self.activity.as_mut().map(|a| f(a.as_mut(), &mut ctx)),
                None => None,
            },
        }
    }

    fn can_show(&self, kind: PaneKind) -> bool {
        match kind {
            PaneKind::Hardware | PaneKind::Calendar | PaneKind::Notifications => self.pane_panel_index(kind).is_some(),
            _ => true,
        }
    }

    /// Opens the pane, or closes it when it is the one open. False when it
    /// can't be shown.
    fn toggle_pane(&mut self, kind: PaneKind, at: (i32, i32)) -> bool {
        if self.pane.as_ref().is_some_and(|p| p.kind == kind) {
            self.close_pane();
            return true;
        }
        if self.pane_closed.is_some_and(|(k, t)| k == kind && Self::now_ms().saturating_sub(t) < REOPEN_AFTER_MS) {
            return true;
        }
        if !self.can_show(kind) || !allows_island_action(self.paused, self.presence) {
            return false;
        }
        self.close_pane();
        // The island and a pane never share a panel at the same time.
        if self.size == SizeClass::Expanded {
            self.collapse();
        }
        let theme = look::theme(self.cfg.current.active_theme(), &self.cfg.current.pane);
        let mon = crate::monitors::enumerate().into_iter().find(|m| m.rect.contains(at.0, at.1)).unwrap_or_else(|| self.monitor.clone());
        let edge = self.cfg.current.taskbar.edge;
        let side = crate::taskbar::side().unwrap_or_else(|| geometry::resolve_side(edge, None));
        let dock = (side, self.cfg.current.taskbar.height + self.cfg.current.taskbar.gap);
        let size = kind.size(&self.cfg.current.pane);
        match Pane::open(&self.dev, &theme, kind, size, &mon, at, dock, self.hwnd()) {
            Ok(p) => self.pane = Some(p),
            Err(e) => {
                crate::log::debug(&format!("pane failed: {e}"));
                return false;
            }
        }
        self.start_panel.mode = match kind {
            PaneKind::Search => Mode::Search,
            PaneKind::Menu => Mode::Menu,
            _ => Mode::Start,
        };
        if kind.types() {
            self.start_panel.screen_time = self
                .panels
                .iter()
                .find(|p| p.id() == PanelId::ScreenTime)
                .or(self.activity.as_ref())
                .map(|p| p.minutes_this_week())
                .unwrap_or_default();
        }
        self.with_pane_panel(|p, ctx| p.on_open(ctx));
        self.draw_pane();
        if let Some(p) = &self.pane {
            unsafe {
                let _ = SetWindowPos(p.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
                let _ = SetForegroundWindow(p.hwnd);
                if kind == PaneKind::Battery {
                    SetTimer(Some(p.hwnd), TIMER_ANIM, BATTERY_FRAME_MS, None);
                }
            }
            // Grows out of the dock's side.
            let s = p.scale;
            let origin = windows::Foundation::Numerics::Vector2 { x: p.size.0 * s / 2.0, y: p.size.1 * s };
            if let Err(e) = p.visual.pop(origin, true) {
                crate::log::debug(&format!("pane animation failed: {e}"));
            }
        }
        if kind.types() {
            self.pane_action(&Action::Start(StartAction::Focus));
        }
        true
    }

    pub(super) fn close_pane(&mut self) {
        if self.pane.is_none() {
            return;
        }
        self.with_pane_panel(|p, ctx| p.on_close(ctx));
        if let Some(p) = self.pane.take() {
            self.pane_closed = Some((p.kind, Self::now_ms()));
        }
    }

    pub(super) fn draw_pane(&mut self) {
        let Some(mut pane) = self.pane.take() else { return };
        let kind = pane.kind;
        // While the look is being changed, it shows as it will be.
        let cfg = if kind == PaneKind::Personalize { self.personalize.now() } else { &self.cfg.current.pane };
        let theme = look::theme(self.cfg.current.active_theme(), cfg);
        let gradient = look::gradient(cfg);
        if let Err(e) = pane.visual.set_theme(&theme) {
            crate::log::debug(&format!("pane theme failed: {e}"));
        }
        let idx = self.pane_panel_index(kind);
        let area = RectF { x: 0.0, y: 0.0, w: pane.size.0, h: pane.size.1 };
        let mut hits = Vec::new();
        let (panels, start, person, activity) = (&mut self.panels, &mut self.start_panel, &mut self.personalize, &mut self.activity);
        let (hover, glow, tick) = (pane.hover, pane.glow, pane.tick);
        let res = draw_on(pane.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, pane.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(area.w);
            }
            if let Some((a, b)) = gradient {
                let alpha = theme.tint.3;
                p.fill_vertical(area, Rgba(a.0, a.1, a.2, alpha), Rgba(b.0, b.1, b.2, alpha));
            }
            match kind {
                PaneKind::Start | PaneKind::Search | PaneKind::Menu => start.draw(p, area, &mut hits),
                PaneKind::Personalize => person.draw(p, area, &mut hits),
                PaneKind::Battery => {
                    battery::draw(p, area, tick);
                    let below = RectF { y: battery::HEAD_H, h: area.h - battery::HEAD_H, ..area }.inset(16.0);
                    match (idx, activity.as_mut()) {
                        (Some(i), _) => panels[i].draw(p, below, &mut hits),
                        (None, Some(a)) => a.draw(p, below, &mut hits),
                        _ => {}
                    }
                }
                _ => {
                    if let Some(i) = idx {
                        let inset = if kind == PaneKind::Hardware { area } else { area.inset(14.0) };
                        panels[i].draw(p, inset, &mut hits);
                    }
                }
            }
            // What the pointer is over lights up.
            if let Some(r) = hover {
                let a = p.theme.accent;
                let fade = |max: f32| (max * glow) as u8;
                p.round_rect(r, 9.0, Rgba(a.0, a.1, a.2, fade(36.0)));
                p.round_rect_stroke(r, 9.0, 1.5, Rgba(a.0, a.1, a.2, fade(170.0)));
            }
        });
        if let Err(e) = res {
            crate::log::debug(&format!("pane drawing failed: {e}"));
        }
        // Kept for the wheel.
        self.pane_scroll = crate::ui::scroll::take();
        pane.hits = hits;
        self.pane = Some(pane);
    }

    fn pane_action(&mut self, a: &Action) {
        self.with_pane_panel(|p, ctx| p.on_action(a, ctx));
        let step = self.with_pane_panel(|p, _| p.glide_request()).flatten();
        if let (Some(crate::ui::glide::Request::By(by)), Some(info)) = (step, self.pane_scroll) {
            let to = (info.offset + by).clamp(0.0, info.max());
            self.with_pane_panel(|p, _| p.set_scroll(to));
        }
        self.draw_pane();
    }

    /// Turns the slider under or just by the pointer; false when there is none.
    fn wheel_slider(&mut self, delta: i32) -> bool {
        let Some(pane) = &self.pane else { return false };
        let (x, y) = pane.pointer;
        let near = pane.hits.iter().find(|h| {
            h.drag && x >= h.rect.x - 8.0 && x <= h.rect.x + h.rect.w + 8.0 && y >= h.rect.y - ABOVE_SLIDER && y <= h.rect.y + h.rect.h + BELOW_SLIDER
        });
        let Some(action) = near.map(|h| h.action.clone()) else { return false };
        let Some(level) = self.with_pane_panel(|p, _| p.slider_level(&action)).flatten() else { return false };
        let to = (level + delta as f32 / 120.0 * WHEEL_SLIDE).clamp(0.0, 1.0);
        self.pane_action(&drag_action(&action, to, true));
        true
    }

    /// Lights what is under the pointer, fading in.
    fn hover_at(&mut self, hwnd: HWND, x: f32, y: f32) {
        let Some(pane) = &mut self.pane else { return };
        pane.pointer = (x, y);
        let (w, h) = pane.size;
        // Not what only catches clicks around a menu.
        let over = hit_test(&pane.hits, x, y).filter(|r| !r.drag && r.rect.w * r.rect.h < w * h * 0.4).map(|r| r.rect);
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
        unsafe {
            let _ = TrackMouseEvent(&mut track);
        }
        if over == pane.hover {
            return;
        }
        pane.hover = over;
        pane.glow = 0.0;
        if pane.kind != PaneKind::Battery {
            unsafe {
                SetTimer(Some(hwnd), TIMER_ANIM, GLOW_FRAME_MS, None);
            }
        }
        self.draw_pane();
    }

    fn animate(&mut self, hwnd: HWND) {
        let Some(pane) = &mut self.pane else { return };
        pane.tick = pane.tick.wrapping_add(1);
        pane.glow = (pane.glow + 0.2).min(1.0);
        if pane.kind != PaneKind::Battery && pane.glow >= 1.0 {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            }
        }
        self.draw_pane();
    }

    pub fn pane_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.pane.as_ref().is_none_or(|p| p.hwnd != hwnd) {
            return None;
        }
        let pane = self.pane.as_mut()?;
        match msg {
            WM_PANE_CLOSE => self.close_pane(),
            WM_TIMER if wp.0 == TIMER_ANIM => self.animate(hwnd),
            WM_LBUTTONDOWN => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some(h) = hit_test(&pane.hits, x, y).filter(|h| h.drag).cloned() {
                    pane.dragging = Some((h.rect, h.action.clone()));
                    pane.hover = None;
                    unsafe {
                        SetCapture(hwnd);
                    }
                    let f = ((x - h.rect.x) / h.rect.w).clamp(0.0, 1.0);
                    self.pane_action(&drag_action(&h.action, f, false));
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                let drag = pane.dragging.clone();
                if let Some((r, a)) = drag {
                    self.pane_action(&drag_action(&a, ((x - r.x) / r.w).clamp(0.0, 1.0), false));
                } else {
                    self.with_pane_panel(|p, _| p.on_hover(x, y));
                    self.hover_at(hwnd, x, y);
                }
            }
            WM_MOUSELEAVE => {
                pane.hover = None;
                self.draw_pane();
            }
            WM_LBUTTONUP => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some((r, a)) = pane.dragging.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.pane_action(&drag_action(&a, ((x - r.x) / r.w).clamp(0.0, 1.0), true));
                } else if let Some(h) = hit_test(&pane.hits, x, y).cloned() {
                    pane.hover = None;
                    self.pane_action(&h.action);
                }
            }
            WM_RBUTTONUP => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some(Action::Start(StartAction::Open(i))) = hit_test(&pane.hits, x, y).map(|h| h.action.clone()) {
                    pane.hover = None;
                    self.with_pane_panel(|p, _| p.on_hover(x, y));
                    self.pane_action(&Action::Start(StartAction::Menu(i)));
                }
            }
            WM_MOUSEWHEEL => {
                let delta = i32::from((wp.0 >> 16) as u16 as i16);
                pane.hover = None;
                if !self.wheel_slider(delta) {
                    match self.pane_scroll {
                        Some(info) if info.bar => {
                            let to = (info.offset - delta as f32 / 120.0 * info.step).clamp(0.0, info.max());
                            self.with_pane_panel(|p, _| p.set_scroll(to));
                        }
                        _ => {
                            self.with_pane_panel(|p, _| p.on_wheel(delta));
                        }
                    }
                    self.draw_pane();
                }
            }
            WM_CHAR => {
                let c = super::joined(&mut self.half_char, wp.0 as u16);
                if c.is_some_and(|c| self.with_pane_panel(|p, ctx| p.on_char(c, ctx)) == Some(true)) {
                    if let Some(p) = &mut self.pane {
                        p.hover = None;
                    }
                    self.draw_pane();
                }
            }
            WM_KEYDOWN => {
                let key = VIRTUAL_KEY(wp.0 as u16);
                if key == VK_ESCAPE {
                    self.close_pane();
                } else if self.with_pane_panel(|p, ctx| p.on_key(key, ctx)) == Some(true) {
                    self.draw_pane();
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// News for the Start pane, and a redraw for whatever pane is open.
    pub(super) fn pane_event(&mut self, e: &AppEvent) {
        let Some(kind) = self.pane.as_ref().map(|p| p.kind) else { return };
        let hwnd = self.pane.as_ref().map(|p| p.hwnd).unwrap_or_default();
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        self.start_panel.on_event(e, &mut ctx);
        if kind == PaneKind::Battery
            && let Some(a) = &mut self.activity
        {
            a.on_event(e, &mut ctx);
        }
        if self.pane.as_ref().is_some_and(|p| p.dragging.is_none()) {
            self.draw_pane();
        }
    }
}

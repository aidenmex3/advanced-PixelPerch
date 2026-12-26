//! The app's side of the dock's panes: opening, drawing and input.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_ESCAPE, VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer, SetWindowPos, HWND_TOPMOST,
    WM_CHAR, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_TIMER,
};

use super::{App, allows_island_action};
use crate::config::{DockClose, Rgba};
use crate::events::{AppEvent, DockOpen};
use crate::layout::{RectF, SizeClass};
use crate::pane::start::{Mode, StartAction};
use crate::pane::{Pane, PaneKind, WM_PANE_CLOSE, battery, look};
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion, drag_action, drag_fraction, hit_test};
use crate::ui::painter::{draw_on, mirror_x};
use crate::taskbar::geometry;

/// A click on the dock first takes the focus from the pane (closing it); this
/// long after, the same button doesn't open it again.
const REOPEN_AFTER_MS: u64 = 300;
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER_ANIM: usize = 1;
/// How often the battery moves.
const BATTERY_FRAME_MS: u32 = 60;
/// Looks whether the pointer has left a pane that closes by itself.
const TIMER_LEFT: usize = 2;
const LEFT_EVERY_MS: u32 = 200;
/// This many looks away, and it closes.
const LEFT_LOOKS: u8 = 4;
/// The light under the pointer, as the island's.
const HOVER_ALPHA: u8 = 0x1C;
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
            Ok(p) => {
                self.pane = Some(p);
                // The dock it came from stays out with it.
                crate::taskbar::set_pane(Some(mon.id.clone()));
            }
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
                if self.cfg.current.taskbar.close == DockClose::Leave {
                    SetTimer(Some(p.hwnd), TIMER_LEFT, LEFT_EVERY_MS, None);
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
            crate::taskbar::set_pane(None);
        }
    }

    pub(super) fn draw_pane(&mut self) {
        let Some(mut pane) = self.pane.take() else { return };
        let kind = pane.kind;
        // While the look is being changed, it shows as it will be.
        let cfg = if kind == PaneKind::Personalize { self.personalize.now() } else { &self.cfg.current.pane };
        let base = self.cfg.current.active_theme();
        let theme = look::theme(&base.coloured(cfg, base.blur), cfg);
        if let Err(e) = pane.visual.set_theme(&theme) {
            crate::log::debug(&format!("pane theme failed: {e}"));
        }
        let idx = self.pane_panel_index(kind);
        let area = RectF { x: 0.0, y: 0.0, w: pane.size.0, h: pane.size.1 };
        let mut hits = Vec::new();
        let (panels, start, person, activity) = (&mut self.panels, &mut self.start_panel, &mut self.personalize, &mut self.activity);
        let tick = pane.tick;
        let mut shapes = Vec::new();
        let res = draw_on(pane.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, pane.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(area.w);
            }
            p.keep_shapes();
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
            shapes = p.take_shapes();
        });
        if let Err(e) = res {
            crate::log::debug(&format!("pane drawing failed: {e}"));
        }
        // Kept for the wheel.
        self.pane_scroll = crate::ui::scroll::take();
        pane.hits = hits;
        pane.hover.set_area(area);
        pane.hover.set_shapes(shapes);
        self.pane = Some(pane);
        // What is under a pointer that stands still may have changed.
        self.light_pane(true);
    }

    /// Puts the light under what the pointer is on; `again` also when the
    /// place hasn't changed.
    fn light_pane(&mut self, again: bool) {
        let text = self.cfg.current.active_theme().text;
        let Some(pane) = &mut self.pane else { return };
        // A field being typed in takes no light over its words.
        let hits: Vec<HitRegion> = pane.hits.iter().filter(|h| h.action != Action::Start(StartAction::Focus)).cloned().collect();
        let changed = pane.hover.sync(&hits);
        if !changed && !again {
            return;
        }
        let (s, w) = (pane.scale, pane.size.0);
        let lit = pane.hover.lit().map(|(r, radius)| {
            let r = if crate::i18n::rtl() { mirror_x(r, w) } else { r };
            (RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s }, radius * s)
        });
        let (r, radius) = lit.unzip();
        let c = Rgba(text.0, text.1, text.2, HOVER_ALPHA);
        if let Err(e) = pane.visual.set_hover(r, radius.unwrap_or(0.0), c, crate::ui::hover::animations_on()) {
            crate::log::debug(&format!("pane hover failed: {e}"));
        }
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

    /// The pointer moved over the pane.
    fn hover_at(&mut self, hwnd: HWND, x: f32, y: f32) {
        let Some(pane) = &mut self.pane else { return };
        pane.pointer = (x, y);
        pane.hover.set_pointer(Some((x, y)));
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
        unsafe {
            let _ = TrackMouseEvent(&mut track);
        }
        self.light_pane(false);
    }

    fn animate(&mut self) {
        let Some(pane) = &mut self.pane else { return };
        pane.tick = pane.tick.wrapping_add(1);
        self.draw_pane();
    }

    /// Closes a pane the pointer has been on and left, with its dock.
    fn look_left(&mut self) {
        let Some(pane) = &mut self.pane else { return };
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() || pane.dragging.is_some() {
            return;
        }
        let mut r = RECT::default();
        let on_pane = unsafe { GetWindowRect(pane.hwnd, &mut r) }.is_ok() && pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom;
        if on_pane || crate::taskbar::over_dock(pt.x, pt.y) {
            (pane.seen, pane.away) = (true, 0);
        } else if pane.seen {
            pane.away += 1;
            if pane.away >= LEFT_LOOKS {
                self.close_pane();
            }
        }
    }

    pub fn pane_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.pane.as_ref().is_none_or(|p| p.hwnd != hwnd) {
            return None;
        }
        let pane = self.pane.as_mut()?;
        match msg {
            WM_PANE_CLOSE => self.close_pane(),
            WM_TIMER if wp.0 == TIMER_ANIM => self.animate(),
            WM_TIMER if wp.0 == TIMER_LEFT => self.look_left(),
            WM_LBUTTONDOWN => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some(h) = hit_test(&pane.hits, x, y).filter(|h| h.drag).cloned() {
                    pane.dragging = Some((h.rect, h.action.clone()));
                    pane.hover.set_pointer(None);
                    unsafe {
                        SetCapture(hwnd);
                    }
                    let f = drag_fraction(h.rect, x, y);
                    self.pane_action(&drag_action(&h.action, f, false));
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                let drag = pane.dragging.clone();
                if let Some((r, a)) = drag {
                    self.pane_action(&drag_action(&a, drag_fraction(r, x, y), false));
                } else {
                    self.with_pane_panel(|p, _| p.on_hover(x, y));
                    self.hover_at(hwnd, x, y);
                }
            }
            WM_MOUSELEAVE => {
                pane.hover.set_pointer(None);
                self.light_pane(false);
            }
            WM_LBUTTONUP => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some((r, a)) = pane.dragging.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.pane_action(&drag_action(&a, drag_fraction(r, x, y), true));
                } else if let Some(h) = hit_test(&pane.hits, x, y).cloned() {
                    self.pane_action(&h.action);
                }
            }
            WM_RBUTTONUP => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some(Action::Start(StartAction::Open(i))) = hit_test(&pane.hits, x, y).map(|h| h.action.clone()) {
                    self.with_pane_panel(|p, _| p.on_hover(x, y));
                    self.pane_action(&Action::Start(StartAction::Menu(i)));
                }
            }
            WM_MOUSEWHEEL => {
                let delta = i32::from((wp.0 >> 16) as u16 as i16);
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

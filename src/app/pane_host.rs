//! The app's side of the dock's panes: opening, drawing and input.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_ESCAPE, VK_LWIN};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, HWND_TOPMOST, WM_CHAR, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP,
};

use super::{App, allows_island_action};
use crate::events::{AppEvent, DockOpen};
use crate::layout::{RectF, SizeClass};
use crate::pane::start::StartAction;
use crate::pane::{Pane, PaneKind, WM_PANE_CLOSE};
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, drag_action, hit_test};
use crate::ui::painter::draw_on;

/// A click on the dock first takes the focus from the pane (closing it); this
/// long after, the same button doesn't open it again.
const REOPEN_AFTER_MS: u64 = 300;

fn point(lp: LPARAM) -> (i32, i32) {
    (i32::from(lp.0 as u16 as i16), i32::from((lp.0 >> 16) as u16 as i16))
}

impl App {
    pub(super) fn open_at_dock(&mut self, what: DockOpen) {
        let kind = match what {
            DockOpen::Controls => PaneKind::Hardware,
            DockOpen::Calendar => PaneKind::Calendar,
            DockOpen::Notifications => PaneKind::Notifications,
            DockOpen::Start | DockOpen::Search => PaneKind::Start,
        };
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        if !self.toggle_pane(kind, (pt.x, pt.y)) {
            // Windows' own panel, when ours can't open.
            match what {
                DockOpen::Controls => crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(b'A')]),
                DockOpen::Calendar | DockOpen::Notifications => crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(b'N')]),
                DockOpen::Start => crate::taskbar::winwatch::open_start(),
                DockOpen::Search => crate::taskbar::winwatch::open_search(),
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
            PaneKind::Start => return None,
            PaneKind::Hardware => PanelId::Controls,
            PaneKind::Calendar => PanelId::Calendar,
            PaneKind::Notifications => PanelId::Notifications,
        };
        self.panels.iter().position(|p| p.id() == id)
    }

    fn with_pane_panel<R>(&mut self, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> Option<R> {
        let pane = self.pane.as_ref()?;
        let (kind, hwnd) = (pane.kind, pane.hwnd);
        let idx = self.pane_panel_index(kind);
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        match idx {
            Some(i) => Some(f(self.panels[i].as_mut(), &mut ctx)),
            None if kind == PaneKind::Start => Some(f(&mut self.start_panel, &mut ctx)),
            None => None,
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
        let has = kind == PaneKind::Start || self.pane_panel_index(kind).is_some();
        if !has || !allows_island_action(self.paused, self.presence) {
            return false;
        }
        self.close_pane();
        // The island and a pane never share a panel at the same time.
        if self.size == SizeClass::Expanded {
            self.collapse();
        }
        let theme = self.cfg.current.active_theme().clone();
        let mon = crate::monitors::enumerate().into_iter().find(|m| m.rect.contains(at.0, at.1)).unwrap_or_else(|| self.monitor.clone());
        let bar = self.cfg.current.taskbar.height + self.cfg.current.taskbar.gap;
        match Pane::open(&self.dev, &theme, kind, &mon, at, bar, self.hwnd()) {
            Ok(p) => self.pane = Some(p),
            Err(e) => {
                crate::log::debug(&format!("pane failed: {e}"));
                return false;
            }
        }
        self.with_pane_panel(|p, ctx| p.on_open(ctx));
        self.draw_pane();
        if let Some(p) = &self.pane {
            unsafe {
                let _ = SetWindowPos(p.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
                let _ = SetForegroundWindow(p.hwnd);
            }
            // Grows out of the dock's side.
            let s = p.scale;
            let origin = windows::Foundation::Numerics::Vector2 { x: p.size.0 * s / 2.0, y: p.size.1 * s };
            if let Err(e) = p.visual.pop(origin, true) {
                crate::log::debug(&format!("pane animation failed: {e}"));
            }
        }
        if kind == PaneKind::Start {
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
        let theme = self.cfg.current.active_theme().clone();
        let idx = self.pane_panel_index(pane.kind);
        let area = RectF { x: 0.0, y: 0.0, w: pane.size.0, h: pane.size.1 };
        let mut hits = Vec::new();
        let (panels, start) = (&mut self.panels, &mut self.start_panel);
        let kind = pane.kind;
        let res = draw_on(pane.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, pane.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(area.w);
            }
            match idx {
                Some(i) => {
                    let inset = if kind == PaneKind::Hardware { area } else { area.inset(14.0) };
                    panels[i].draw(p, inset, &mut hits);
                }
                None => start.draw(p, area, &mut hits),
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
        // The media buttons of the hardware pane belong to the music panel.
        if matches!(a, Action::Music(_)) {
            let hwnd = self.hwnd();
            let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
            if let Some(m) = self.panels.iter_mut().find(|p| p.id() == PanelId::Music) {
                m.on_action(a, &mut ctx);
            }
        } else {
            self.with_pane_panel(|p, ctx| p.on_action(a, ctx));
            let step = self.with_pane_panel(|p, _| p.glide_request()).flatten();
            if let (Some(crate::ui::glide::Request::By(by)), Some(info)) = (step, self.pane_scroll) {
                let to = (info.offset + by).clamp(0.0, info.max());
                self.with_pane_panel(|p, _| p.set_scroll(to));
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
            WM_LBUTTONDOWN => {
                let (x, y) = point(lp);
                let (x, y) = pane.to_dip(x, y);
                if let Some(h) = hit_test(&pane.hits, x, y).filter(|h| h.drag).cloned() {
                    pane.dragging = Some((h.rect, h.action.clone()));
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
                }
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
        if self.pane.is_none() {
            return;
        }
        let hwnd = self.pane.as_ref().map(|p| p.hwnd).unwrap_or_default();
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        self.start_panel.on_event(e, &mut ctx);
        if self.pane.as_ref().is_some_and(|p| p.dragging.is_none()) {
            self.draw_pane();
        }
    }
}

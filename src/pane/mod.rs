//! Dedicated flyout panes beside the dock: Start, Settings, Hardware,
//! Calendar and Notifications. Each is a window of its own; the island is
//! left where it is. The app draws into it and handles its input
//! (`app/pane_host.rs`).

pub mod battery;
pub mod look;
pub mod personalize;
pub mod smart;
pub mod start;
pub mod usage;
pub mod winkey;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, IDC_ARROW, LoadCursorW, PostMessageW,
    RegisterClassExW, SetWindowLongPtrW, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CLOSE, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use crate::config::{PaneCfg, Theme};
use crate::layout::RectI;
use crate::monitors::MonitorInfo;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::taskbar::geometry::{self, Side};
use crate::ui::hit::{Action, HitRegion};

const CLASS: PCWSTR = w!("PixelPerchPane");
/// The pane lost the focus, or was asked to close.
pub const WM_PANE_CLOSE: u32 = WM_APP + 90;
const RADIUS: f32 = 18.0;
const GAP: f32 = 10.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaneKind {
    Start,
    Search,
    /// Start's right-click menu.
    Menu,
    Hardware,
    Calendar,
    Notifications,
    Battery,
    Personalize,
}

impl PaneKind {
    /// The size asked for (DIP).
    pub fn size(self, cfg: &PaneCfg) -> (f32, f32) {
        match self {
            PaneKind::Start => (680.0, 720.0),
            PaneKind::Search => (700.0, 560.0),
            PaneKind::Menu => (260.0, 600.0),
            PaneKind::Hardware => (460.0, cfg.hardware_height.clamp(600.0, 1000.0)),
            PaneKind::Calendar => (600.0, 420.0),
            // The screen's whole height, as Windows' old action centre.
            PaneKind::Notifications => (400.0, 4000.0),
            PaneKind::Battery => (660.0, 700.0),
            PaneKind::Personalize => (460.0, 700.0),
        }
    }

    /// The panes that have a search field to type into.
    pub fn types(self) -> bool {
        matches!(self, PaneKind::Start | PaneKind::Search)
    }
}

/// Where a pane goes: beside the dock on the screen's `side`, `bar` DIP
/// thick. The side is the dock's own: a button in a corner is as near another
/// edge. Returns the rectangle in physical pixels.
pub fn place(screen: RectI, scale: f32, at: (i32, i32), (side, bar): (Side, f32), size: (f32, f32), centred: bool) -> RectI {
    let px = |d: f32| (d * scale).round() as i32;
    let (x, y) = at;
    let (gap, thick) = (px(GAP), px(bar));
    let w = px(size.0).min(screen.width() - 2 * gap);
    let room = if side.is_vertical() { screen.height() } else { screen.height() - thick };
    let h = px(size.1).min(room - 2 * gap);
    let anchor = match side {
        Side::Bottom => RectI { left: x, top: screen.bottom - thick, right: x, bottom: screen.bottom },
        Side::Top => RectI { left: x, top: screen.top, right: x, bottom: screen.top + thick },
        Side::Left => RectI { left: screen.left, top: y, right: screen.left + thick, bottom: y },
        Side::Right => RectI { left: screen.right - thick, top: y, right: screen.right, bottom: y },
    };
    if centred {
        geometry::beside(anchor, w, h, screen, gap, side)
    } else {
        geometry::flyout_rect(anchor, w, h, screen, gap, side)
    }
}

pub struct Pane {
    pub hwnd: HWND,
    pub kind: PaneKind,
    pub visual: IslandVisual,
    pub scale: f32,
    /// Its size (DIP).
    pub size: (f32, f32),
    pub hits: Vec<HitRegion>,
    pub dragging: Option<(crate::layout::RectF, Action)>,
    /// What the pointer is over, and how far its highlight has faded in.
    pub hover: Option<crate::layout::RectF>,
    pub glow: f32,
    /// Where the pointer was last (DIP).
    pub pointer: (f32, f32),
    /// Counts the animation's frames.
    pub tick: u32,
}

impl Pane {
    /// A hidden pane; `app` is the window whose `App` handles its input.
    #[allow(clippy::too_many_arguments)]
    pub fn open(dev: &RenderDevice, theme: &Theme, kind: PaneKind, size: (f32, f32), mon: &MonitorInfo, at: (i32, i32), dock: (Side, f32), app: HWND) -> Result<Pane> {
        register_class();
        let s = mon.scale;
        // Notifications stand at the screen's far side; the rest over what
        // was clicked.
        let at = if kind == PaneKind::Notifications { (if crate::i18n::rtl() { mon.rect.left } else { mon.rect.right }, at.1) } else { at };
        let r = place(mon.rect, s, at, dock, size, true);
        let (w, h) = (r.width(), r.height());
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("PixelPerch pane"),
                WS_POPUP,
                r.left,
                r.top,
                w,
                h,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app.0 as isize);
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), size_of::<BOOL>() as u32);
        }
        let built = (|| {
            let mut visual = IslandVisual::new(dev, hwnd)?;
            visual.set_theme(theme)?;
            visual.resize_content(dev, w as f32, h as f32)?;
            let size = windows::Foundation::Numerics::Vector2 { x: w as f32, y: h as f32 };
            visual.set_shape(size, Default::default(), RADIUS * s, None, 0.0, false)?;
            Ok::<_, windows::core::Error>(visual)
        })();
        match built {
            Ok(visual) => Ok(Pane {
                hwnd,
                kind,
                visual,
                scale: s,
                size: (w as f32 / s, h as f32 / s),
                hits: Vec::new(),
                dragging: None,
                hover: None,
                glow: 0.0,
                pointer: (-1.0, -1.0),
                tick: 0,
            }),
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    pub fn corner(&self) -> f32 {
        RADIUS * self.scale
    }

    /// A client point (physical px) in DIP, as what is drawn counts it.
    pub fn to_dip(&self, x: i32, y: i32) -> (f32, f32) {
        let x = x as f32 / self.scale;
        (if crate::i18n::rtl() { self.size.0 - x } else { x }, y as f32 / self.scale)
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn register_class() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let post_close = || {
            let _ = PostMessageW(Some(hwnd), WM_PANE_CLOSE, WPARAM(0), LPARAM(0));
        };
        if msg == WM_CLOSE || (msg == WM_ACTIVATE && (wp.0 & 0xFFFF) as u32 == WA_INACTIVE) {
            post_close();
            return LRESULT(0);
        }
        let app = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
        if !app.is_invalid() {
            match crate::window::overlay::with_app(app, |a| a.pane_message(hwnd, msg, wp, lp)) {
                Some(Some(r)) => return r,
                // The app is busy: close a moment later.
                None if msg == WM_PANE_CLOSE => post_close(),
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_stay_on_screen_and_clear_of_the_dock() {
        let screen = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let size = PaneKind::Start.size(&PaneCfg::default());
        // The corners are as near a side edge as the dock's.
        for at in [(5, 1060), (960, 1060), (1915, 1060)] {
            let r = place(screen, 1.0, at, (Side::Bottom, 54.0), size, true);
            assert!(r.left >= 0 && r.right <= 1920 && r.top >= 0 && r.bottom <= 1026, "{r:?}");
        }
        let r = place(screen, 1.0, (20, 1075), (Side::Left, 54.0), size, true);
        assert!(r.left >= 54 && r.bottom <= 1080, "{r:?}");
    }
}

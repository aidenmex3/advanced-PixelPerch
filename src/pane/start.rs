//! The Start pane: search, pinned apps, all apps, a right-click menu, a
//! settings page with search, virtual desktops and power.

use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LEFT, VK_LWIN, VK_RIGHT, VK_TAB};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use crate::controls::system::{self, send_keys};
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::image::upload_pbgra;
use crate::search::index::Files;
use crate::search::pages::{self, PAGES};
use crate::search::shell::Shell;
use crate::search::{AppItem, Found, News, Target, rank};
use crate::taskbar::pins;
use crate::ui::field::{Field, MAX_TEXT};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::window::tray::TrayCommand;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Lock,
    Sleep,
    Restart,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StartAction {
    Focus,
    /// An entry of what is shown.
    Open(usize),
    /// Its right-click menu.
    Menu(usize),
    MenuOpen,
    MenuPin,
    MenuMove(i8),
    MenuAdmin,
    MenuUninstall,
    CloseMenu,
    SettingsPage,
    Back,
    OwnSettings,
    Power(Power),
    /// -1: the desktop before, 1: the next, 0: Task view, 2: a new one.
    Desktop(i8),
}

/// File questions are numbered apart from the Search tab's.
const FIRST_QUESTION: u64 = 1 << 40;
const ICON_PX: i32 = 32;
const PAD: f32 = 16.0;
const FIELD_H: f32 = 36.0;
const ROW_H: f32 = 34.0;
const CELL_W: f32 = 94.0;
const CELL_H: f32 = 74.0;
const FOOT_H: f32 = 40.0;
const MENU_W: f32 = 190.0;

#[derive(Default)]
pub struct StartPanel {
    field: Field,
    shell: Option<Shell>,
    files_index: Option<Files>,
    apps: Vec<AppItem>,
    files: Vec<String>,
    asked: u64,
    pinned: Vec<String>,
    shown: Vec<Found>,
    icons: HashMap<String, ID2D1Bitmap1>,
    asked_icons: HashSet<String>,
    scroll: f32,
    settings: bool,
    /// The entry the menu is for, and where it was opened.
    menu: Option<(Found, f32, f32)>,
    pointer: (f32, f32),
    /// Restart and Shut down ask for a second click.
    sure: Option<Power>,
}

fn icon_key(t: &Target) -> Option<String> {
    match t {
        Target::App(id) => Some(format!("shell:AppsFolder\\{id}")),
        Target::File(p) => Some(p.clone()),
        _ => None,
    }
}

fn app_found(a: &AppItem) -> Found {
    Found { name: a.name.clone(), detail: "App".into(), target: Target::App(a.id.clone()) }
}

fn faint(c: crate::config::Rgba, a: u8) -> crate::config::Rgba {
    crate::config::Rgba(c.0, c.1, c.2, a)
}

fn run_system(exe: &str, args: &[&str]) {
    if let Some(path) = system::system32(exe) {
        if let Err(e) = std::process::Command::new(path).args(args).creation_flags(CREATE_NO_WINDOW.0).spawn() {
            crate::log::debug(&format!("start pane: {e}"));
        }
    }
}

impl StartPanel {
    pub fn new() -> Self {
        StartPanel { field: Field::with_room(MAX_TEXT), asked: FIRST_QUESTION, ..Default::default() }
    }

    fn typed(&self) -> &str {
        self.field.text.trim()
    }

    fn look(&mut self) {
        self.asked += 1;
        self.scroll = 0.0;
        self.menu = None;
        if let Some(i) = &self.files_index {
            i.ask(self.asked, &self.field.text);
        }
        self.files.clear();
    }

    fn want_icon(&mut self, t: &Target) {
        if let (Some(shell), Some(of)) = (&self.shell, icon_key(t))
            && self.asked_icons.insert(of.clone())
        {
            shell.icon(&of, ICON_PX);
        }
    }

    fn save_pins(&self) {
        let list = crate::settings::edit::toml_array(&self.pinned);
        if let Err(e) = crate::settings::edit::save_key("pane", "pinned", &list) {
            crate::log::debug(&format!("start pane: pins not saved: {e:?}"));
        }
    }

    fn open(&mut self, f: &Found, ctx: &Ctx) {
        let done = match &f.target {
            Target::App(id) => pins::launch_app(id),
            Target::File(path) => pins::launch(path),
            Target::Page(a) => {
                system::open(&pages::tool_path(a).unwrap_or_else(|| a.to_string()));
                true
            }
            Target::Web(words) => {
                let q: String = words.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                system::open(&format!("https://www.bing.com/search?q={q}"));
                true
            }
            Target::Answer(_) | Target::Window(_) => false,
        };
        if done {
            self.field.let_go();
            ctx.tx.send(AppEvent::CloseIsland);
        }
    }

    fn icon(&self, p: &mut Painter, r: RectF, t: &Target) {
        match icon_key(t).and_then(|k| self.icons.get(&k)) {
            Some(b) => p.scaled_image(b, r),
            None => {
                let glyph = match t {
                    Target::Page(_) => '\u{E713}',
                    Target::File(_) => '\u{E8A5}',
                    Target::Web(_) => '\u{E774}',
                    _ => '\u{E71D}',
                };
                let c = p.theme.subtext;
                p.icon(glyph, r, r.h * 0.7, c);
            }
        }
    }

    fn entry(&mut self, f: Found) -> usize {
        self.want_icon(&f.target);
        self.shown.push(f);
        self.shown.len() - 1
    }

    fn row(&mut self, p: &mut Painter, r: RectF, f: Found, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let i = self.entry(f);
        let f = &self.shown[i];
        self.icon(p, RectF { x: r.x + 8.0, y: r.y + 7.0, w: 20.0, h: 20.0 }, &f.target);
        let t = TextStyle { size: 13.0, color: theme.text, ..TextStyle::default() };
        p.text(f.shown_name(), RectF { x: r.x + 38.0, w: r.w - 130.0, ..r }, &t);
        let d = TextStyle { size: 11.0, color: theme.subtext, align: Align::Right, ..TextStyle::default() };
        p.text(f.shown_detail(), RectF { x: r.x + r.w - 90.0, w: 82.0, ..r }, &d);
        hits.push(HitRegion { rect: r, action: Action::Start(StartAction::Open(i)), drag: false });
    }

    fn button(p: &mut Painter, r: RectF, text: &str, a: StartAction, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, 8.0, faint(theme.text, 0x14));
        let t = TextStyle { size: 11.5, color: theme.text, align: Align::Center, ..TextStyle::default() };
        p.text(text, r, &t);
        hits.push(HitRegion { rect: r, action: Action::Start(a), drag: false });
    }

    /// A list that scrolls inside `view`; rows out of view take no clicks.
    fn list(&mut self, p: &mut Painter, view: RectF, all: Vec<Found>, hits: &mut Vec<HitRegion>) {
        let total = all.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (total - view.h).max(0.0));
        crate::ui::scroll::report(view, self.scroll, total, false, ROW_H * 2.0);
        p.push_clip(view);
        let first = (self.scroll / ROW_H) as usize;
        let from = hits.len();
        let count = (view.h / ROW_H) as usize + 2;
        for (k, f) in all.into_iter().enumerate().skip(first).take(count) {
            let r = RectF { y: view.y + k as f32 * ROW_H - self.scroll, h: ROW_H, ..view };
            self.row(p, r, f, hits);
        }
        p.pop_clip();
        for h in &mut hits[from..] {
            let top = h.rect.y.max(view.y);
            h.rect.h = (h.rect.y + h.rect.h).min(view.y + view.h) - top;
            h.rect.y = top;
        }
    }

    fn head(p: &mut Painter, r: RectF, text: &str) {
        let c = p.theme.subtext;
        p.text(text, r, &TextStyle { size: 11.5, weight: 600, color: c, ..TextStyle::default() });
    }

    fn draw_home(&mut self, p: &mut Painter, body: RectF, hits: &mut Vec<HitRegion>) {
        Self::head(p, RectF { h: 20.0, ..body }, "Pinned  (right-click any app to pin it)");
        let cols = ((body.w / CELL_W) as usize).max(1);
        let pinned: Vec<Found> = self.pinned.iter().filter_map(|id| self.apps.iter().find(|a| &a.id == id)).map(app_found).take(cols * 3).collect();
        let rows = pinned.len().div_ceil(cols).max(1);
        let theme = p.theme.clone();
        for (k, f) in pinned.into_iter().enumerate() {
            let cell = RectF { x: body.x + (k % cols) as f32 * CELL_W, y: body.y + 24.0 + (k / cols) as f32 * CELL_H, w: CELL_W, h: CELL_H };
            let i = self.entry(f);
            let f = &self.shown[i];
            self.icon(p, RectF { x: cell.x + (cell.w - 30.0) / 2.0, y: cell.y + 10.0, w: 30.0, h: 30.0 }, &f.target);
            let t = TextStyle { size: 11.0, color: theme.text, align: Align::Center, ..TextStyle::default() };
            p.text(&f.name, RectF { x: cell.x + 3.0, y: cell.y + 46.0, w: cell.w - 6.0, h: 18.0 }, &t);
            hits.push(HitRegion { rect: cell, action: Action::Start(StartAction::Open(i)), drag: false });
        }
        let y = body.y + 24.0 + rows as f32 * CELL_H + 6.0;
        Self::head(p, RectF { y, h: 20.0, ..body }, "All apps");
        let mut all: Vec<Found> = self.apps.iter().map(app_found).collect();
        all.sort_by_key(|f| f.name.to_lowercase());
        self.list(p, RectF { y: y + 24.0, h: (body.y + body.h - y - 24.0).max(0.0), ..body }, all, hits);
    }

    fn settings_list(&self) -> Vec<Found> {
        let q = self.typed().to_lowercase();
        PAGES
            .iter()
            .filter(|pg| q.is_empty() || pg.name.to_lowercase().contains(&q) || pg.also.to_lowercase().contains(&q))
            .map(|pg| Found { name: pg.name.into(), detail: "Settings".into(), target: Target::Page(pg.address) })
            .collect()
    }

    fn draw_menu(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let Some((f, x, y)) = self.menu.clone() else { return };
        let app = match &f.target {
            Target::App(id) => Some(id.clone()),
            _ => None,
        };
        let at = app.as_ref().and_then(|id| self.pinned.iter().position(|p| p == id));
        let mut items = vec![("Open", StartAction::MenuOpen)];
        if app.is_some() {
            items.push((if at.is_some() { "Unpin" } else { "Pin to Start" }, StartAction::MenuPin));
            if at.is_some() {
                items.push(("Move left", StartAction::MenuMove(-1)));
                items.push(("Move right", StartAction::MenuMove(1)));
            }
            items.push(("Run as administrator", StartAction::MenuAdmin));
            items.push(("Uninstall...", StartAction::MenuUninstall));
        }
        let h = items.len() as f32 * 28.0 + 8.0;
        let r = RectF { x: x.min(area.x + area.w - MENU_W), y: y.min(area.y + area.h - h), w: MENU_W, h };
        // A click anywhere else only closes the menu.
        hits.push(HitRegion { rect: area, action: Action::Start(StartAction::CloseMenu), drag: false });
        let theme = p.theme.clone();
        let dark = u16::from(theme.text.0) + u16::from(theme.text.1) + u16::from(theme.text.2) > 384;
        p.round_rect(r, 10.0, if dark { crate::config::Rgba(0x2A, 0x2A, 0x2E, 0xFF) } else { crate::config::Rgba(0xF6, 0xF6, 0xF8, 0xFF) });
        for (k, (label, a)) in items.into_iter().enumerate() {
            let row = RectF { x: r.x + 4.0, y: r.y + 4.0 + k as f32 * 28.0, w: r.w - 8.0, h: 28.0 };
            let t = TextStyle { size: 12.0, color: theme.text, ..TextStyle::default() };
            p.text(label, RectF { x: row.x + 10.0, ..row }, &t);
            hits.push(HitRegion { rect: row, action: Action::Start(a), drag: false });
        }
    }
}

impl Panel for StartPanel {
    fn id(&self) -> PanelId {
        PanelId::Search
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let shell = self.shell.get_or_insert_with(|| Shell::start(ctx.tx.clone()));
        shell.apps();
        self.files_index.get_or_insert_with(|| Files::start(ctx.tx.clone()));
        self.pinned = ctx.cfg.pane.pinned.clone();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        self.field.text.clear();
        self.files.clear();
        self.shown.clear();
        self.menu = None;
        self.sure = None;
        self.settings = false;
        self.scroll = 0.0;
        self.asked += 1;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        self.shown.clear();
        let inner = area.inset(PAD);
        let bar = RectF { h: FIELD_H, ..inner };
        p.round_rect(bar, FIELD_H / 2.0, faint(theme.text, if self.field.active() { 0x20 } else { 0x14 }));
        p.icon('\u{E721}', RectF { x: bar.x + 8.0, w: 28.0, ..bar }, 14.0, theme.subtext);
        let hint = if self.settings { "Search settings" } else { "Search apps, settings and files" };
        self.field.draw(p, RectF { x: bar.x + 40.0, w: bar.w - 52.0, ..bar }, hint, 14.0);
        hits.push(HitRegion { rect: bar, action: Action::Start(StartAction::Focus), drag: false });

        let top = bar.y + FIELD_H + 12.0;
        let body = RectF { y: top, h: (inner.y + inner.h - FOOT_H - top).max(0.0), ..inner };
        if self.settings {
            Self::button(p, RectF { w: 70.0, h: 26.0, ..body }, "Back", StartAction::Back, hits);
            Self::button(p, RectF { x: body.x + 78.0, w: 160.0, h: 26.0, ..body }, "PixelPerch settings", StartAction::OwnSettings, hits);
            let list = self.settings_list();
            self.list(p, RectF { y: body.y + 34.0, h: (body.h - 34.0).max(0.0), ..body }, list, hits);
        } else if !self.typed().is_empty() {
            let found = rank(&self.apps, &self.files, &self.field.text);
            self.list(p, body, found, hits);
        } else {
            self.draw_home(p, body, hits);
        }

        let y = inner.y + inner.h - 28.0;
        let mut x = inner.x;
        let foot = |p: &mut Painter, x: &mut f32, w: f32, text: &str, a: StartAction, hits: &mut Vec<HitRegion>| {
            let at = *x;
            *x += w + 4.0;
            let x = at;
            Self::button(p, RectF { x, y, w, h: 28.0 }, text, a, hits);
        };
        foot(p, &mut x, 28.0, "<", StartAction::Desktop(-1), hits);
        foot(p, &mut x, 68.0, "Desktops", StartAction::Desktop(0), hits);
        foot(p, &mut x, 28.0, "+", StartAction::Desktop(2), hits);
        foot(p, &mut x, 28.0, ">", StartAction::Desktop(1), hits);
        x += 14.0;
        foot(p, &mut x, 70.0, "Settings", StartAction::SettingsPage, hits);
        x += 14.0;
        for (power, w, name) in [(Power::Lock, 46.0, "Lock"), (Power::Sleep, 50.0, "Sleep"), (Power::Restart, 62.0, "Restart"), (Power::Off, 76.0, "Shut down")] {
            let name = if self.sure == Some(power) { "Sure?" } else { name };
            foot(p, &mut x, w, name, StartAction::Power(power), hits);
        }
        self.draw_menu(p, area, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Start(a) = *a else { return false };
        let menu = self.menu.take();
        if !matches!(a, StartAction::Power(_)) {
            self.sure = None;
        }
        let app = menu.as_ref().and_then(|(f, ..)| match &f.target {
            Target::App(id) => Some(id.clone()),
            _ => None,
        });
        match a {
            StartAction::Focus => self.field.focus(ctx.hwnd),
            StartAction::Open(i) => {
                if let Some(f) = self.shown.get(i).cloned() {
                    self.open(&f, ctx);
                }
            }
            StartAction::Menu(i) => self.menu = self.shown.get(i).cloned().map(|f| (f, self.pointer.0, self.pointer.1)),
            StartAction::MenuOpen => {
                if let Some((f, ..)) = &menu {
                    self.open(f, ctx);
                }
            }
            StartAction::MenuPin => {
                if let Some(id) = app {
                    match self.pinned.iter().position(|p| *p == id) {
                        Some(i) => {
                            self.pinned.remove(i);
                        }
                        None => self.pinned.push(id),
                    }
                    self.save_pins();
                }
            }
            StartAction::MenuMove(by) => {
                if let Some(i) = app.and_then(|id| self.pinned.iter().position(|p| *p == id)) {
                    let to = i.saturating_add_signed(by.into()).min(self.pinned.len() - 1);
                    self.pinned.swap(i, to);
                    self.save_pins();
                }
            }
            StartAction::MenuAdmin => {
                if let Some(id) = app {
                    let path = HSTRING::from(format!("shell:AppsFolder\\{id}"));
                    unsafe {
                        ShellExecuteW(None, w!("runas"), &path, None, None, SW_SHOWNORMAL);
                    }
                    ctx.tx.send(AppEvent::CloseIsland);
                }
            }
            StartAction::MenuUninstall => {
                system::open("ms-settings:appsfeatures");
                ctx.tx.send(AppEvent::CloseIsland);
            }
            StartAction::CloseMenu => {}
            StartAction::SettingsPage => {
                self.settings = true;
                self.scroll = 0.0;
                self.field.text.clear();
            }
            StartAction::Back => {
                self.settings = false;
                self.scroll = 0.0;
                self.field.text.clear();
            }
            StartAction::OwnSettings => {
                ctx.tx.send(AppEvent::CloseIsland);
                ctx.tx.send(AppEvent::Run(TrayCommand::OpenSettings));
            }
            StartAction::Power(power) => {
                if matches!(power, Power::Restart | Power::Off) && self.sure != Some(power) {
                    self.sure = Some(power);
                    return true;
                }
                self.sure = None;
                match power {
                    Power::Lock => run_system("rundll32.exe", &["user32.dll,LockWorkStation"]),
                    Power::Sleep => unsafe {
                        let _ = SetSuspendState(0, 0, 0);
                    },
                    Power::Restart => run_system("shutdown.exe", &["/r", "/t", "0"]),
                    Power::Off => run_system("shutdown.exe", &["/s", "/t", "0"]),
                }
                ctx.tx.send(AppEvent::CloseIsland);
            }
            StartAction::Desktop(way) => {
                let (win, ctrl) = (VK_LWIN.0, VK_CONTROL.0);
                ctx.tx.send(AppEvent::CloseIsland);
                match way {
                    -1 => send_keys(&[win, ctrl, VK_LEFT.0]),
                    1 => send_keys(&[win, ctrl, VK_RIGHT.0]),
                    2 => send_keys(&[win, ctrl, u16::from(b'D')]),
                    _ => send_keys(&[win, VK_TAB.0]),
                }
            }
        }
        true
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        match c {
            '\r' => {
                let first = if self.settings { self.settings_list().into_iter().next() } else { rank(&self.apps, &self.files, &self.field.text).into_iter().next() };
                if let Some(f) = first {
                    self.open(&f, ctx);
                }
            }
            '\u{8}' => {
                self.field.text.pop();
                self.look();
            }
            c if !c.is_control() => {
                self.field.type_char(c);
                self.look();
            }
            _ => return false,
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if key == VK_ESCAPE {
            ctx.tx.send(AppEvent::CloseIsland);
        }
        false
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
    }

    fn set_scroll(&mut self, offset: f32) {
        self.scroll = offset;
    }

    fn holds_open(&self) -> bool {
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let AppEvent::Search(news) = e else { return false };
        match news {
            News::Apps(list) => self.apps = list.clone(),
            News::Files { asked, paths } if *asked == self.asked => self.files = paths.clone().unwrap_or_default(),
            News::Icon { of, size, pixels } if self.asked_icons.contains(of) => match upload_pbgra(ctx.dev, size.0, size.1, pixels) {
                Ok(b) => {
                    self.icons.insert(of.clone(), b);
                }
                Err(e) => crate::log::debug(&format!("start pane icon: {e}")),
            },
            _ => return false,
        }
        true
    }
}

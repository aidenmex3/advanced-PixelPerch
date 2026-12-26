//! The dock's Start pane, its search pane and Start's right-click menu. One
//! panel with three faces, as they share the apps, icons and what is used.

use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LWIN, VK_RIGHT, VK_TAB, VK_UP};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

use super::{smart, usage::Usage};
use crate::config::{Rgba, StartStyle, TileShape};
use crate::controls::system::{self, send_keys};
use crate::events::{AppEvent, DockOpen};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId};
use crate::render::image::upload_pbgra;
use crate::search::index::Files;
use crate::search::pages::{self, PAGES};
use crate::search::shell::Shell;
use crate::search::{AppItem, Found, News, Target, calc};
use crate::taskbar::pins;
use crate::ui::field::{Field, MAX_TEXT};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::window::tray::TrayCommand;

/// Which face the pane shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    #[default]
    Start,
    Search,
    /// Start's right-click menu.
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Lock,
    SignOut,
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
    MenuFront,
    MenuMove(i8),
    MenuAdmin,
    MenuLocation,
    MenuAppSettings,
    CloseMenu,
    AllApps,
    Back,
    SettingsPage,
    OwnSettings,
    Personalize,
    PowerMenu,
    AccountMenu,
    AccountSettings,
    Power(Power),
    /// A folder or place beside the power button.
    Place(usize),
    /// A line of the right-click menu of Start.
    Tool(usize),
    /// -1: the desktop before, 1: the next, 0: Task view, 2: a new one.
    Desktop(i8),
}

/// The places beside Power, as Windows' Start offers them: glyph, name, address.
const PLACES: [(char, &str, &str); 8] = [
    ('\u{E713}', "Settings", "ms-settings:"),
    ('\u{EC50}', "File Explorer", "shell:MyComputerFolder"),
    ('\u{E8A5}', "Documents", "shell:Personal"),
    ('\u{E896}', "Downloads", "shell:Downloads"),
    ('\u{E8B9}', "Pictures", "shell:My Pictures"),
    ('\u{E8D6}', "Music", "shell:My Music"),
    ('\u{E8B2}', "Videos", "shell:My Video"),
    ('\u{E968}', "Network", "shell:NetworkPlacesFolder"),
];

/// Start's right-click menu: name, program or address, arguments, as
/// administrator.
const TOOLS: [(&str, &str, &str, bool); 17] = [
    (k!("Installed apps"), "ms-settings:appsfeatures", "", false),
    (k!("Mobility Center"), MOBILITY, "", false),
    (k!("Power and battery"), "ms-settings:powersleep", "", false),
    (k!("Event Viewer"), "eventvwr.msc", "", false),
    (k!("System"), "ms-settings:about", "", false),
    (k!("Device Manager"), "devmgmt.msc", "", false),
    (k!("Network and internet"), "ms-settings:network", "", false),
    (k!("Disk Management"), "diskmgmt.msc", "", false),
    (k!("Computer Management"), "compmgmt.msc", "", false),
    (k!("Terminal"), "wt.exe", "", false),
    (k!("Terminal (Admin)"), "wt.exe", "", true),
    (k!("Task Manager"), "taskmgr.exe", "", false),
    (k!("Settings"), "ms-settings:", "", false),
    (k!("File Explorer"), "explorer.exe", "", false),
    (k!("Search"), SEARCH, "", false),
    (k!("Run"), "explorer.exe", "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}", false),
    (k!("Show desktop"), "", "", false),
];

/// Only laptops have it.
const MOBILITY: &str = "mblctr.exe";
/// Not a program: our own search pane.
const SEARCH: &str = "search:";

/// File questions are numbered apart from the Search tab's.
const FIRST_QUESTION: u64 = 1 << 40;
const ICON_PX: i32 = 48;
const PAD: f32 = 18.0;
const FIELD_H: f32 = 40.0;
const ROW_H: f32 = 38.0;
const FOOT_H: f32 = 44.0;
const MENU_W: f32 = 200.0;
const MENU_ROW: f32 = 30.0;

#[derive(Default)]
pub struct StartPanel {
    pub mode: Mode,
    field: Field,
    shell: Option<Shell>,
    files_index: Option<Files>,
    apps: Vec<AppItem>,
    files: Vec<String>,
    asked: u64,
    pinned: Vec<String>,
    style: StartStyle,
    tiles: TileShape,
    /// How large the shortcuts are, against their usual size.
    tile_scale: f32,
    usage: Usage,
    /// Minutes in front this week, by app name in small letters.
    pub screen_time: HashMap<String, u32>,
    shown: Vec<Found>,
    icons: HashMap<String, ID2D1Bitmap1>,
    asked_icons: HashSet<String>,
    scroll: f32,
    all_apps: bool,
    settings: bool,
    /// The search result chosen with the arrows.
    selected: usize,
    /// The entry the menu is for.
    menu_for: Option<Found>,
    /// The open popup's lines and where it was asked for.
    popup: Option<(Vec<(String, StartAction)>, f32, f32)>,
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

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn run_system(exe: &str, args: &[&str]) {
    if let Some(path) = system::system32(exe)
        && let Err(e) = std::process::Command::new(path).args(args).creation_flags(CREATE_NO_WINDOW.0).spawn()
    {
        crate::log::debug(&format!("start pane: {e}"));
    }
}

fn shell_run(verb: &str, what: &str, args: &str) {
    unsafe {
        ShellExecuteW(None, &HSTRING::from(verb), &HSTRING::from(what), &HSTRING::from(args), w!(""), SW_SHOWNORMAL);
    }
}

fn label(p: &mut Painter, r: RectF, text: &str, size: f32, weight: u16, align: Align, faded: bool) {
    let c = if faded { p.theme.subtext } else { p.theme.text };
    p.text(text, r, &TextStyle { size, weight, color: c, align, ..TextStyle::default() });
}

fn button(p: &mut Painter, r: RectF, text: &str, a: StartAction, hits: &mut Vec<HitRegion>) {
    let c = p.theme.text;
    p.round_rect(r, 8.0, faint(c, 0x14));
    label(p, r, text, 11.5, 400, Align::Center, false);
    hits.push(HitRegion { rect: r, action: Action::Start(a), drag: false });
}

fn glyph_button(p: &mut Painter, r: RectF, glyph: char, a: StartAction, hits: &mut Vec<HitRegion>) {
    let c = p.theme.text;
    p.icon(glyph, r, 14.0, c);
    hits.push(HitRegion { rect: r, action: Action::Start(a), drag: false });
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
        self.selected = 0;
        self.popup = None;
        if let Some(i) = &self.files_index {
            i.ask(self.asked, &self.field.text);
        }
        self.files.clear();
    }

    fn used(&self, f: &Found) -> u32 {
        let opened = match &f.target {
            Target::App(key) | Target::File(key) => self.usage.weight_of(key),
            _ => 0,
        };
        opened + self.screen_time.get(&f.name.to_lowercase()).map_or(0, |m| (*m).min(300))
    }

    fn results(&self) -> Vec<Found> {
        let pages: Vec<(&'static str, &'static str, &'static str)> = PAGES.iter().map(|p| (p.name, p.also, p.address)).collect();
        let found = smart::candidates(&self.apps, &pages, &self.files, &self.field.text);
        let mut out = smart::rank(found, |f| self.used(f), 16);
        let words = self.typed().to_string();
        out.push(Found { name: trf("Search the web for \u{201c}{}\u{201d}", &[&words]), detail: "Web".into(), target: Target::Web(words) });
        out
    }

    /// Apps by how much they are used, then by name.
    fn frequent(&self, most: usize) -> Vec<Found> {
        let mut all: Vec<Found> = self.apps.iter().map(app_found).filter(|f| self.used(f) > 0).collect();
        all.sort_by_key(|f| std::cmp::Reverse(self.used(f)));
        all.truncate(most);
        all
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
            Target::App(id) => {
                self.usage.add(id);
                pins::launch_app(id)
            }
            Target::File(path) => {
                self.usage.add(path);
                pins::launch(path)
            }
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
            self.close(ctx);
        }
    }

    fn close(&mut self, ctx: &Ctx) {
        self.field.let_go();
        ctx.tx.send(AppEvent::CloseIsland);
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

    fn row(&mut self, p: &mut Painter, r: RectF, f: Found, lit: bool, hits: &mut Vec<HitRegion>) {
        let c = p.theme.text;
        if lit {
            p.round_rect(r, 8.0, faint(c, 0x1C));
        }
        let i = self.entry(f);
        let f = &self.shown[i];
        self.icon(p, RectF { x: r.x + 8.0, y: r.y + (r.h - 24.0) / 2.0, w: 24.0, h: 24.0 }, &f.target);
        label(p, RectF { x: r.x + 42.0, w: (r.w - 130.0).max(40.0), ..r }, f.shown_name(), 13.0, 400, Align::Left, false);
        label(p, RectF { x: r.x + r.w - 84.0, w: 76.0, ..r }, f.shown_detail(), 10.5, 400, Align::Right, true);
        hits.push(HitRegion { rect: r, action: Action::Start(StartAction::Open(i)), drag: false });
    }

    /// A tile: the chosen shape behind the icon, the name under it.
    fn tile(&mut self, p: &mut Painter, cell: RectF, f: Found, side: f32, hits: &mut Vec<HitRegion>) {
        let c = p.theme.text;
        // Never past its cell, nor over its own name.
        let scale = if self.tile_scale > 0.0 { self.tile_scale } else { 1.0 };
        let side = (side * scale).min(cell.h - 28.0).min(cell.w - 4.0);
        let back = RectF { x: cell.x + (cell.w - side) / 2.0, y: cell.y + 6.0, w: side, h: side };
        let radius = match self.tiles {
            TileShape::Windows => 12.0,
            TileShape::Circle => side / 2.0,
            TileShape::Square => 2.0,
        };
        p.round_rect(back, radius, faint(c, 0x16));
        let i = self.entry(f);
        let f = &self.shown[i];
        let icon = side * 0.62;
        self.icon(p, RectF { x: back.x + (side - icon) / 2.0, y: back.y + (side - icon) / 2.0, w: icon, h: icon }, &f.target);
        label(p, RectF { x: cell.x + 3.0, y: back.y + side + 4.0, w: cell.w - 6.0, h: 18.0 }, &f.name, 11.0, 400, Align::Center, false);
        hits.push(HitRegion { rect: cell, action: Action::Start(StartAction::Open(i)), drag: false });
    }

    /// Cuts the hit regions from `from` on to what `view` shows.
    fn clip_hits(view: RectF, from: usize, hits: &mut [HitRegion]) {
        for h in &mut hits[from..] {
            let top = h.rect.y.max(view.y);
            h.rect.h = ((h.rect.y + h.rect.h).min(view.y + view.h) - top).max(0.0);
            h.rect.y = top;
        }
    }

    /// A list that scrolls inside `view`; `letters` puts a heading before
    /// each new first letter.
    fn list(&mut self, p: &mut Painter, view: RectF, all: Vec<Found>, letters: bool, chosen: Option<usize>, hits: &mut Vec<HitRegion>) {
        let mut rows: Vec<(Option<char>, Option<(usize, Found)>)> = Vec::new();
        let mut last = None;
        for (k, f) in all.into_iter().enumerate() {
            let first = f.name.chars().next().map(|c| if c.is_alphabetic() { c.to_uppercase().next().unwrap_or(c) } else { '#' });
            if letters && first != last {
                last = first;
                rows.push((first, None));
            }
            rows.push((None, Some((k, f))));
        }
        let total = rows.len() as f32 * ROW_H;
        self.scroll = self.scroll.clamp(0.0, (total - view.h).max(0.0));
        crate::ui::scroll::report(view, self.scroll, total, false, ROW_H * 2.0);
        p.push_clip(view);
        let from = hits.len();
        for (n, (head, item)) in rows.into_iter().enumerate() {
            let r = RectF { y: view.y + n as f32 * ROW_H - self.scroll, h: ROW_H, ..view };
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            match (head, item) {
                (Some(c), _) => label(p, RectF { x: r.x + 12.0, ..r }, &c.to_string(), 12.5, 700, Align::Left, true),
                (None, Some((k, f))) => self.row(p, r, f, chosen == Some(k), hits),
                _ => {}
            }
        }
        p.pop_clip();
        Self::clip_hits(view, from, hits);
    }

    fn pinned_apps(&self) -> Vec<Found> {
        self.pinned.iter().filter_map(|id| self.apps.iter().find(|a| &a.id == id)).map(app_found).collect()
    }

    fn all_sorted(&self) -> Vec<Found> {
        let mut all: Vec<Found> = self.apps.iter().map(app_found).collect();
        all.sort_by_key(|f| f.name.to_lowercase());
        all
    }

    /// The default, laid out as Windows' own Start is.
    fn draw_windows(&mut self, p: &mut Painter, body: RectF, hits: &mut Vec<HitRegion>) {
        if self.all_apps {
            label(p, RectF { h: 26.0, w: 200.0, ..body }, tr("All apps"), 13.0, 700, Align::Left, false);
            button(p, RectF { x: body.x + body.w - 80.0, w: 80.0, h: 26.0, ..body }, tr("Back"), StartAction::Back, hits);
            let all = self.all_sorted();
            return self.list(p, RectF { y: body.y + 32.0, h: body.h - 32.0, ..body }, all, true, None, hits);
        }
        label(p, RectF { h: 26.0, w: 200.0, ..body }, tr("Pinned"), 13.0, 700, Align::Left, false);
        button(p, RectF { x: body.x + body.w - 96.0, w: 96.0, h: 26.0, ..body }, tr("All apps"), StartAction::AllApps, hits);
        let cols = 6;
        let (cw, ch) = (body.w / cols as f32, 86.0);
        let mut pinned = self.pinned_apps();
        if pinned.is_empty() {
            label(p, RectF { y: body.y + 34.0, h: ch, ..body }, tr("Right-click any app in All apps to pin it"), 12.0, 400, Align::Center, true);
        }
        pinned.truncate(cols * 3);
        let rows = pinned.len().div_ceil(cols).max(1);
        for (k, f) in pinned.into_iter().enumerate() {
            let cell = RectF { x: body.x + (k % cols) as f32 * cw, y: body.y + 32.0 + (k / cols) as f32 * ch, w: cw, h: ch };
            self.tile(p, cell, f, 52.0, hits);
        }
        let y = body.y + 32.0 + rows as f32 * ch + 8.0;
        label(p, RectF { y, h: 24.0, ..body }, tr("Recommended"), 13.0, 700, Align::Left, false);
        let half = (body.w - 8.0) / 2.0;
        let room = ((body.y + body.h - y - 30.0) / ROW_H).max(0.0) as usize;
        let recent = self.frequent(room.min(4) * 2);
        if recent.is_empty() {
            label(p, RectF { y: y + 28.0, h: ROW_H, ..body }, tr("What you open often shows up here"), 12.0, 400, Align::Left, true);
        }
        for (k, f) in recent.into_iter().enumerate() {
            let r = RectF { x: body.x + (k % 2) as f32 * (half + 8.0), y: y + 28.0 + (k / 2) as f32 * ROW_H, w: half, h: ROW_H };
            self.row(p, r, f, false, hits);
        }
    }

    /// Big tiles for everything: pinned first, then by use.
    fn draw_grid(&mut self, p: &mut Painter, body: RectF, hits: &mut Vec<HitRegion>) {
        let mut all = self.pinned_apps();
        let mut rest = self.all_sorted();
        rest.sort_by_key(|f| std::cmp::Reverse(self.used(f)));
        rest.retain(|f| !all.iter().any(|a| a.target == f.target));
        all.extend(rest);
        let cols = 5;
        let (cw, ch) = (body.w / cols as f32, 104.0);
        let total = all.len().div_ceil(cols) as f32 * ch;
        self.scroll = self.scroll.clamp(0.0, (total - body.h).max(0.0));
        crate::ui::scroll::report(body, self.scroll, total, false, ch);
        p.push_clip(body);
        let from = hits.len();
        for (k, f) in all.into_iter().enumerate() {
            let cell = RectF { x: body.x + (k % cols) as f32 * cw, y: body.y + (k / cols) as f32 * ch - self.scroll, w: cw, h: ch };
            if cell.y + ch >= body.y && cell.y <= body.y + body.h {
                self.tile(p, cell, f, 68.0, hits);
            }
        }
        p.pop_clip();
        Self::clip_hits(body, from, hits);
    }

    /// All apps on the left, the pinned ones as small tiles beside them.
    fn draw_list(&mut self, p: &mut Painter, body: RectF, hits: &mut Vec<HitRegion>) {
        let left = RectF { w: body.w * 0.52, ..body };
        let right = RectF { x: left.x + left.w + 12.0, w: body.w - left.w - 12.0, ..body };
        let cols = 3;
        let (cw, ch) = (right.w / cols as f32, 82.0);
        for (k, f) in self.pinned_apps().into_iter().take(cols * (right.h / ch) as usize).enumerate() {
            let cell = RectF { x: right.x + (k % cols) as f32 * cw, y: right.y + (k / cols) as f32 * ch, w: cw, h: ch };
            self.tile(p, cell, f, 48.0, hits);
        }
        let all = self.all_sorted();
        self.list(p, left, all, true, None, hits);
    }

    fn settings_list(&self) -> Vec<Found> {
        let q = self.typed().to_lowercase();
        PAGES
            .iter()
            .filter(|pg| q.is_empty() || pg.name.to_lowercase().contains(&q) || pg.also.to_lowercase().contains(&q))
            .map(|pg| Found { name: pg.name.into(), detail: "Settings".into(), target: Target::Page(pg.address) })
            .collect()
    }

    fn draw_footer(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let c = p.theme.text;
        p.round_rect(RectF { h: 1.0, ..r }, 0.5, faint(c, 0x24));
        let y = r.y + 8.0;
        let size = 32.0;
        let user = std::env::var("USERNAME").unwrap_or_default();
        let account = RectF { x: r.x, y, w: 138.0, h: size };
        p.icon('\u{E77B}', RectF { w: size, ..account }, 16.0, c);
        label(p, RectF { x: account.x + size + 2.0, w: account.w - size - 4.0, ..account }, &user, 12.0, 600, Align::Left, false);
        hits.push(HitRegion { rect: account, action: Action::Start(StartAction::AccountMenu), drag: false });
        let mut x = account.x + account.w + 8.0;
        for (glyph, way) in [('\u{E76B}', -1), ('\u{E7C4}', 0), ('\u{E710}', 2), ('\u{E76C}', 1)] {
            glyph_button(p, RectF { x, y, w: 28.0, h: size }, glyph, StartAction::Desktop(way), hits);
            x += 28.0;
        }
        let mut x = r.x + r.w - size;
        glyph_button(p, RectF { x, y, w: size, h: size }, '\u{E7E8}', StartAction::PowerMenu, hits);
        x -= size + 6.0;
        glyph_button(p, RectF { x, y, w: size, h: size }, '\u{E771}', StartAction::Personalize, hits);
        x -= 8.0;
        for (i, (glyph, ..)) in PLACES.iter().enumerate().rev() {
            x -= size;
            let a = if i == 0 { StartAction::SettingsPage } else { StartAction::Place(i) };
            glyph_button(p, RectF { x, y, w: size, h: size }, *glyph, a, hits);
        }
    }

    fn field_bar(&mut self, p: &mut Painter, r: RectF, hint: &str, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        p.round_rect(r, r.h / 2.0, faint(theme.text, if self.field.active() { 0x22 } else { 0x14 }));
        p.icon('\u{E721}', RectF { x: r.x + 8.0, w: 28.0, ..r }, 14.0, theme.subtext);
        self.field.draw(p, RectF { x: r.x + 42.0, w: r.w - 54.0, ..r }, hint, 14.0);
        hits.push(HitRegion { rect: r, action: Action::Start(StartAction::Focus), drag: false });
    }

    fn draw_start(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let inner = area.inset(PAD);
        let bar = RectF { h: FIELD_H, ..inner };
        let hint = if self.settings { tr("Search settings") } else { tr("Search apps, settings and files") };
        self.field_bar(p, bar, hint, hits);
        let top = bar.y + FIELD_H + 14.0;
        let body = RectF { y: top, h: (inner.y + inner.h - FOOT_H - top - 6.0).max(0.0), ..inner };
        if self.settings {
            button(p, RectF { w: 70.0, h: 26.0, ..body }, tr("Back"), StartAction::Back, hits);
            button(p, RectF { x: body.x + 78.0, w: 170.0, h: 26.0, ..body }, tr("PixelPerch settings"), StartAction::OwnSettings, hits);
            let list = self.settings_list();
            self.list(p, RectF { y: body.y + 34.0, h: (body.h - 34.0).max(0.0), ..body }, list, false, None, hits);
        } else if !self.typed().is_empty() {
            let found = self.results();
            self.selected = self.selected.min(found.len().saturating_sub(1));
            let chosen = Some(self.selected);
            self.list(p, body, found, false, chosen, hits);
        } else {
            match self.style {
                StartStyle::Windows => self.draw_windows(p, body, hits),
                StartStyle::Grid => self.draw_grid(p, body, hits),
                StartStyle::List => self.draw_list(p, body, hits),
            }
        }
        self.draw_footer(p, RectF { y: inner.y + inner.h - FOOT_H, h: FOOT_H, ..inner }, hits);
    }

    /// Search: what was found on the left, the chosen one large on the right.
    fn draw_search(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let inner = area.inset(PAD);
        let bar = RectF { h: FIELD_H + 4.0, ..inner };
        self.field_bar(p, bar, tr("Search apps, settings and files"), hits);
        let top = bar.y + bar.h + 12.0;
        let body = RectF { y: top, h: (inner.y + inner.h - top).max(0.0), ..inner };
        let left = RectF { w: body.w * 0.57, ..body };
        let right = RectF { x: left.x + left.w + 12.0, w: body.w - left.w - 12.0, ..body };
        let typed = !self.typed().is_empty();
        let found = if typed { self.results() } else { self.frequent(10) };
        self.selected = self.selected.min(found.len().saturating_sub(1));
        let answer = typed.then(|| calc::eval(&self.field.text)).flatten().map(calc::shown);
        let mut y = left.y;
        if let Some(a) = &answer {
            let c = p.theme.accent;
            let card = RectF { y, h: 48.0, ..left };
            p.round_rect(card, 10.0, faint(c, 0x30));
            label(p, card.inset(12.0), &format!("= {a}"), 18.0, 700, Align::Left, false);
            y += 56.0;
        }
        label(p, RectF { y, h: 22.0, ..left }, if typed { tr("Best match") } else { tr("Frequently used") }, 11.5, 700, Align::Left, true);
        let chosen = found.get(self.selected).cloned();
        let view = RectF { y: y + 26.0, h: (left.y + left.h - y - 26.0).max(0.0), ..left };
        self.list(p, view, found, false, Some(self.selected), hits);
        let c = p.theme.text;
        p.round_rect(right, 12.0, faint(c, 0x0E));
        let Some(f) = chosen else {
            return label(p, right.inset(10.0), tr("Start typing to search"), 12.0, 400, Align::Center, true);
        };
        self.want_icon(&f.target);
        self.icon(p, RectF { x: right.x + (right.w - 64.0) / 2.0, y: right.y + 24.0, w: 64.0, h: 64.0 }, &f.target);
        label(p, RectF { x: right.x + 8.0, y: right.y + 98.0, w: right.w - 16.0, h: 24.0 }, f.shown_name(), 15.0, 700, Align::Center, false);
        label(p, RectF { x: right.x + 8.0, y: right.y + 122.0, w: right.w - 16.0, h: 18.0 }, f.shown_detail(), 11.0, 400, Align::Center, true);
        let i = self.entry(f.clone());
        let mut actions = vec![(tr("Open"), StartAction::Open(i))];
        match &f.target {
            Target::App(id) => {
                self.menu_for = Some(f.clone());
                let pinned = self.pinned.contains(id);
                actions.push((tr("Run as administrator"), StartAction::MenuAdmin));
                actions.push((if pinned { tr("Unpin") } else { tr("Pin to Start") }, StartAction::MenuPin));
            }
            Target::File(_) => {
                self.menu_for = Some(f.clone());
                actions.push((tr("Open file location"), StartAction::MenuLocation));
            }
            _ => self.menu_for = None,
        }
        for (k, (text, a)) in actions.into_iter().enumerate() {
            button(p, RectF { x: right.x + 14.0, y: right.y + 156.0 + k as f32 * 36.0, w: right.w - 28.0, h: 30.0 }, text, a, hits);
        }
    }

    fn draw_tools(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let inner = area.inset(8.0);
        let c = p.theme.text;
        let power = [(tr("Sign out"), Power::SignOut), (tr("Sleep"), Power::Sleep), (tr("Restart"), Power::Restart), (tr("Shut down"), Power::Off)];
        let laptop = system::battery().is_some();
        let shown = |what: &str| what != MOBILITY || laptop;
        let count = TOOLS.iter().filter(|t| shown(t.1)).count() + power.len();
        let h = (inner.h / count as f32).min(MENU_ROW);
        let mut y = inner.y;
        let mut line = |p: &mut Painter, y: f32, text: &str, a: StartAction| {
            let r = RectF { y, h, ..inner };
            label(p, RectF { x: r.x + 12.0, ..r }, text, 12.5, 400, Align::Left, false);
            hits.push(HitRegion { rect: r, action: Action::Start(a), drag: false });
        };
        for (i, (name, ..)) in TOOLS.iter().enumerate().filter(|(_, t)| shown(t.1)) {
            line(p, y, tr(name), StartAction::Tool(i));
            y += h;
        }
        p.round_rect(RectF { y, h: 1.0, ..inner }, 0.5, faint(c, 0x30));
        for (name, power) in power {
            let text = if self.sure == Some(power) { tr("Click again to confirm") } else { name };
            line(p, y, text, StartAction::Power(power));
            y += h;
        }
    }

    fn draw_popup(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let Some((items, x, y)) = self.popup.clone() else { return };
        let h = items.len() as f32 * MENU_ROW + 8.0;
        let r = RectF { x: x.min(area.x + area.w - MENU_W - 4.0).max(area.x), y: y.min(area.y + area.h - h - 4.0).max(area.y), w: MENU_W, h };
        // A click anywhere else only closes the menu.
        hits.push(HitRegion { rect: area, action: Action::Start(StartAction::CloseMenu), drag: false });
        let theme = p.theme.clone();
        let dark = u16::from(theme.text.0) + u16::from(theme.text.1) + u16::from(theme.text.2) > 384;
        p.round_rect(r, 10.0, if dark { Rgba(0x2A, 0x2A, 0x2E, 0xFF) } else { Rgba(0xF6, 0xF6, 0xF8, 0xFF) });
        for (k, (text, a)) in items.into_iter().enumerate() {
            let row = RectF { x: r.x + 4.0, y: r.y + 4.0 + k as f32 * MENU_ROW, w: r.w - 8.0, h: MENU_ROW };
            label(p, RectF { x: row.x + 10.0, ..row }, &text, 12.0, 400, Align::Left, false);
            hits.push(HitRegion { rect: row, action: Action::Start(a), drag: false });
        }
    }

    /// The right-click menu of an entry.
    fn entry_menu(&self, f: &Found) -> Vec<(String, StartAction)> {
        let mut items = vec![(tr("Open").to_string(), StartAction::MenuOpen)];
        match &f.target {
            Target::App(id) => {
                let at = self.pinned.iter().position(|p| p == id);
                items.push((if at.is_some() { tr("Unpin") } else { tr("Pin to Start") }.into(), StartAction::MenuPin));
                if at.is_some() {
                    items.push((tr("Move to front").into(), StartAction::MenuFront));
                    items.push((tr("Move left").into(), StartAction::MenuMove(-1)));
                    items.push((tr("Move right").into(), StartAction::MenuMove(1)));
                }
                items.push((tr("Run as administrator").into(), StartAction::MenuAdmin));
                items.push((tr("App settings and uninstall").into(), StartAction::MenuAppSettings));
            }
            Target::File(_) => items.push((tr("Open file location").into(), StartAction::MenuLocation)),
            _ => {}
        }
        items
    }

    fn do_power(&mut self, power: Power, ctx: &Ctx) {
        if matches!(power, Power::Restart | Power::Off | Power::SignOut) && self.sure != Some(power) {
            self.sure = Some(power);
            if self.mode != Mode::Menu {
                let (x, y) = self.pointer;
                self.popup = Some((vec![(tr("Click again to confirm").into(), StartAction::Power(power))], x, y));
            }
            return;
        }
        self.sure = None;
        match power {
            Power::Lock => run_system("rundll32.exe", &["user32.dll,LockWorkStation"]),
            Power::SignOut => run_system("shutdown.exe", &["/l"]),
            Power::Sleep => unsafe {
                let _ = SetSuspendState(0, 0, 0);
            },
            Power::Restart => run_system("shutdown.exe", &["/r", "/t", "0"]),
            Power::Off => run_system("shutdown.exe", &["/s", "/t", "0"]),
        }
        ctx.tx.send(AppEvent::CloseIsland);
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
        if !self.usage.is_loaded() {
            self.usage = Usage::load(crate::config::data_dir().join("usage.json"));
        }
        self.pinned = ctx.cfg.pane.pinned.clone();
        self.style = ctx.cfg.pane.start_style;
        self.tiles = ctx.cfg.pane.tile_shape;
        self.tile_scale = ctx.cfg.pane.tile_size.clamp(32.0, 56.0) / 40.0;
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        self.field.text.clear();
        self.files.clear();
        self.shown.clear();
        self.popup = None;
        self.menu_for = None;
        self.sure = None;
        self.settings = false;
        self.all_apps = false;
        self.selected = 0;
        self.scroll = 0.0;
        self.asked += 1;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.shown.clear();
        match self.mode {
            Mode::Start => self.draw_start(p, area, hits),
            Mode::Search => self.draw_search(p, area, hits),
            Mode::Menu => self.draw_tools(p, area, hits),
        }
        self.draw_popup(p, area, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Start(a) = *a else { return false };
        self.popup = None;
        if !matches!(a, StartAction::Power(_)) {
            self.sure = None;
        }
        let entry = self.menu_for.clone();
        let app = entry.as_ref().and_then(|f| match &f.target {
            Target::App(id) => Some(id.clone()),
            _ => None,
        });
        let (x, y) = self.pointer;
        match a {
            StartAction::Focus => self.field.focus(ctx.hwnd),
            StartAction::Open(i) => {
                if let Some(f) = self.shown.get(i).cloned() {
                    self.open(&f, ctx);
                }
            }
            StartAction::Menu(i) => {
                self.menu_for = self.shown.get(i).cloned();
                if let Some(f) = &self.menu_for {
                    self.popup = Some((self.entry_menu(f), x, y));
                }
            }
            StartAction::MenuOpen => {
                if let Some(f) = &entry {
                    self.open(f, ctx);
                }
            }
            StartAction::MenuPin | StartAction::MenuFront => {
                if let Some(id) = app {
                    let at = self.pinned.iter().position(|p| *p == id);
                    if let Some(i) = at {
                        self.pinned.remove(i);
                    }
                    if a == StartAction::MenuFront {
                        self.pinned.insert(0, id);
                    } else if at.is_none() {
                        self.pinned.push(id);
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
                    self.usage.add(&id);
                    shell_run("runas", &format!("shell:AppsFolder\\{id}"), "");
                    self.close(ctx);
                }
            }
            StartAction::MenuLocation => {
                if let Some(Found { target: Target::File(path), .. }) = entry {
                    crate::search::shell::show_in_folder(&path);
                    self.close(ctx);
                }
            }
            StartAction::MenuAppSettings => {
                system::open("ms-settings:appsfeatures");
                self.close(ctx);
            }
            StartAction::CloseMenu => {}
            StartAction::AllApps => {
                self.all_apps = true;
                self.scroll = 0.0;
            }
            StartAction::SettingsPage => {
                self.settings = true;
                self.scroll = 0.0;
                self.field.text.clear();
            }
            StartAction::Back => {
                self.settings = false;
                self.all_apps = false;
                self.scroll = 0.0;
                self.field.text.clear();
            }
            StartAction::OwnSettings => {
                self.close(ctx);
                ctx.tx.send(AppEvent::Run(TrayCommand::OpenSettings));
            }
            StartAction::Personalize => {
                self.field.let_go();
                ctx.tx.send(AppEvent::OpenAtDock(DockOpen::Personalize, None));
            }
            StartAction::PowerMenu => {
                let items = [(tr("Lock"), Power::Lock), (tr("Sleep"), Power::Sleep), (tr("Restart"), Power::Restart), (tr("Shut down"), Power::Off)];
                self.popup = Some((items.map(|(t, p)| (t.to_string(), StartAction::Power(p))).to_vec(), x, y));
            }
            StartAction::AccountMenu => {
                let items = vec![
                    (tr("Account settings").to_string(), StartAction::AccountSettings),
                    (tr("Lock").to_string(), StartAction::Power(Power::Lock)),
                    (tr("Sign out").to_string(), StartAction::Power(Power::SignOut)),
                ];
                self.popup = Some((items, x, y));
            }
            StartAction::AccountSettings => {
                system::open("ms-settings:yourinfo");
                self.close(ctx);
            }
            StartAction::Power(power) => self.do_power(power, ctx),
            StartAction::Place(i) => {
                if let Some((.., address)) = PLACES.get(i) {
                    system::open(address);
                    self.close(ctx);
                }
            }
            StartAction::Tool(i) => {
                let Some(&(_, what, args, admin)) = TOOLS.get(i) else { return true };
                ctx.tx.send(AppEvent::CloseIsland);
                if what == SEARCH {
                    ctx.tx.send(AppEvent::OpenAtDock(DockOpen::Search, None));
                } else if what.is_empty() {
                    send_keys(&[VK_LWIN.0, u16::from(b'D')]);
                } else {
                    shell_run(if admin { "runas" } else { "open" }, what, args);
                }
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
        if self.mode == Mode::Menu {
            return false;
        }
        match c {
            '\r' => {
                let all = if self.settings {
                    self.settings_list()
                } else if self.typed().is_empty() {
                    self.frequent(10)
                } else {
                    self.results()
                };
                if let Some(f) = all.into_iter().nth(self.selected) {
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
        if key == VK_UP || key == VK_DOWN {
            self.selected = if key == VK_UP { self.selected.saturating_sub(1) } else { self.selected + 1 };
            // Keep the chosen row in view.
            self.scroll = (self.selected as f32 * ROW_H - ROW_H * 4.0).max(0.0);
            return true;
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

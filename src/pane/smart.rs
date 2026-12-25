//! What a search means: typed names with slips, other words for the same
//! thing, and what is used most, first. All of it is worked out here.

use crate::search::{AppItem, Found, Target, score};

/// Words people type, and what they stand for.
const ALSO: [(&str, &[&str]); 14] = [
    ("browser", &["chrome", "edge", "firefox", "brave", "opera"]),
    ("internet", &["chrome", "edge", "firefox", "network"]),
    ("music", &["aimp", "spotify", "media player"]),
    ("video", &["vlc", "potplayer", "media player"]),
    ("photo", &["photos", "paint"]),
    ("code", &["visual studio code", "visual studio"]),
    ("cmd", &["command prompt", "terminal", "powershell"]),
    ("vpn", &["vpn", "v2ray", "nekoray", "hiddify"]),
    ("wifi", &["wi-fi"]),
    ("remove", &["installed apps"]),
    ("uninstall", &["installed apps"]),
    ("resolution", &["display"]),
    ("wallpaper", &["background"]),
    ("sound", &["sound", "volume mixer"]),
];

/// Whether `a` is `b` with one letter wrong, missing, extra or swapped.
pub fn one_slip(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (ra, rb) = (&a[same..], &b[same..]);
    if ra == rb {
        return true;
    }
    let tail = |x: &[char], n: usize| x.get(n..).map(<[char]>::to_vec);
    match (ra.len(), rb.len()) {
        (n, m) if n == m => tail(ra, 1) == tail(rb, 1) || (n > 1 && ra[0] == rb[1] && ra[1] == rb[0] && ra[2..] == rb[2..]),
        (n, m) if n + 1 == m => ra == &rb[1..],
        (n, m) if m + 1 == n => &ra[1..] == rb,
        _ => false,
    }
}

/// The letters of `q` in order within `name`.
fn in_order(name: &str, q: &str) -> bool {
    let mut chars = name.chars();
    q.chars().filter(|c| !c.is_whitespace()).all(|c| chars.any(|n| n == c))
}

/// How well `name` answers `query`, lower being better.
pub fn smart_score(name: &str, query: &str) -> Option<u32> {
    if let Some(s) = score(name, query) {
        return Some(s);
    }
    let (name, q) = (name.to_lowercase(), query.trim().to_lowercase());
    let len = q.chars().count();
    if len >= 4 {
        // A slip in a word, or in the start of one.
        let slip = name.split(|c: char| !c.is_alphanumeric()).any(|w| {
            let start: String = w.chars().take(len).collect();
            !w.is_empty() && (one_slip(w, &q) || one_slip(&start, &q))
        });
        if slip {
            return Some(60);
        }
    }
    if let Some((_, meant)) = ALSO.iter().find(|(w, _)| len >= 3 && w.starts_with(&q))
        && meant.iter().any(|m| name.contains(m))
    {
        return Some(45);
    }
    (len >= 3 && name.starts_with(q.chars().next()?) && in_order(&name, &q)).then_some(70)
}

/// The best first: how well the name fits, then how much it is used.
/// `used` says how much, up to 900: enough to pass a slightly better name,
/// never an exact one.
pub fn rank(mut found: Vec<(u32, Found)>, used: impl Fn(&Found) -> u32, most: usize) -> Vec<Found> {
    let key = |(s, f): &(u32, Found)| (if *s == 0 { 0 } else { (s * 100 + 1000).saturating_sub(used(f).min(900)) }, f.name.to_lowercase());
    found.sort_by_key(key);
    found.into_iter().map(|(_, f)| f).take(most).collect()
}

/// Apps, settings pages and files that answer `query`, scored.
pub fn candidates(apps: &[AppItem], pages: &[(&'static str, &'static str, &'static str)], files: &[String], query: &str) -> Vec<(u32, Found)> {
    let mut out: Vec<(u32, Found)> = apps
        .iter()
        .filter_map(|a| Some((smart_score(&a.name, query)?, Found { name: a.name.clone(), detail: "App".into(), target: Target::App(a.id.clone()) })))
        .collect();
    out.extend(pages.iter().filter_map(|&(name, also, address)| {
        let s = smart_score(name, query).or_else(|| (query.trim().chars().count() > 2 && also.to_lowercase().contains(&query.trim().to_lowercase())).then_some(55))?;
        // An app that fits as well comes first.
        Some((s + 2, Found { name: name.into(), detail: "Settings".into(), target: Target::Page(address) }))
    }));
    out.extend(files.iter().map(|path| {
        let (name, dir) = path.rsplit_once('\\').map_or((path.as_str(), ""), |(d, n)| (n, d));
        let s = smart_score(name, query).unwrap_or(50) + 4;
        (s, Found { name: name.into(), detail: dir.into(), target: Target::File(path.clone()) })
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> AppItem {
        AppItem { name: name.into(), id: name.into() }
    }

    fn names(apps: &[AppItem], query: &str, used: &str) -> Vec<String> {
        let c = candidates(apps, &[], &[], query);
        rank(c, |f| if f.name == used { 800 } else { 0 }, 9).into_iter().map(|f| f.name).collect()
    }

    #[test]
    fn a_slip_still_finds_the_app() {
        assert!(one_slip("chrom", "chrmo") && one_slip("steam", "stea") && !one_slip("steam", "stone"));
        assert_eq!(names(&[app("Google Chrome"), app("Paint")], "chrmoe", ""), ["Google Chrome"]);
    }

    #[test]
    fn what_is_used_most_comes_first_but_not_before_an_exact_name() {
        let apps = [app("Visual Studio"), app("Vim"), app("VLC media player")];
        assert_eq!(names(&apps, "v", "VLC media player")[0], "VLC media player");
        assert_eq!(names(&apps, "vim", "Visual Studio")[0], "Vim");
    }

    #[test]
    fn another_word_for_it_is_understood() {
        assert_eq!(names(&[app("AIMP"), app("Notepad")], "music", ""), ["AIMP"]);
    }
}

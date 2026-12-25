//! How often each thing was opened from the panes, and when last.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::kept;

/// Opens kept at most.
const MOST: usize = 300;

#[derive(Default)]
pub struct Usage {
    /// By app id or path: (times, last opened in seconds since 1970).
    list: BTreeMap<String, (u32, u64)>,
    file: Option<PathBuf>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Up to 900: how often, and a bit more for lately.
pub fn weight(times: u32, days_ago: u64) -> u32 {
    let often = times.min(20) * 30;
    let lately = match days_ago {
        0 => 300,
        1..=6 => 200,
        7..=29 => 80,
        _ => 0,
    };
    often + lately
}

impl Usage {
    pub fn load(file: PathBuf) -> Usage {
        let list = kept::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Usage { list, file: Some(file) }
    }

    pub fn is_loaded(&self) -> bool {
        self.file.is_some()
    }

    pub fn weight_of(&self, key: &str) -> u32 {
        self.list.get(key).map_or(0, |&(times, last)| weight(times, now().saturating_sub(last) / 86_400))
    }

    /// The keys used, the most used first.
    pub fn top(&self) -> Vec<String> {
        let mut all: Vec<&String> = self.list.keys().collect();
        all.sort_by_key(|k| std::cmp::Reverse((self.weight_of(k), self.list[*k].1)));
        all.into_iter().cloned().collect()
    }

    pub fn add(&mut self, key: &str) {
        let e = self.list.entry(key.to_string()).or_default();
        *e = (e.0.saturating_add(1), now());
        if self.list.len() > MOST
            && let Some(old) = self.list.iter().min_by_key(|(_, v)| v.1).map(|(k, _)| k.clone())
        {
            self.list.remove(&old);
        }
        let Some(file) = &self.file else { return };
        let saved = serde_json::to_vec(&self.list).map_err(std::io::Error::other).and_then(|json| kept::write(file, json));
        if let Err(e) = saved {
            crate::log::debug(&format!("usage not saved: {e}"));
        }
    }
}

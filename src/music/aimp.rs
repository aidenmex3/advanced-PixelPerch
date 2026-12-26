//! AIMP, which need not show in Windows' media controls: read and controlled
//! through its own remote access window and shared memory (`apiRemote.h` of
//! its SDK).

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Memory::{FILE_MAP_READ, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_USER};
use windows::core::w;

use super::MusicAction;

const WM_COMMAND_AIMP: u32 = WM_USER + 0x75;
const WM_PROPERTY_AIMP: u32 = WM_USER + 0x77;
const SET: usize = 1;
const POSITION: usize = 0x20;
const DURATION: usize = 0x30;
const STATE: usize = 0x40;
const PLAYPAUSE: usize = 14;
const NEXT: usize = 17;
const PREV: usize = 18;
const MAP_SIZE: usize = 2048;
/// The header's size; the strings follow it.
const HEADER: usize = 88;

/// What AIMP is doing; `None` when it is closed or stopped.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub window: isize,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    /// The file being played, for its cover.
    pub file: String,
}

fn send(window: HWND, msg: u32, wp: usize, lp: isize) -> Option<usize> {
    let mut out = 0usize;
    // Never wait long on another program.
    let ok = unsafe { SendMessageTimeoutW(window, msg, WPARAM(wp), LPARAM(lp), SMTO_ABORTIFHUNG, 200, Some(&mut out)) };
    (ok.0 != 0).then_some(out)
}

/// Album, artist and title from the shared block: after the header come
/// album, artist, date, file name, genre and title as UTF-16, their lengths
/// in the header.
pub fn parse_info(block: &[u8]) -> Option<(String, String, String, String)> {
    let dword = |at: usize| Some(u32::from_le_bytes(block.get(at..at + 4)?.try_into().ok()?) as usize);
    // Album, artist, date, file name, genre, title.
    let lengths = [dword(40)?, dword(44)?, dword(48)?, dword(52)?, dword(56)?, dword(60)?];
    let mut at = HEADER;
    let mut texts = Vec::with_capacity(6);
    for n in lengths {
        let end = at.saturating_add(n.saturating_mul(2)).min(block.len());
        let units: Vec<u16> = block.get(at.min(end)..end)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        texts.push(String::from_utf16_lossy(&units));
        at = end;
    }
    Some((std::mem::take(&mut texts[0]), std::mem::take(&mut texts[1]), std::mem::take(&mut texts[5]), std::mem::take(&mut texts[3])))
}

fn info() -> Option<(String, String, String, String)> {
    unsafe {
        let map = OpenFileMappingW(FILE_MAP_READ.0, false, w!("AIMP2_RemoteInfo")).ok()?;
        let view = MapViewOfFile(map, FILE_MAP_READ, 0, 0, MAP_SIZE);
        let out = (!view.Value.is_null()).then(|| parse_info(std::slice::from_raw_parts(view.Value.cast::<u8>(), MAP_SIZE)));
        if !view.Value.is_null() {
            let _ = UnmapViewOfFile(view);
        }
        let _ = CloseHandle(map);
        out.flatten()
    }
}

pub fn read() -> Option<Track> {
    let window = unsafe { FindWindowW(w!("AIMP2_RemoteInfo"), w!("AIMP2_RemoteInfo")) }.ok()?;
    let get = |property| send(window, WM_PROPERTY_AIMP, property, 0);
    let state = get(STATE)?;
    if state == 0 {
        return None;
    }
    let (album, artist, mut title, file) = info().unwrap_or_default();
    if title.is_empty() {
        title = file.rsplit('\\').next().unwrap_or_default().to_string();
    }
    if title.is_empty() {
        title = "AIMP".into();
    }
    Some(Track {
        window: window.0 as isize,
        playing: state == 2,
        title,
        artist,
        album,
        position_ms: get(POSITION).unwrap_or(0) as u64,
        duration_ms: get(DURATION).unwrap_or(0) as u64,
        file,
    })
}

pub fn act(window: isize, action: MusicAction, duration_ms: u64) {
    let window = HWND(window as *mut _);
    let command = |c| send(window, WM_COMMAND_AIMP, c, 0);
    match action {
        MusicAction::PlayPause => command(PLAYPAUSE),
        MusicAction::Next => command(NEXT),
        MusicAction::Prev => command(PREV),
        MusicAction::Seek(f) => send(window, WM_PROPERTY_AIMP, POSITION | SET, (f64::from(f.clamp(0.0, 1.0)) * duration_ms as f64) as isize),
        MusicAction::Switch => None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_block_is_read_in_its_order() {
        let mut block = vec![0u8; HEADER];
        for (k, text) in ["Al", "Art", "2020", "C:\\a.mp3", "", "Song"].iter().enumerate() {
            let units: Vec<u16> = text.encode_utf16().collect();
            block[40 + 4 * k..44 + 4 * k].copy_from_slice(&(units.len() as u32).to_le_bytes());
            block.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        }
        assert_eq!(parse_info(&block), Some(("Al".into(), "Art".into(), "Song".into(), "C:\\a.mp3".into())));
    }
}

//! The cover of a file AIMP plays: the picture in its tags, or the one lying
//! beside it. AIMP's remote access gives the file's path and no picture.

use std::io::{Read, Seek};
use std::path::Path;

/// Covers and tags larger than this are left out.
const MOST: u64 = 8 * 1024 * 1024;
const BESIDE: [&str; 6] = ["cover", "folder", "front", "album", "albumart", "albumartsmall"];
const PICTURES: [&str; 3] = ["jpg", "jpeg", "png"];

fn be(b: &[u8]) -> usize {
    b.iter().fold(0, |n, &x| (n << 8) | usize::from(x))
}

/// ID3 keeps seven bits to the byte in its sizes.
fn syncsafe(b: &[u8]) -> usize {
    b.iter().fold(0, |n, &x| (n << 7) | usize::from(x & 0x7F))
}

/// An `APIC` frame: encoding, type of picture, which side, a description, then
/// the picture itself.
fn apic(frame: &[u8]) -> Option<&[u8]> {
    let wide = matches!(*frame.first()?, 1 | 2);
    let mime_end = 1 + frame.get(1..)?.iter().position(|&c| c == 0)?;
    let from = mime_end + 2;
    let rest = frame.get(from..)?;
    let end = if wide { rest.chunks_exact(2).position(|c| c == [0, 0])? * 2 + 2 } else { rest.iter().position(|&c| c == 0)? + 1 };
    rest.get(end..).filter(|p| !p.is_empty())
}

/// The first picture in an ID3v2.3 or 2.4 tag (what MP3 files carry).
pub fn from_id3(tag: &[u8]) -> Option<&[u8]> {
    let version = *tag.get(3)?;
    if !tag.starts_with(b"ID3") || !matches!(version, 3 | 4) {
        return None;
    }
    let end = (10 + syncsafe(tag.get(6..10)?)).min(tag.len());
    let mut at = 10;
    // An extended header stands before the frames.
    if tag.get(5)? & 0x40 != 0 {
        at += if version == 4 { syncsafe(tag.get(10..14)?) } else { be(tag.get(10..14)?) + 4 };
    }
    while at + 10 <= end {
        let id = &tag[at..at + 4];
        let size = if version == 4 { syncsafe(&tag[at + 4..at + 8]) } else { be(&tag[at + 4..at + 8]) };
        let frame = tag.get(at + 10..(at + 10).checked_add(size)?)?;
        if id == b"APIC" {
            return apic(frame);
        }
        if size == 0 {
            break;
        }
        at += 10 + size;
    }
    None
}

/// A FLAC `PICTURE` block's data.
pub fn from_flac_block(b: &[u8]) -> Option<&[u8]> {
    let mime = be(b.get(4..8)?);
    let mut at = 8usize.checked_add(mime)?;
    let words = be(b.get(at..at + 4)?);
    // The description, then width, height, depth and colours.
    at = at.checked_add(4 + words + 16)?;
    let n = be(b.get(at..at + 4)?);
    b.get(at + 4..(at + 4).checked_add(n)?).filter(|p| !p.is_empty())
}

fn embedded(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 10];
    f.read_exact(&mut head).ok()?;
    if head.starts_with(b"ID3") {
        let size = syncsafe(&head[6..10]) as u64;
        let mut tag = head.to_vec();
        f.take(size.min(MOST)).read_to_end(&mut tag).ok()?;
        return from_id3(&tag).map(<[u8]>::to_vec);
    }
    if head.starts_with(b"fLaC") {
        f.seek(std::io::SeekFrom::Start(4)).ok()?;
        loop {
            let mut block = [0u8; 4];
            f.read_exact(&mut block).ok()?;
            let size = be(&block[1..]) as u64;
            if block[0] & 0x7F == 6 {
                let mut data = Vec::new();
                (&mut f).take(size.min(MOST)).read_to_end(&mut data).ok()?;
                return from_flac_block(&data).map(<[u8]>::to_vec);
            }
            if block[0] & 0x80 != 0 {
                return None;
            }
            f.seek(std::io::SeekFrom::Current(size as i64)).ok()?;
        }
    }
    None
}

/// A picture named as covers are, in the song's folder.
fn beside(path: &Path) -> Option<Vec<u8>> {
    let dir = path.parent()?;
    BESIDE.iter().flat_map(|name| PICTURES.iter().map(move |ext| dir.join(format!("{name}.{ext}")))).find_map(|p| {
        let size = std::fs::metadata(&p).ok()?.len();
        (size <= MOST).then(|| std::fs::read(&p).ok()).flatten()
    })
}

/// The cover of the file at `path`; none for a stream or a network address.
pub fn of(path: &str) -> Option<Vec<u8>> {
    let path = Path::new(path);
    if !path.is_absolute() || path.to_string_lossy().starts_with("\\\\") {
        return None;
    }
    embedded(path).or_else(|| beside(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id3(frame: &[u8]) -> Vec<u8> {
        let mut body = b"APIC".to_vec();
        body.extend((frame.len() as u32).to_be_bytes());
        body.extend([0, 0]);
        body.extend(frame);
        let mut tag = b"ID3\x03\x00\x00\x00\x00\x00".to_vec();
        tag.push(body.len() as u8);
        tag.extend(body);
        tag
    }

    #[test]
    fn the_picture_is_found_in_an_mp3s_tag() {
        assert_eq!(from_id3(&id3(b"\x00image/png\x00\x03a\x00PIC")), Some(&b"PIC"[..]));
        assert_eq!(from_id3(&id3(b"\x01image/png\x00\x03\xFF\xFEa\x00\x00\x00PIC")), Some(&b"PIC"[..]));
        assert_eq!(from_id3(b"ID3\x03\x00\x00\x00\x00\x00\x00"), None);
    }

    #[test]
    fn the_picture_is_found_in_a_flac_block() {
        let mut b = 3u32.to_be_bytes().to_vec();
        b.extend(9u32.to_be_bytes());
        b.extend(b"image/png");
        b.extend(0u32.to_be_bytes());
        b.extend([0; 16]);
        b.extend(3u32.to_be_bytes());
        b.extend(b"PIC");
        assert_eq!(from_flac_block(&b), Some(&b"PIC"[..]));
        assert_eq!(from_flac_block(&b[..20]), None);
    }

    #[test]
    fn a_stream_has_no_cover() {
        assert_eq!(of("http://radio.example/stream"), None);
    }
}

//! Pure-Rust PNG, JPEG, WebP, and MP4 container dimension reader.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaSize {
    pub width: u32,
    pub height: u32,
}

fn sized(width: u32, height: u32) -> Option<MediaSize> {
    if width > 0 && height > 0 {
        Some(MediaSize { width, height })
    } else {
        None
    }
}

fn u16_be(bytes: &[u8], at: usize) -> Option<u16> {
    let slice: [u8; 2] = bytes.get(at..at + 2)?.try_into().ok()?;
    Some(u16::from_be_bytes(slice))
}

fn u16_le(bytes: &[u8], at: usize) -> Option<u16> {
    let slice: [u8; 2] = bytes.get(at..at + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(slice))
}

fn u32_be(bytes: &[u8], at: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(slice))
}

fn u32_le(bytes: &[u8], at: usize) -> Option<u32> {
    let slice: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(slice))
}

fn u64_be(bytes: &[u8], at: usize) -> Option<u64> {
    let slice: [u8; 8] = bytes.get(at..at + 8)?.try_into().ok()?;
    Some(u64::from_be_bytes(slice))
}

fn png_size(bytes: &[u8]) -> Option<MediaSize> {
    if bytes.len() >= 24 && bytes.get(1..4) == Some(b"PNG") && bytes.get(12..16) == Some(b"IHDR") {
        sized(u32_be(bytes, 16)?, u32_be(bytes, 20)?)
    } else {
        None
    }
}

fn jpeg_size(bytes: &[u8]) -> Option<MediaSize> {
    if bytes.first().copied() != Some(0xff) || bytes.get(1).copied() != Some(0xd8) {
        return None;
    }
    let mut at = 2;
    while at + 9 < bytes.len() && bytes[at] == 0xff {
        let marker = bytes[at + 1];
        let is_frame =
            (0xc0..=0xcf).contains(&marker) && marker != 0xc4 && marker != 0xc8 && marker != 0xcc;
        if is_frame {
            return sized(
                u32::from(u16_be(bytes, at + 7)?),
                u32::from(u16_be(bytes, at + 5)?),
            );
        }
        at += 2 + usize::from(u16_be(bytes, at + 2)?);
    }
    None
}

fn webp_size(bytes: &[u8]) -> Option<MediaSize> {
    if bytes.len() < 30 || bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return None;
    }
    let chunk = bytes.get(12..16)?;
    if chunk == b"VP8 " {
        return sized(
            u32::from(u16_le(bytes, 26)? & 0x3fff),
            u32::from(u16_le(bytes, 28)? & 0x3fff),
        );
    }
    if chunk == b"VP8L" {
        let bits = u32_le(bytes, 21)?;
        return sized((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1);
    }
    if chunk == b"VP8X" {
        let width =
            u32::from(bytes[24]) | (u32::from(bytes[25]) << 8) | (u32::from(bytes[26]) << 16);
        let height =
            u32::from(bytes[27]) | (u32::from(bytes[28]) << 8) | (u32::from(bytes[29]) << 16);
        return sized(width + 1, height + 1);
    }
    None
}

fn track_header_size(bytes: &[u8], at: usize) -> Option<MediaSize> {
    let version = *bytes.get(at)?;
    let size_at = at + if version == 1 { 88 } else { 76 };
    if size_at + 8 <= bytes.len() {
        sized(
            u32_be(bytes, size_at)? >> 16,
            u32_be(bytes, size_at + 4)? >> 16,
        )
    } else {
        None
    }
}

fn search_mp4_boxes(bytes: &[u8], start: usize, end: usize) -> Option<MediaSize> {
    let mut at = start;
    while at + 8 <= end {
        let declared = u32_be(bytes, at)?;
        let box_type = bytes.get(at + 4..at + 8)?;
        let header = if declared == 1 { 16 } else { 8 };
        let size = if declared == 0 {
            end - at
        } else if declared == 1 {
            usize::try_from(u64_be(bytes, at + 8)?).ok()?
        } else {
            usize::try_from(declared).ok()?
        };
        if size < header || at + size > end {
            return None;
        }
        if box_type == b"tkhd" {
            if let Some(found) = track_header_size(bytes, at + header) {
                return Some(found);
            }
        } else if (box_type == b"moov" || box_type == b"trak")
            && let Some(found) = search_mp4_boxes(bytes, at + header, at + size)
        {
            return Some(found);
        }
        at += size;
    }
    None
}

fn mp4_size(bytes: &[u8]) -> Option<MediaSize> {
    if bytes.len() < 12 || bytes.get(4..8) != Some(b"ftyp") {
        return None;
    }
    search_mp4_boxes(bytes, 0, bytes.len())
}

pub fn media_size_of(file: &str, bytes: &[u8]) -> Option<MediaSize> {
    let ext = file
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => png_size(bytes),
        "jpg" | "jpeg" => jpeg_size(bytes),
        "webp" => webp_size(bytes),
        "mp4" => mp4_size(bytes),
        _ => None,
    }
}

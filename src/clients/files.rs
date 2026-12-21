//! Torrent and NZB files sent from the browser: checked here, then handed over without ever being written to disk.
//! A .torrent often holds a personal tracker key: no message and no log repeats its content, hence no `Debug` either.
use anyhow::{Result, bail};
use axum::body::Bytes;

use crate::i18n::msg;
use crate::store::Kind;

/// Files picked at once. Each one travels in its own request.
pub const FILES_MAX: usize = 20;
/// The largest of `max_bytes`: what the upload route lets through.
pub const MAX_BYTES: usize = 50 << 20;
const NAME_MAX: usize = 200;

pub struct Upload {
    pub name: String,
    pub data: Bytes,
}

impl Upload {
    pub fn part(&self) -> reqwest::multipart::Part {
        reqwest::multipart::Part::stream_with_length(self.data.clone(), self.data.len() as u64)
            .file_name(self.name.clone())
    }
}

pub fn max_bytes(kind: Kind) -> usize {
    match kind {
        Kind::Qbittorrent => 10 << 20,
        Kind::Sabnzbd => MAX_BYTES,
    }
}

pub fn extensions(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Qbittorrent => &[".torrent"],
        Kind::Sabnzbd => &[".nzb", ".nzb.gz"],
    }
}

/// File name without its folders nor control characters, shortened if needed. `None` if the extension is not the expected one.
fn clean_name(kind: Kind, raw: &str) -> Option<String> {
    let name: String = raw.rsplit(['/', '\\']).next()?.chars().filter(|c| !c.is_control()).collect();
    let lower = name.to_ascii_lowercase();
    let ext = extensions(kind).iter().find(|e| lower.ends_with(**e))?;
    let mut stem = name[..name.len() - ext.len()].trim();
    while stem.len() > NAME_MAX {
        stem = &stem[..stem.char_indices().next_back()?.0];
    }
    (!stem.is_empty()).then(|| format!("{}{ext}", stem.trim_end()))
}

/// Does the beginning match the extension? The XML of an NZB is left to SABnzbd, and nothing is decompressed.
fn looks_right(name: &str, data: &[u8]) -> bool {
    if name.ends_with(".torrent") {
        // A dictionary: "d", then the length of its first key.
        return data.starts_with(b"d")
            && data.get(1).is_some_and(u8::is_ascii_digit)
            && data.trim_ascii_end().ends_with(b"e");
    }
    if name.ends_with(".gz") {
        return data.starts_with(&[0x1f, 0x8b]);
    }
    let start = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data).trim_ascii_start();
    let head = start[..start.len().min(64 << 10)].to_ascii_lowercase();
    head.starts_with(b"<") && head.windows(4).any(|w| w == b"<nzb")
}

pub fn check_file(kind: Kind, raw_name: &str, data: Bytes) -> Result<Upload> {
    let Some(name) = clean_name(kind, raw_name) else {
        match kind {
            Kind::Qbittorrent => bail!(msg!("A .torrent file is expected")),
            Kind::Sabnzbd => bail!(msg!("A .nzb or .nzb.gz file is expected")),
        }
    };
    if data.is_empty() {
        bail!(msg!("Empty file"));
    }
    if data.len() > max_bytes(kind) {
        bail!(too_big(kind));
    }
    if !looks_right(&name, &data) {
        match kind {
            Kind::Qbittorrent => bail!(msg!("This file is not a torrent")),
            Kind::Sabnzbd => bail!(msg!("This file is not an NZB")),
        }
    }
    Ok(Upload { name, data })
}

pub fn too_big(kind: Kind) -> crate::i18n::Msg {
    msg!("File too large: {0} at most", crate::units::current().bytes(max_bytes(kind) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        for (kind, raw, want) in [
            (Kind::Qbittorrent, "a.torrent", Some("a.torrent")),
            (Kind::Qbittorrent, "../../etc/Demo É.TORRENT", Some("Demo É.torrent")),
            (Kind::Qbittorrent, "C:\\fakepath\\b\r\n\u{0}.torrent", Some("b.torrent")),
            (Kind::Sabnzbd, "a.b.nzb", Some("a.b.nzb")),
            (Kind::Sabnzbd, "a.nzb.gz", Some("a.nzb.gz")),
            (Kind::Sabnzbd, "a.gz", None),
            (Kind::Sabnzbd, "a.torrent", None),
            (Kind::Qbittorrent, "a.nzb", None),
            (Kind::Qbittorrent, " .torrent", None),
            (Kind::Qbittorrent, "a.torrent/", None),
            (Kind::Qbittorrent, "", None),
        ] {
            assert_eq!(clean_name(kind, raw).as_deref(), want, "{raw:?}");
        }
        let long = clean_name(Kind::Sabnzbd, &format!("{}.nzb", "é".repeat(500))).unwrap();
        assert!(long.len() <= NAME_MAX + 4 && long.ends_with("é.nzb"));
    }

    #[test]
    fn content_must_match_the_extension() {
        let _fr = crate::i18n::french();
        let nzb = br#"<?xml version="1.0"?><!DOCTYPE nzb><nzb xmlns="x"></nzb>"#;
        for (kind, name, data, ok) in [
            (Kind::Qbittorrent, "a.torrent", &b"d8:announce3:abc4:infod4:name1:aee"[..], true),
            (Kind::Qbittorrent, "a.torrent", b"<html>", false),
            (Kind::Qbittorrent, "a.torrent", b"d8:announce3:ab", false),
            (Kind::Qbittorrent, "a.torrent", b"dossier", false),
            (Kind::Qbittorrent, "a.torrent", b"", false),
            (Kind::Sabnzbd, "a.nzb", nzb, true),
            (Kind::Sabnzbd, "a.nzb", b"\xef\xbb\xbf \n<NZB>", true),
            (Kind::Sabnzbd, "a.nzb", b"<!DOCTYPE html><html>", false),
            (Kind::Sabnzbd, "a.nzb", b"texte <nzb>", false),
            (Kind::Sabnzbd, "a.nzb", b"", false),
            (Kind::Sabnzbd, "a.nzb.gz", &[0x1f, 0x8b, 8], true),
            (Kind::Sabnzbd, "a.nzb.gz", nzb, false),
        ] {
            assert_eq!(
                check_file(kind, name, Bytes::from_static(data)).is_ok(),
                ok,
                "{name} {:?}",
                String::from_utf8_lossy(data)
            );
        }
        for kind in [Kind::Sabnzbd, Kind::Qbittorrent] {
            let data = Bytes::from(vec![b'd'; max_bytes(kind) + 1]);
            let refused = check_file(kind, &format!("a{}", extensions(kind)[0]), data).err().unwrap().to_string();
            assert!(
                refused.contains("trop gros")
                    && refused.contains(if kind == Kind::Sabnzbd { "50,0 Mo" } else { "10,0 Mo" }),
                "{refused}"
            );
            assert!(max_bytes(kind) <= MAX_BYTES);
        }
    }
}

//! Unpacking the Chrome download: a plain zip reader (stored and deflated entries) that keeps the programs'
//! executable bits and the symbolic links a macOS app bundle needs, and refuses any entry that would land outside
//! the folder it unpacks into.

use anyhow::{anyhow, bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

struct Entry {
    name: String,
    method: u16,
    compressed: u64,
    size: u64,
    offset: u64,
    mode: Option<u32>,
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}

fn entries(f: &mut File) -> Result<Vec<Entry>> {
    let len = f.metadata()?.len();
    let tail = len.min(66_000 + 22);
    f.seek(SeekFrom::Start(len - tail))?;
    let mut buf = vec![0u8; tail as usize];
    f.read_exact(&mut buf)?;
    let eocd = (0..buf.len().saturating_sub(21)).rev().find(|&i| u32_at(&buf, i) == 0x0605_4b50).ok_or_else(|| anyhow!("not a zip file"))?;
    let mut count = u16_at(&buf, eocd + 10) as u64;
    let mut cd_size = u32_at(&buf, eocd + 12) as u64;
    let mut cd_offset = u32_at(&buf, eocd + 16) as u64;
    // Zip64: the real numbers are in the zip64 end record, which the locator just before the end record points to.
    if (cd_offset == 0xFFFF_FFFF || count == 0xFFFF) && eocd >= 20 && u32_at(&buf, eocd - 20) == 0x0706_4b50 {
        let at = u64_at(&buf, eocd - 20 + 8);
        let mut z = [0u8; 56];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut z)?;
        if u32_at(&z, 0) != 0x0606_4b50 {
            bail!("a broken zip64 record");
        }
        count = u64_at(&z, 32);
        cd_size = u64_at(&z, 40);
        cd_offset = u64_at(&z, 48);
    }
    f.seek(SeekFrom::Start(cd_offset))?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd)?;
    let mut out = Vec::with_capacity(count as usize);
    let mut i = 0usize;
    while i + 46 <= cd.len() && u32_at(&cd, i) == 0x0201_4b50 {
        let made_by_unix = cd[i + 5] == 3;
        let method = u16_at(&cd, i + 10);
        let mut compressed = u32_at(&cd, i + 20) as u64;
        let mut size = u32_at(&cd, i + 24) as u64;
        let name_len = u16_at(&cd, i + 28) as usize;
        let extra_len = u16_at(&cd, i + 30) as usize;
        let comment_len = u16_at(&cd, i + 32) as usize;
        let external = u32_at(&cd, i + 38);
        let mut offset = u32_at(&cd, i + 42) as u64;
        let name = String::from_utf8_lossy(&cd[i + 46..i + 46 + name_len]).into_owned();
        // Zip64 extra field: the sizes and offset that didn't fit, in this order.
        let mut e = i + 46 + name_len;
        let end = e + extra_len;
        while e + 4 <= end {
            let (id, n) = (u16_at(&cd, e), u16_at(&cd, e + 2) as usize);
            if id == 1 {
                let mut p = e + 4;
                for field in [&mut size, &mut compressed, &mut offset] {
                    if *field == 0xFFFF_FFFF && p + 8 <= e + 4 + n {
                        *field = u64_at(&cd, p);
                        p += 8;
                    }
                }
            }
            e += 4 + n;
        }
        let mode = (made_by_unix && external >> 16 != 0).then_some(external >> 16);
        out.push(Entry { name, method, compressed, size, offset, mode });
        i = end + comment_len;
    }
    Ok(out)
}

/// Where an entry goes inside `dest`, or None if its name would leave it.
fn target(dest: &Path, name: &str) -> Option<PathBuf> {
    let rel = Path::new(name);
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(dest.join(rel))
}

/// Unpack the zip at `zip` into `dest` (made if missing).
pub fn extract(zip: &Path, dest: &Path) -> Result<()> {
    let mut f = File::open(zip).with_context(|| format!("opening {}", zip.display()))?;
    std::fs::create_dir_all(dest)?;
    for e in entries(&mut f)? {
        let out = target(dest, e.name.trim_end_matches('/')).ok_or_else(|| anyhow!("the download has an unsafe file name: {}", e.name))?;
        let kind = e.mode.map(|m| m & 0o170000);
        if e.name.ends_with('/') || kind == Some(0o040000) {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        let mut local = [0u8; 30];
        f.seek(SeekFrom::Start(e.offset))?;
        f.read_exact(&mut local)?;
        if u32_at(&local, 0) != 0x0403_4b50 {
            bail!("a broken entry in the download: {}", e.name);
        }
        let skip = u16_at(&local, 26) as i64 + u16_at(&local, 28) as i64;
        f.seek(SeekFrom::Current(skip))?;
        let raw = (&mut f).take(e.compressed);
        let mut data = Vec::with_capacity(e.size as usize);
        match e.method {
            0 => {
                raw.take(e.size).read_to_end(&mut data)?;
            }
            8 => {
                flate2::read::DeflateDecoder::new(raw).read_to_end(&mut data)?;
            }
            m => bail!("the download uses a zip method Leeway doesn't read ({m}) for {}", e.name),
        }
        if data.len() as u64 != e.size {
            bail!("{} came out the wrong size", e.name);
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if kind == Some(0o120000) {
            let link = String::from_utf8_lossy(&data).into_owned();
            // A link may point within the folder only.
            let resolved = out.parent().unwrap_or(dest).join(&link);
            let mut depth = 0i32;
            for c in resolved.strip_prefix(dest).map(|p| p.components().collect::<Vec<_>>()).unwrap_or_default() {
                match c {
                    Component::ParentDir => depth -= 1,
                    Component::Normal(_) => depth += 1,
                    _ => {}
                }
                if depth < 0 {
                    bail!("the download has a link that leaves its folder: {}", e.name);
                }
            }
            if Path::new(&link).is_absolute() {
                bail!("the download has a link that leaves its folder: {}", e.name);
            }
            let _ = std::fs::remove_file(&out);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link, &out)?;
            #[cfg(not(unix))]
            std::fs::write(&out, &data)?;
            continue;
        }
        std::fs::write(&out, &data)?;
        #[cfg(unix)]
        if let Some(m) = e.mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(m & 0o755))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Build a zip by hand: (name, data, unix mode, deflate?).
    fn build(entries: &[(&str, &[u8], u32, bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data, mode, deflate) in entries {
            let body = if *deflate {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(data).unwrap();
                e.finish().unwrap()
            } else {
                data.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            let offset = out.len() as u32;
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0]);
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 8]); // time, date, crc
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&body);
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&[20, 3, 20, 0, 0, 0]);
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&[0; 8]);
            cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&[0; 8]); // extra, comment, disk, internal
            cd.extend_from_slice(&(mode << 16).to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    #[test]
    fn unpacks_files_folders_modes_and_links() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("c.zip");
        std::fs::write(
            &zip,
            build(&[
                ("chrome-linux64/", b"", 0o040755, false),
                ("chrome-linux64/chrome", b"#!/bin/sh\necho hi\n", 0o100755, true),
                ("chrome-linux64/data/readme.txt", b"plain", 0o100644, false),
                ("chrome-linux64/latest", b"chrome", 0o120777, false),
            ]),
        )
        .unwrap();
        let out = dir.path().join("out");
        extract(&zip, &out).unwrap();
        assert_eq!(std::fs::read(out.join("chrome-linux64/chrome")).unwrap(), b"#!/bin/sh\necho hi\n");
        assert_eq!(std::fs::read(out.join("chrome-linux64/data/readme.txt")).unwrap(), b"plain");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = std::fs::metadata(out.join("chrome-linux64/chrome")).unwrap().permissions().mode();
            assert_eq!(m & 0o111, 0o111);
            assert_eq!(std::fs::read_link(out.join("chrome-linux64/latest")).unwrap(), Path::new("chrome"));
        }
    }

    #[test]
    fn refuses_names_and_links_that_leave_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [build(&[("../evil", b"x", 0o100644, false)]), build(&[("a/link", b"../../etc", 0o120777, false)]), build(&[("/abs", b"x", 0o100644, false)])] {
            let zip = dir.path().join("bad.zip");
            std::fs::write(&zip, bad).unwrap();
            assert!(extract(&zip, &dir.path().join("out")).is_err());
        }
        assert!(!dir.path().join("evil").exists());
    }
}

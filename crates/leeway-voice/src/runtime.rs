//! ONNX Runtime, the library the voice models run on. It isn't built into Leeway: the download fetches Microsoft's
//! release archive for this computer at a fixed version, checks its SHA-256, takes the one library out of it and
//! deletes the archive. The engine loads that library the first time the microphone is used.
//!
//! Version 1.23.2 is the last with a build for Intel Macs. The archives are the CPU builds: CoreML (the Mac's GPU and
//! Neural Engine) is in the Mac ones; on Windows and Linux "GPU" runs on the CPU until a GPU build is added.

use std::io::Read;
use std::path::{Path, PathBuf};

use cutlass_download::ModelFile;

/// The folder in Leeway's model folder that holds the library.
pub const FOLDER: &str = "microsoft--onnxruntime-1.23.2";

/// ONNX Runtime for one kind of computer: its release archive, where the library is inside it, and the library.
#[derive(Clone, Copy, Debug)]
pub struct Runtime {
    pub archive: ModelFile,
    /// The library's path inside the archive.
    pub inside: &'static str,
    /// The library's name once unpacked.
    pub lib: &'static str,
    pub lib_bytes: u64,
}

#[cfg(test)]
const BASE: &str = "https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/";

macro_rules! runtime {
    ($archive:literal, $sha:literal, $bytes:literal, $inside:literal, $lib:literal, $lib_bytes:literal) => {
        Runtime {
            archive: ModelFile {
                folder: FOLDER,
                file: $archive,
                url: concat!("https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/", $archive),
                sha256: $sha,
                bytes: $bytes,
            },
            inside: $inside,
            lib: $lib,
            lib_bytes: $lib_bytes,
        }
    };
}

/// Every build Leeway knows, for the test that checks them; [`for_this_computer`] picks one.
pub const ALL: [Runtime; 6] = [
    runtime!(
        "onnxruntime-linux-x64-1.23.2.tgz",
        "1fa4dcaef22f6f7d5cd81b28c2800414350c10116f5fdd46a2160082551c5f9b",
        8_309_231,
        "onnxruntime-linux-x64-1.23.2/lib/libonnxruntime.so.1.23.2",
        "libonnxruntime.so",
        22_326_072
    ),
    runtime!(
        "onnxruntime-linux-aarch64-1.23.2.tgz",
        "7c63c73560ed76b1fac6cff8204ffe34fe180e70d6582b5332ec094810241e5c",
        7_254_068,
        "onnxruntime-linux-aarch64-1.23.2/lib/libonnxruntime.so.1.23.2",
        "libonnxruntime.so",
        18_693_384
    ),
    runtime!(
        "onnxruntime-osx-arm64-1.23.2.tgz",
        "b4d513ab2b26f088c66891dbbc1408166708773d7cc4163de7bdca0e9bbb7856",
        9_999_931,
        "./onnxruntime-osx-arm64-1.23.2/lib/libonnxruntime.1.23.2.dylib",
        "libonnxruntime.dylib",
        35_138_784
    ),
    runtime!(
        "onnxruntime-osx-x86_64-1.23.2.tgz",
        "d10359e16347b57d9959f7e80a225a5b4a66ed7d7e007274a15cae86836485a6",
        11_676_322,
        "./onnxruntime-osx-x86_64-1.23.2/lib/libonnxruntime.1.23.2.dylib",
        "libonnxruntime.dylib",
        39_742_608
    ),
    runtime!(
        "onnxruntime-win-x64-1.23.2.zip",
        "0b38df9af21834e41e73d602d90db5cb06dbd1ca618948b8f1d66d607ac9f3cd",
        78_127_794,
        "onnxruntime-win-x64-1.23.2/lib/onnxruntime.dll",
        "onnxruntime.dll",
        14_186_016
    ),
    runtime!(
        "onnxruntime-win-arm64-1.23.2.zip",
        "1cfe88b6435df3b5fb0e9f6bd7d6f5df1e887b6174de7f6e2a47bab956f3f168",
        78_932_411,
        "onnxruntime-win-arm64-1.23.2/lib/onnxruntime.dll",
        "onnxruntime.dll",
        14_868_512
    ),
];

/// The build for this computer, or none where ONNX Runtime has no release build.
pub fn for_this_computer() -> Option<&'static Runtime> {
    let name = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-aarch64",
        ("macos", "aarch64") => "osx-arm64",
        ("macos", "x86_64") => "osx-x86_64",
        ("windows", "x86_64") => "win-x64",
        ("windows", "aarch64") => "win-arm64",
        _ => return None,
    };
    ALL.iter().find(|r| r.archive.file.starts_with(&format!("onnxruntime-{name}-")))
}

/// Where the unpacked library is.
pub fn lib_path(models: &Path, r: &Runtime) -> PathBuf {
    models.join(FOLDER).join(r.lib)
}

/// Whether the library is unpacked and whole.
pub fn present(models: &Path, r: &Runtime) -> bool {
    std::fs::metadata(lib_path(models, r)).is_ok_and(|m| m.is_file() && m.len() == r.lib_bytes)
}

/// Take the library out of the downloaded archive, then delete the archive.
pub fn unpack(models: &Path, r: &Runtime) -> Result<(), String> {
    let archive = models.join(FOLDER).join(r.archive.file);
    let out = lib_path(models, r);
    let partial = out.with_extension("partial");
    let bytes = read_lib(&archive, r)?;
    if bytes.len() as u64 != r.lib_bytes {
        return Err(format!("ONNX Runtime's library is {} bytes, not {}", bytes.len(), r.lib_bytes));
    }
    std::fs::write(&partial, &bytes).map_err(|e| format!("Couldn't write {}: {e}", partial.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&partial, &out).map_err(|e| format!("Couldn't move {} into place: {e}", out.display()))?;
    let _ = std::fs::remove_file(&archive);
    Ok(())
}

fn read_lib(archive: &Path, r: &Runtime) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(archive).map_err(|e| format!("Couldn't open {}: {e}", archive.display()))?;
    let missing = || format!("{} isn't in {}", r.inside, r.archive.file);
    let mut out = vec![];
    if r.archive.file.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("Couldn't read {}: {e}", r.archive.file))?;
        let mut entry = zip.by_name(r.inside).map_err(|_| missing())?;
        entry.read_to_end(&mut out).map_err(|e| e.to_string())?;
        return Ok(out);
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in tar.entries().map_err(|e| format!("Couldn't read {}: {e}", r.archive.file))? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
        if path == r.inside {
            entry.read_to_end(&mut out).map_err(|e| e.to_string())?;
            return Ok(out);
        }
    }
    Err(missing())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_build_is_pinned() {
        for r in ALL {
            assert!(r.archive.url.starts_with(BASE), "{}", r.archive.url);
            assert!(r.archive.url.ends_with(r.archive.file));
            assert_eq!(r.archive.sha256.len(), 64);
            assert!(r.inside.ends_with(".so.1.23.2") || r.inside.ends_with(".1.23.2.dylib") || r.inside.ends_with(".dll"));
        }
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(for_this_computer().unwrap().archive.file, "onnxruntime-linux-x64-1.23.2.tgz");
        }
    }

    #[test]
    fn unpacks_the_library_from_a_tgz() {
        let dir = tempfile::tempdir().unwrap();
        let r = Runtime { lib_bytes: 5, ..ALL[0] };
        std::fs::create_dir_all(dir.path().join(FOLDER)).unwrap();
        let gz = flate2::write::GzEncoder::new(
            std::fs::File::create(dir.path().join(FOLDER).join(r.archive.file)).unwrap(),
            flate2::Compression::fast(),
        );
        let mut t = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        h.set_size(5);
        h.set_mode(0o755);
        h.set_cksum();
        t.append_data(&mut h, r.inside, &b"hello"[..]).unwrap();
        t.into_inner().unwrap().finish().unwrap();
        unpack(dir.path(), &r).unwrap();
        assert!(present(dir.path(), &r));
        assert!(!dir.path().join(FOLDER).join(r.archive.file).exists(), "the archive is deleted");
    }
}

// rust/crates/bf-core/src/engine_extract.rs
use crate::engine::{ArchiveKind, Extractor};
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct SystemExtractor;

impl Extractor for SystemExtractor {
    fn extract(&self, archive: &Path, dest: &Path, kind: ArchiveKind) -> Result<PathBuf, String> {
        match kind {
            ArchiveKind::Dmg => extract_dmg(archive, dest),
            ArchiveKind::Zip => extract_zip(archive, dest),
        }
    }
}

fn run(cmd: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{cmd} thất bại ({})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn extract_dmg(dmg: &Path, dest: &Path) -> Result<PathBuf, String> {
    let mount = tempfile_dir()?;
    run("hdiutil", &["attach".as_ref(), dmg.as_os_str(), "-nobrowse".as_ref(), "-readonly".as_ref(), "-mountpoint".as_ref(), mount.as_os_str()])?;
    let result = (|| {
        let app = std::fs::read_dir(&mount).map_err(|e| e.to_string())?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .find(|n| n.to_string_lossy().ends_with(".app"))
            .ok_or("Không tìm thấy .app trong file dmg")?;
        let app_path = dest.join(&app);
        run("ditto", &[mount.join(&app).as_os_str(), app_path.as_os_str()])?;
        let plist = app_path.join("Contents").join("Info.plist");
        let exe = run("plutil", &["-extract".as_ref(), "CFBundleExecutable".as_ref(), "raw".as_ref(), plist.as_os_str()])?;
        Ok(app_path.join("Contents").join("MacOS").join(exe.trim()))
    })();
    let _ = run("hdiutil", &["detach".as_ref(), mount.as_os_str(), "-force".as_ref()]);
    let _ = std::fs::remove_dir_all(&mount);
    result
}

fn tempfile_dir() -> Result<PathBuf, String> {
    let p = std::env::temp_dir().join(format!("bf-dmg-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

/// Giải nén zip bằng thư viện Rust (không phụ thuộc tar hay PowerShell), rồi tìm chrome.exe.
fn extract_zip(zip: &Path, dest: &Path) -> Result<PathBuf, String> {
    let file = std::fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    archive.extract(dest).map_err(|e| e.to_string())?;
    find_file(dest, "chrome.exe").ok_or_else(|| "Không tìm thấy chrome.exe trong file zip".to_string())
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let ft = entry.file_type().ok()?;
        if ft.is_file() && entry.file_name().to_string_lossy().to_lowercase() == name {
            return Some(path);
        }
        if ft.is_dir() {
            if let Some(found) = find_file(&path, name) {
                return Some(found);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn zip_extracts_and_finds_chrome_exe_case_insensitive() {
        let d = tempfile::tempdir().unwrap();
        let zpath = d.path().join("e.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zpath).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.add_directory("ungoogled/", o).unwrap();
            w.start_file("ungoogled/Chrome.EXE", o).unwrap();
            w.write_all(b"MZ").unwrap();
            w.finish().unwrap();
        }
        let dest = d.path().join("out");
        std::fs::create_dir_all(&dest).unwrap();
        let exe = SystemExtractor.extract(&zpath, &dest, ArchiveKind::Zip).unwrap();
        assert!(exe.ends_with("ungoogled/Chrome.EXE"));
    }

    #[test]
    fn zip_without_chrome_exe_errors() {
        let d = tempfile::tempdir().unwrap();
        let zpath = d.path().join("e.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zpath).unwrap());
            w.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
            w.finish().unwrap();
        }
        assert_eq!(SystemExtractor.extract(&zpath, d.path(), ArchiveKind::Zip).unwrap_err(), "Không tìm thấy chrome.exe trong file zip");
    }

    /// Thủ công: BF_TEST_ENGINE_DMG=/đường/dẫn/file.dmg cargo test -p bf-core -- --ignored dmg_real
    #[test]
    #[ignore]
    fn dmg_real_extracts_when_env_set() {
        let Ok(dmg) = std::env::var("BF_TEST_ENGINE_DMG") else { return };
        let d = tempfile::tempdir().unwrap();
        let exe = SystemExtractor.extract(Path::new(&dmg), d.path(), ArchiveKind::Dmg).unwrap();
        assert!(exe.exists(), "{exe:?}");
    }
}

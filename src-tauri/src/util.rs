//! Small shared helpers: path safety checks and image data URLs.

use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};

/// Names that come from other apps' files or from the UI: allow only a bare file name,
/// never `..`, separators, drive prefixes or network paths.
pub fn is_plain_file_name(s: &str) -> bool {
    !s.contains(['/', '\\', ':']) && Path::new(s).file_name().is_some_and(|n| n == s)
}

/// `dir/name`, refusing any name that isn't a bare file name.
pub fn child(dir: &Path, name: &str) -> AppResult<PathBuf> {
    if is_plain_file_name(name) {
        Ok(dir.join(name))
    } else {
        Err(AppError::Invalid(format!("Refusing unsafe file name '{name}'")))
    }
}

/// `root/rel` for a relative path like `mods/a.jar` or `config/x/y.toml`, refusing
/// anything that could leave `root` (`..`, absolute paths, drive or network prefixes).
/// This is the zip-slip guard for snapshots and modpack imports.
pub fn join_rel(root: &Path, rel: &str) -> AppResult<PathBuf> {
    let parts: Vec<&str> = rel.split(['/', '\\']).collect();
    if parts.iter().any(|p| !is_plain_file_name(p)) {
        return Err(AppError::Invalid(format!("Refusing unsafe path '{rel}'")));
    }
    Ok(parts.iter().fold(root.to_path_buf(), |acc, p| acc.join(p)))
}

/// A path on a local disk. Touching a `\\server\share` path makes Windows try to sign in
/// to that server, which can leak the user's credentials hash.
pub fn is_local_path(p: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(p.components().next(), Some(Component::Prefix(pre))
            if matches!(pre.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    {
        p.is_absolute()
    }
}

/// Refuses to touch an instance while Minecraft runs from it: the game holds its jars
/// open, and swapping mods under a running game corrupts the session at best.
pub fn ensure_minecraft_closed(dir: &Path) -> AppResult<()> {
    if minecraft_running(dir) {
        Err(AppError::Invalid(
            "Minecraft is running from this instance. Close the game, then try again.".into(),
        ))
    } else {
        Ok(())
    }
}

/// A Java process whose working folder is `dir` or whose command line mentions it
/// (launchers pass `--gameDir <dir>`).
fn minecraft_running(dir: &Path) -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let norm = |s: &str| if cfg!(windows) { s.to_lowercase().replace('/', "\\") } else { s.to_string() };
    let needle = norm(&dir.to_string_lossy());
    let Ok(mut sys) = System::new() else { return false };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).with_cwd(UpdateKind::Always),
    );
    sys.processes().values().any(|p| {
        p.name().to_string_lossy().to_lowercase().starts_with("java")
            && (p.cwd().is_some_and(|c| norm(&c.to_string_lossy()) == needle)
                || p.cmd().iter().any(|a| norm(&a.to_string_lossy()).contains(&needle)))
    })
}

/// `data:` URL for a small image, so the webview never needs file access.
pub fn image_data_url(bytes: &[u8], file_name: &str) -> Option<String> {
    let ext = Path::new(file_name).extension()?.to_str()?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    (bytes.len() <= 512 * 1024).then(|| format!("data:{mime};base64,{}", base64(bytes)))
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |acc, (i, &b)| acc | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Copies every file under `from` into `to`, leaving files that already exist in `to` alone.
pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in std::fs::read_dir(from)?.flatten() {
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else if !dest.exists() {
            std::fs::create_dir_all(to)?;
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        for (input, want) in
            [("", ""), ("M", "TQ=="), ("Ma", "TWE="), ("Man", "TWFu"), ("foobar", "Zm9vYmFy")]
        {
            assert_eq!(base64(input.as_bytes()), want);
        }
    }

    #[test]
    fn file_names_and_paths_are_contained() {
        assert!(is_plain_file_name("cool") && is_plain_file_name("sodium-0.6.jar.disabled"));
        for bad in ["", ".", "..", "../x", "a/b", r"a\b", r"\\srv\share\x", "C:x", "C:/x", "/etc/x"] {
            assert!(!is_plain_file_name(bad), "{bad}");
            assert!(child(Path::new("/i"), bad).is_err());
        }
        #[cfg(windows)]
        {
            assert!(is_local_path(Path::new(r"C:\Users\x\icon.png")));
            assert!(!is_local_path(Path::new(r"\\evil\share\icon.png")));
            assert!(!is_local_path(Path::new(r"\\?\UNC\evil\share\icon.png")));
            assert!(!is_local_path(Path::new("relative.png")));
        }
    }

    #[test]
    fn join_rel_stays_inside_root() {
        let root = Path::new("/inst");
        assert_eq!(join_rel(root, "mods/a.jar").unwrap(), root.join("mods").join("a.jar"));
        assert_eq!(join_rel(root, r"config\x\y.toml").unwrap(), root.join("config").join("x").join("y.toml"));
        for bad in ["", "../x", "mods/../../x", "/etc/passwd", r"C:\x", r"\\srv\s\x", "a/./b", "mods/.."] {
            assert!(join_rel(root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn data_url_only_for_small_images() {
        assert_eq!(image_data_url(b"Man", "a.PNG").as_deref(), Some("data:image/png;base64,TWFu"));
        assert!(image_data_url(b"x", "a.svg").is_none());
        assert!(image_data_url(&vec![0; 600 * 1024], "a.png").is_none());
    }
}

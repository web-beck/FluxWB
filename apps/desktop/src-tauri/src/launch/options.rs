//! Launch options: Java, memory, JVM arguments, environment, window size, hook commands and
//! what the launcher does while the game runs. Global defaults live in settings; each instance
//! can override any of them, and unset fields inherit.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::{instances, settings};

pub const DEFAULT_MIN_MB: u32 = 512;
pub const DEFAULT_MAX_MB: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnLaunch {
    Stay,
    Minimize,
    /// Hide the launcher and bring it back when the game closes.
    Hide,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchOptions {
    /// A java binary; unset means Mojang's runtime for the version.
    pub java_path: Option<String>,
    pub min_memory_mb: Option<u32>,
    pub max_memory_mb: Option<u32>,
    pub jvm_args: Option<String>,
    /// Added to the game's environment; an instance's entries go on top of the global ones.
    pub env: BTreeMap<String, String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fullscreen: Option<bool>,
    pub pre_launch: Option<String>,
    pub post_exit: Option<String>,
    pub on_launch: Option<OnLaunch>,
}

impl LaunchOptions {
    /// This instance's options with the global defaults filled in.
    pub fn over(&self, global: &LaunchOptions) -> LaunchOptions {
        let mut env = global.env.clone();
        env.extend(self.env.clone());
        LaunchOptions {
            java_path: self.java_path.clone().or_else(|| global.java_path.clone()),
            min_memory_mb: self.min_memory_mb.or(global.min_memory_mb),
            max_memory_mb: self.max_memory_mb.or(global.max_memory_mb),
            jvm_args: self.jvm_args.clone().or_else(|| global.jvm_args.clone()),
            env,
            width: self.width.or(global.width),
            height: self.height.or(global.height),
            fullscreen: self.fullscreen.or(global.fullscreen),
            pre_launch: self.pre_launch.clone().or_else(|| global.pre_launch.clone()),
            post_exit: self.post_exit.clone().or_else(|| global.post_exit.clone()),
            on_launch: self.on_launch.or(global.on_launch),
        }
    }

    /// Heap flags first, so the user's own JVM arguments can still override them.
    pub fn jvm(&self) -> AppResult<Vec<String>> {
        let max = self.max_memory_mb.unwrap_or(DEFAULT_MAX_MB);
        let min = self.min_memory_mb.unwrap_or(DEFAULT_MIN_MB).min(max);
        let mut out = vec![format!("-Xms{min}M"), format!("-Xmx{max}M")];
        out.extend(split_args(self.jvm_args.as_deref().unwrap_or(""))?);
        Ok(out)
    }

    pub fn game(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let (Some(w), Some(h)) = (self.width, self.height) {
            out.extend(["--width".into(), w.to_string(), "--height".into(), h.to_string()]);
        }
        if self.fullscreen == Some(true) {
            out.push("--fullscreen".into());
        }
        out
    }

    pub fn validate(&self) -> AppResult<()> {
        let bad = |m: &str| Err(AppError::Invalid(m.into()));
        let mem = |v: Option<u32>| v.is_none_or(|m| (256..=262_144).contains(&m));
        if !mem(self.min_memory_mb) || !mem(self.max_memory_mb) {
            return bad("Memory must be between 256 MB and 256 GB");
        }
        if let (Some(min), Some(max)) = (self.min_memory_mb, self.max_memory_mb)
            && min > max
        {
            return bad("Minimum memory can't be more than the maximum");
        }
        let side = |v: Option<u32>| v.is_none_or(|n| (1..=16_384).contains(&n));
        if !side(self.width) || !side(self.height) {
            return bad("Window sizes are 1–16384 pixels");
        }
        if self.jvm_args.as_deref().is_some_and(|a| a.len() > 4000) {
            return bad("JVM arguments are too long");
        }
        split_args(self.jvm_args.as_deref().unwrap_or(""))?;
        let valid_key = |k: &str| {
            k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        if self.env.len() > 64
            || self.env.iter().any(|(k, v)| !valid_key(k) || k.len() > 128 || v.len() > 4000)
        {
            return bad("Environment variable names are letters, numbers and _ (up to 64 of them)");
        }
        let long = |s: &Option<String>, n: usize| s.as_deref().is_some_and(|s| s.len() > n);
        if long(&self.pre_launch, 2000) || long(&self.post_exit, 2000) || long(&self.java_path, 1000) {
            return bad("That command or path is too long");
        }
        Ok(())
    }
}

/// The heap the JVM gets from these arguments: the last -Xmx wins. In MB.
pub fn heap_mb(jvm: &[String]) -> Option<u32> {
    let v = jvm.iter().rev().find_map(|a| a.strip_prefix("-Xmx"))?.to_ascii_lowercase();
    let (n, unit) = v.split_at(v.find(|c: char| !c.is_ascii_digit()).unwrap_or(v.len()));
    let n: u64 = n.parse().ok()?;
    let mb = match unit {
        "g" => n * 1024,
        "m" => n,
        "k" => n / 1024,
        "" => n / (1024 * 1024),
        _ => return None,
    };
    u32::try_from(mb).ok()
}

/// Splits a command line on spaces, keeping "double" or 'single' quoted parts together.
pub fn split_args(s: &str) -> AppResult<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            None => {
                cur.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err(AppError::Invalid("A quote in the JVM arguments isn't closed".into()));
    }
    if started {
        out.push(cur);
    }
    Ok(out)
}

/// The options an instance launches with: its own, over the global defaults.
pub fn effective(conn: &Connection, instance_id: i64) -> AppResult<LaunchOptions> {
    Ok(instances::options_of(conn, instance_id)?.over(&settings::load(conn)?.launch))
}

/// Runs a user's hook command in the instance folder through the system shell, passing each
/// output line to `line`. Returns the exit code.
pub fn run_hook(
    command: &str,
    dir: &Path,
    env: &BTreeMap<String, String>,
    mut line: impl FnMut(String, bool),
) -> AppResult<i32> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        c.arg("/C").raw_arg(command).creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    let mut child = cmd
        .current_dir(dir)
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AppError::Invalid(format!("Couldn't run \"{command}\": {e}")))?;
    let mut err = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_string(&mut out);
    }
    let status = child.wait()?;
    out.lines().for_each(|l| line(l.to_string(), false));
    reader.join().unwrap_or_default().lines().for_each(|l| line(l.to_string(), true));
    Ok(status.code().unwrap_or(-1))
}

#[tauri::command]
pub fn instance_options(db: State<Db>, instance_id: i64) -> AppResult<LaunchOptions> {
    instances::options_of(&db.0.lock().unwrap(), instance_id)
}

#[tauri::command]
pub fn save_instance_options(
    app: AppHandle,
    instance_id: i64,
    options: LaunchOptions,
) -> AppResult<LaunchOptions> {
    options.validate()?;
    db::with(&app, |c| instances::set_options(c, instance_id, &options))?;
    Ok(options)
}

/// The computer's total memory, for the memory slider.
#[tauri::command]
pub fn system_memory_mb() -> u64 {
    use sysinfo::{MemoryRefreshKind, RefreshKind, System};
    let sys = System::new_with_specifics(
        RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()),
    );
    sys.map_or(0, |s| s.total_memory() / (1024 * 1024))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_overrides_global_and_env_merges() {
        let global = LaunchOptions {
            max_memory_mb: Some(4096),
            jvm_args: Some("-XX:+UseG1GC".into()),
            env: BTreeMap::from([("A".into(), "1".into()), ("B".into(), "1".into())]),
            ..Default::default()
        };
        let inst = LaunchOptions {
            max_memory_mb: Some(6144),
            env: BTreeMap::from([("B".into(), "2".into())]),
            ..Default::default()
        };
        let o = inst.over(&global);
        assert_eq!(o.max_memory_mb, Some(6144));
        assert_eq!(o.jvm_args.as_deref(), Some("-XX:+UseG1GC"));
        assert_eq!(o.env, BTreeMap::from([("A".into(), "1".into()), ("B".into(), "2".into())]));
        assert_eq!(o.jvm().unwrap(), ["-Xms512M", "-Xmx6144M", "-XX:+UseG1GC"]);
        // Defaults when nothing is set; a minimum above the maximum is capped.
        assert_eq!(LaunchOptions::default().jvm().unwrap(), ["-Xms512M", "-Xmx2048M"]);
        let small =
            LaunchOptions { min_memory_mb: Some(1024), max_memory_mb: Some(768), ..Default::default() };
        assert_eq!(small.jvm().unwrap()[0], "-Xms768M");
    }

    #[test]
    fn heap_from_args() {
        let args = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(heap_mb(&args("-Xms512M -Xmx2048M -Xmx4G")), Some(4096));
        assert_eq!(heap_mb(&args("-Xmx32m")), Some(32));
        assert_eq!(heap_mb(&args("-Dx=1")), None);
    }

    #[test]
    fn args_split_with_quotes() {
        assert_eq!(
            split_args(r#" -Da=1  "-Db=two words" -Dc='x y' "" "#).unwrap(),
            ["-Da=1", "-Db=two words", "-Dc=x y", ""]
        );
        assert!(split_args("-Da=\"open").is_err());
        assert!(split_args("").unwrap().is_empty());
    }

    #[test]
    fn window_args_and_validation() {
        let o = LaunchOptions {
            width: Some(1280),
            height: Some(720),
            fullscreen: Some(true),
            ..Default::default()
        };
        assert_eq!(o.game(), ["--width", "1280", "--height", "720", "--fullscreen"]);
        assert!(o.validate().is_ok());
        assert!(LaunchOptions { max_memory_mb: Some(100), ..Default::default() }.validate().is_err());
        let flipped =
            LaunchOptions { min_memory_mb: Some(4096), max_memory_mb: Some(1024), ..Default::default() };
        assert!(flipped.validate().is_err());
        let env =
            LaunchOptions { env: BTreeMap::from([("BAD KEY".into(), "x".into())]), ..Default::default() };
        assert!(env.validate().is_err());
    }

    #[test]
    fn options_and_playtime_are_stored_per_instance() {
        let conn = crate::db::memory();
        let id = instances::create(&conn, Path::new("/nowhere/inst"), &Default::default()).unwrap();
        assert_eq!(instances::options_of(&conn, id).unwrap(), LaunchOptions::default());
        let o = LaunchOptions { max_memory_mb: Some(3072), ..Default::default() };
        instances::set_options(&conn, id, &o).unwrap();
        let mut s = settings::load(&conn).unwrap();
        s.launch.jvm_args = Some("-Dx=1".into());
        settings::save(&conn, &s).unwrap();
        let e = effective(&conn, id).unwrap();
        assert_eq!((e.max_memory_mb, e.jvm_args.as_deref()), (Some(3072), Some("-Dx=1")));
        instances::played(&conn, id, 0).unwrap();
        instances::played(&conn, id, 90).unwrap();
        instances::played(&conn, id, 30).unwrap();
        let (playtime, last): (i64, Option<i64>) = conn
            .query_row("SELECT playtime, last_played FROM instances WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(playtime, 120);
        assert!(last.is_some());
    }

    #[test]
    fn hooks_run_in_the_instance_folder_with_env() {
        let dir = std::env::temp_dir();
        let env = BTreeMap::from([("FLUXWB_HOOK_TEST".into(), "hello".into())]);
        let mut lines = Vec::new();
        #[cfg(windows)]
        let cmd = "echo %FLUXWB_HOOK_TEST% & exit 3";
        #[cfg(not(windows))]
        let cmd = "echo $FLUXWB_HOOK_TEST; exit 3";
        let code = run_hook(cmd, &dir, &env, |l, _| lines.push(l.trim().to_string())).unwrap();
        assert_eq!(code, 3);
        assert_eq!(lines, ["hello"]);
    }
}

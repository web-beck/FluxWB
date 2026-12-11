//! Crash helper: after the game exits abnormally, reads the new crash report and the end of
//! `latest.log`, names likely causes, and offers fixes that are safe to do in one click.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use regex::Regex;
use serde::Serialize;

const TAIL_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Fix {
    /// Install a Modrinth project (by slug) into the instance.
    InstallMod { slug: String },
    /// Raise the instance's maximum memory.
    SetMemory { mb: u32 },
    /// Clear the instance's own Java path, so it uses Mojang's Java for the version.
    AutoJava,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// missing, version, java, memory, jvm, mixin, suspect, native
    pub kind: &'static str,
    pub title: String,
    pub detail: String,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crash {
    pub summary: String,
    pub exit_code: Option<i32>,
    pub report: Option<PathBuf>,
    pub findings: Vec<Finding>,
}

pub struct Context {
    pub max_memory_mb: u32,
    /// The user's own JVM arguments set -Xmx, which the memory setting can't override.
    pub heap_in_args: bool,
    pub system_mb: u64,
    /// The instance sets its own Java path.
    pub instance_java: bool,
    /// Some Java path is set, by the instance or the global defaults.
    pub custom_java: bool,
}

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

// Fabric and Quilt: "Mod 'Sodium Extra' (sodium-extra) 0.5.1 requires version 0.5 or later of mod 'Sodium' (sodium), which is missing!"
static MISSING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"Mod '([^']+)' \(([^)]+)\)[^\n]*? requires [^\n]*? of (?:mod )?'([^']+)' \(([^)]+)\), which is missing",
    )
});
// Older Fabric: "... requires any version of fabric, which is missing!"
static MISSING_OLD: LazyLock<Regex> = LazyLock::new(|| {
    re(r"Mod '([^']+)' \(([^)]+)\)[^\n]*? requires any version of ([A-Za-z0-9_.\-]+), which is missing")
});
// Forge and NeoForge: "Mod ID: 'geckolib', Requested by: 'mowziesmobs'"
static MISSING_FORGE: LazyLock<Regex> = LazyLock::new(|| re(r"Mod ID: '([^']+)', Requested by: '([^']+)'"));
static WRONG_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"Mod '([^']+)' \(([^)]+)\)[^\n]*? requires (?:version )?([^\n]*?) of (?:mod )?'([^']+)' \(([^)]+)\), but only the wrong version is present: ([^!\n]+)",
    )
});
static CLASS_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"class file version (\d+)\.\d+\)?, this version of the Java Runtime only recognizes class file versions up to (\d+)",
    )
});
static UNSUPPORTED_CLASS: LazyLock<Regex> =
    LazyLock::new(|| re(r"UnsupportedClassVersionError[^\n]*?class file version (\d+)"));
// Fabric: "Mod 'Sodium' (sodium) 0.6 requires version 21 or later of 'Java' (java), but only the wrong version is present: 17!"
static JAVA_DEP: LazyLock<Regex> =
    LazyLock::new(|| re(r"requires [^\n\d]*(\d+)[^\n]*? of (?:mod )?'Java' \(java\)"));
static MIXIN_MOD: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?:Mixin apply for mod ([A-Za-z0-9_\-]+) failed|[Mm]ixin[^\n]*? from mod ([A-Za-z0-9_\-]+))")
});
static SUSPECTS: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)^Suspected Mods?(?:\(s\))?:[ \t]*\n((?:[ \t]+\S[^\n]*\n?)+)"));
static SUSPECT_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s+(.+?) \(([^)]+)\)"));
static DESCRIPTION: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^Description: (.+)$"));
// A qualified exception at the end of a line: "Exception in thread "main" java.lang.OutOfMemoryError: Java heap space"
static EXCEPTION: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?m)((?:[A-Za-z_$][\w$]*\.)+[\w$]*(?:Exception|Error)\b(?::[^\n]*)?)$"));

const LOADERS: [(&str, &str); 4] = [
    ("fabricloader", "Fabric Loader"),
    ("quilt_loader", "Quilt Loader"),
    ("forge", "Forge"),
    ("neoforge", "NeoForge"),
];

/// Mod ids that aren't their Modrinth slug.
fn slug_for(id: &str) -> String {
    match id {
        "fabric" => "fabric-api".into(),
        "quilted_fabric_api" => "qsl".into(),
        _ => id.into(),
    }
}

fn java_finding(need: u32, have: Option<u32>, ctx: &Context) -> Finding {
    let have_text = have.map(|h| format!("Java {h}")).unwrap_or_else(|| "an older Java".into());
    let (detail, fix) = if ctx.instance_java {
        (
            format!("This instance uses its own Java ({have_text}). Switch it back to automatic Java."),
            Some(Fix::AutoJava),
        )
    } else if ctx.custom_java {
        (
            format!(
                "The Java in Settings → Game defaults is {have_text}. Point it at Java {need} or clear it."
            ),
            None,
        )
    } else {
        (
            format!(
                "A mod needs Java {need}, but this Minecraft version runs on {have_text}. Use a version of the mod made for this Minecraft, or set a Java {need} path in this instance's Settings."
            ),
            None,
        )
    };
    Finding { kind: "java", title: format!("Needs Java {need}"), detail, fix }
}

/// Likely causes in a crash report and log text, most certain first.
pub fn analyze(text: &str, ctx: &Context) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    let mut push = |f: Finding| {
        if !out.iter().any(|o| o.title == f.title) {
            out.push(f);
        }
    };

    let mut missing: Vec<(String, String, String)> = Vec::new(); // (requester, name, id)
    for c in MISSING.captures_iter(text) {
        missing.push((c[1].into(), c[3].into(), c[4].into()));
    }
    for c in MISSING_OLD.captures_iter(text) {
        missing.push((c[1].into(), c[3].into(), c[3].into()));
    }
    for c in MISSING_FORGE.captures_iter(text) {
        missing.push((c[2].into(), c[1].into(), c[1].into()));
    }
    for (requester, name, id) in missing {
        if id == "java" {
            continue; // reported by the Java check below
        }
        if id == "minecraft" {
            push(Finding {
                kind: "version",
                title: format!("{requester} is for a different Minecraft version"),
                detail: "Remove it or pick a version of it made for this Minecraft in the Library.".into(),
                fix: None,
            });
        } else if let Some((_, loader)) = LOADERS.iter().find(|(l, _)| *l == id) {
            push(Finding {
                kind: "version",
                title: format!("{requester} needs a different {loader}"),
                detail: format!(
                    "Change the {loader} version with Edit, or use another version of {requester}."
                ),
                fix: None,
            });
        } else {
            push(Finding {
                kind: "missing",
                title: format!("{name} is missing"),
                detail: format!("{requester} needs it."),
                fix: Some(Fix::InstallMod { slug: slug_for(&id) }),
            });
        }
    }

    for c in WRONG_VERSION.captures_iter(text) {
        let (requester, range, name, id, present) = (&c[1], &c[3], &c[4], &c[5], c[6].trim());
        if id == "java" {
            continue;
        }
        push(Finding {
            kind: "version",
            title: format!("{requester} needs {name} {range}"),
            detail: format!("This instance has {present}. Update or change one of them in the Library."),
            fix: None,
        });
    }

    let java_need = JAVA_DEP.captures(text).and_then(|c| c[1].parse::<u32>().ok());
    if let Some(c) = CLASS_VERSION.captures(text) {
        let (need, have) = (c[1].parse::<u32>().unwrap_or(0), c[2].parse::<u32>().unwrap_or(0));
        push(java_finding(need.saturating_sub(44), Some(have.saturating_sub(44)), ctx));
    } else if let Some(c) = UNSUPPORTED_CLASS.captures(text) {
        push(java_finding(c[1].parse::<u32>().unwrap_or(0).saturating_sub(44), None, ctx));
    } else if let Some(need) = java_need {
        push(java_finding(need, None, ctx));
    }

    if text.contains("java.lang.OutOfMemoryError") {
        let cap = if ctx.system_mb > 0 { (ctx.system_mb * 6 / 10 / 256 * 256) as u32 } else { u32::MAX };
        let suggest = (ctx.max_memory_mb + 2048).min(cap);
        let fix =
            (suggest > ctx.max_memory_mb && !ctx.heap_in_args).then_some(Fix::SetMemory { mb: suggest });
        push(Finding {
            kind: "memory",
            title: "Ran out of memory".into(),
            detail: match fix {
                None if ctx.heap_in_args => format!(
                    "The JVM arguments give the game {} MB with -Xmx, and that wins over the memory setting. Remove -Xmx from them in this instance's Settings.",
                    ctx.max_memory_mb
                ),
                Some(_) => format!("The game had {} MB. Give it {suggest} MB.", ctx.max_memory_mb),
                None => format!(
                    "The game had {} MB, which is already most of this computer's memory. Try fewer mods.",
                    ctx.max_memory_mb
                ),
            },
            fix,
        });
    }

    if let Some(i) = text
        .find("Error occurred during initialization of VM")
        .or_else(|| text.find("Could not create the Java Virtual Machine"))
    {
        let reason = text[i..].lines().nth(1).map(str::trim).filter(|l| !l.is_empty()).unwrap_or("");
        push(Finding {
            kind: "jvm",
            title: "Java couldn't start with these settings".into(),
            detail: format!("{reason} Check the memory and JVM arguments in this instance's Settings.")
                .trim()
                .into(),
            fix: None,
        });
    }

    let mut mixin_mods: Vec<String> = Vec::new();
    for c in MIXIN_MOD.captures_iter(text) {
        let id = c.get(1).or(c.get(2)).map(|m| m.as_str().to_string()).unwrap_or_default();
        if !id.is_empty() && !mixin_mods.contains(&id) {
            mixin_mods.push(id);
        }
    }
    if !mixin_mods.is_empty() {
        push(Finding {
            kind: "mixin",
            title: "A mod failed to patch the game (mixin)".into(),
            detail: format!(
                "Mods involved: {}. One may need an update, or two of them can't be used together.",
                mixin_mods.join(", ")
            ),
            fix: None,
        });
    }

    if let Some(block) = SUSPECTS.captures(text) {
        let names: Vec<String> =
            block[1].lines().filter_map(|l| SUSPECT_LINE.captures(l).map(|c| c[1].to_string())).collect();
        if !names.is_empty() {
            push(Finding {
                kind: "suspect",
                title: format!("The crash report points at {}", names.join(", ")),
                detail: "Try updating or removing it in the Library.".into(),
                fix: None,
            });
        }
    }
    out
}

/// A one-line summary: the crash report's description, or the last exception in the log.
pub fn summary(text: &str, exit_code: Option<i32>) -> String {
    if let Some(c) = DESCRIPTION.captures(text) {
        return c[1].trim().to_string();
    }
    if let Some(c) = EXCEPTION.captures_iter(text).last() {
        return c[1].trim().chars().take(300).collect();
    }
    match exit_code {
        Some(code) => format!("The game closed with exit code {code}."),
        None => "The game was stopped by the system.".into(),
    }
}

/// The newest file in `dir` whose name passes `want`, written since `since`.
fn newest(dir: &Path, since: SystemTime, want: impl Fn(&str) -> bool) -> Option<PathBuf> {
    let since = since.checked_sub(Duration::from_secs(2)).unwrap_or(since);
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| want(&e.file_name().to_string_lossy()))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(t, _)| *t >= since)
        .max_by_key(|(t, _)| *t)
        .map(|(_, p)| p)
}

fn tail(path: &Path) -> String {
    let Ok(mut f) = fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)));
    let mut bytes = Vec::new();
    let _ = f.take(TAIL_BYTES).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What went wrong in the session that started at `since`, or None if the game closed normally.
/// `output` is the end of what the game printed this session.
pub fn collect(
    game_dir: &Path,
    since: SystemTime,
    exit_code: Option<i32>,
    output: &str,
    ctx: &Context,
) -> Option<Crash> {
    let report = newest(&game_dir.join("crash-reports"), since, |n| n.ends_with(".txt"));
    let native = newest(game_dir, since, |n| n.starts_with("hs_err_pid") && n.ends_with(".log"));
    if exit_code == Some(0) && report.is_none() && native.is_none() {
        return None;
    }
    let mut text = report.as_deref().map(tail).unwrap_or_default();
    let log = game_dir.join("logs").join("latest.log");
    if newest(&game_dir.join("logs"), since, |n| n == "latest.log").is_some() {
        text.push('\n');
        text.push_str(&tail(&log));
    }
    // What the game printed covers failures before its log starts (e.g. Java refusing to start).
    text.push('\n');
    text.push_str(output);
    let mut findings = analyze(&text, ctx);
    if native.is_some() {
        findings.push(Finding {
            kind: "native",
            title: "Java itself crashed".into(),
            detail: "This is often a graphics driver problem. Updating the driver usually helps.".into(),
            fix: None,
        });
    }
    Some(Crash { summary: summary(&text, exit_code), exit_code, report: report.or(native), findings })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTX: Context = Context {
        max_memory_mb: 2048,
        heap_in_args: false,
        system_mb: 16384,
        instance_java: false,
        custom_java: false,
    };

    #[test]
    fn fabric_missing_dependency_and_wrong_versions() {
        let log = "\
[main/ERROR]: Incompatible mods found!
 - Mod 'Sodium Extra' (sodium-extra) 0.5.1+mc1.20.1 requires version 0.5.0 or later of mod 'Sodium' (sodium), which is missing!
 - Mod 'Iris' (iris) 1.6.4 requires any version of fabric, which is missing!
 - Mod 'Lithium' (lithium) 0.11.2 requires version 1.20.1 of 'Minecraft' (minecraft), but only the wrong version is present: 1.19.4!
 - Mod 'Old Mod' (oldmod) 1.0 requires any version of mod 'Minecraft' (minecraft), which is missing!
";
        let f = analyze(log, &CTX);
        assert_eq!(f[0].title, "Sodium is missing");
        assert_eq!(f[0].fix, Some(Fix::InstallMod { slug: "sodium".into() }));
        assert_eq!(f[1].kind, "version");
        assert_eq!(f[1].title, "Old Mod is for a different Minecraft version");
        let fabric = f.iter().find(|x| x.title == "fabric is missing").unwrap();
        assert_eq!(fabric.fix, Some(Fix::InstallMod { slug: "fabric-api".into() }));
        let wrong = f.iter().find(|x| x.title.starts_with("Lithium needs")).unwrap();
        assert_eq!(wrong.title, "Lithium needs Minecraft 1.20.1");
        assert!(wrong.detail.contains("1.19.4"));
    }

    #[test]
    fn forge_missing_dependency() {
        let log = "Missing or unsupported mandatory dependencies:\n\tMod ID: 'geckolib', Requested by: 'mowziesmobs', Expected range: '[4.2,)', Actual version: '[MISSING]'";
        let f = analyze(log, &CTX);
        assert_eq!(f[0].title, "geckolib is missing");
        assert_eq!(f[0].detail, "mowziesmobs needs it.");
    }

    #[test]
    fn java_version_memory_and_mixins() {
        let log = "java.lang.UnsupportedClassVersionError: me/x/Mod has been compiled by a more recent version of the Java Runtime (class file version 65.0), this version of the Java Runtime only recognizes class file versions up to 61.0";
        let f = analyze(log, &CTX);
        assert_eq!(f[0].title, "Needs Java 21");
        assert!(f[0].detail.contains("Java 17") && f[0].fix.is_none());
        let own = Context { instance_java: true, custom_java: true, ..CTX };
        assert_eq!(analyze(log, &own)[0].fix, Some(Fix::AutoJava));

        let dep = "Mod 'Sodium' (sodium) 0.6.0 requires version 21 or later of 'Java' (java), but only the wrong version is present: 17!";
        assert_eq!(analyze(dep, &CTX)[0].title, "Needs Java 21");

        let oom = analyze(
            "Exception in thread \"Render thread\" java.lang.OutOfMemoryError: Java heap space",
            &CTX,
        );
        assert_eq!(oom[0].fix, Some(Fix::SetMemory { mb: 4096 }));
        let pinned = Context { heap_in_args: true, max_memory_mb: 32, ..CTX };
        let f = analyze("java.lang.OutOfMemoryError", &pinned);
        assert!(f[0].fix.is_none() && f[0].detail.contains("32 MB"));
        let full = Context { max_memory_mb: 9000, system_mb: 12000, ..CTX };
        assert_eq!(analyze("java.lang.OutOfMemoryError", &full)[0].fix, None);

        let vm = analyze(
            "Error occurred during initialization of VM\nInitial heap size set to a larger value than the maximum heap size",
            &CTX,
        );
        assert_eq!(vm[0].kind, "jvm");
        assert!(vm[0].detail.starts_with("Initial heap size"));

        let mixin = "org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError: An unexpected critical error was encountered\nCaused by: org.spongepowered.asm.mixin.throwables.MixinApplyError: Mixin [sodium.mixins.json:core.MixinWindow] from phase [DEFAULT] in config [sodium.mixins.json] FAILED during APPLY\nMixin apply for mod sodium failed sodium.mixins.json:core.MixinWindow\nMixin [optifabric.mixins.json:X] from mod optifabric";
        let f = analyze(mixin, &CTX);
        assert_eq!(f[0].kind, "mixin");
        assert!(f[0].detail.contains("sodium, optifabric"), "{}", f[0].detail);
    }

    #[test]
    fn crash_report_description_and_suspects() {
        let report = "---- Minecraft Crash Report ----\n// Oops.\n\nTime: 2026-12-11\nDescription: Rendering overlay\n\njava.lang.NullPointerException: boom\n\nA detailed walkthrough of the error\n-- Head --\nSuspected Mods: \n\tSodium (sodium), Version: 0.5.3\n\t\tIssue tracker URL: https://x\n\tIndium (indium), Version: 1.0\n\nStacktrace:\n";
        assert_eq!(summary(report, Some(-1)), "Rendering overlay");
        let f = analyze(report, &CTX);
        assert_eq!(f[0].title, "The crash report points at Sodium, Indium");
        assert_eq!(summary("", Some(1)), "The game closed with exit code 1.");
        assert_eq!(
            summary(
                "Exception in thread \"main\" java.lang.OutOfMemoryError: Java heap space\n\tat x.Y.z(Y.java:1)\n",
                Some(1)
            ),
            "java.lang.OutOfMemoryError: Java heap space"
        );
        assert_eq!(
            summary("x\njava.lang.IllegalStateException: Bad thing\n", Some(1)),
            "java.lang.IllegalStateException: Bad thing"
        );
    }

    #[test]
    fn collect_reads_only_this_sessions_files() {
        let dir = std::env::temp_dir().join(format!("fluxwb-crash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("crash-reports")).unwrap();
        fs::create_dir_all(dir.join("logs")).unwrap();
        let since = SystemTime::now();
        assert!(collect(&dir, since, Some(0), "", &CTX).is_none(), "a clean exit is no crash");
        // Before any log is written, the printed output is read.
        let early = collect(&dir, since, Some(1), "Error: java.lang.OutOfMemoryError: Java heap space", &CTX)
            .unwrap();
        assert_eq!(early.findings[0].kind, "memory");
        fs::write(dir.join("logs/latest.log"), "java.lang.OutOfMemoryError: Java heap space\n").unwrap();
        let c = collect(&dir, since, Some(-1), "", &CTX).unwrap();
        assert_eq!(c.findings[0].kind, "memory");
        assert!(c.report.is_none());
        fs::write(dir.join("crash-reports/crash-1.txt"), "Description: Ticking entity\n").unwrap();
        let c = collect(&dir, since, Some(-1), "", &CTX).unwrap();
        assert_eq!(c.summary, "Ticking entity");
        assert!(c.report.unwrap().ends_with("crash-1.txt"));
        let _ = fs::remove_dir_all(&dir);
    }
}

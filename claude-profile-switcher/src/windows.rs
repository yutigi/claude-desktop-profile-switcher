use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::{RunState, profile_dir};

const PKG_FAMILY: &str = "Claude_pzs8sxrjxfjjc";
const PUBLISHER_ID: &str = "pzs8sxrjxfjjc";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) fn profiles_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Claude-Profiles")
}

fn norm(p: &str) -> String {
    p.trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .replace('/', "\\")
        .to_lowercase()
}

fn hidden_powershell(script: &str) -> std::io::Result<std::process::Output> {
    // Force UTF-8 output so non-ASCII paths (e.g. a Thai Desktop folder) decode correctly.
    let script = format!("[Console]::OutputEncoding=[Text.Encoding]::UTF8;{script}");
    Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

/// Locate the installed Claude Desktop executable (MSIX package, versioned folder).
fn find_claude_exe() -> Option<PathBuf> {
    let parse_ver = |name: &str| -> Option<Vec<u64>> {
        name.split('_')
            .nth(1)
            .map(|v| v.split('.').filter_map(|x| x.parse().ok()).collect())
    };
    if let Ok(rd) = std::fs::read_dir(r"C:\Program Files\WindowsApps") {
        let suffix = format!("_x64__{PUBLISHER_ID}");
        let mut best: Option<(Vec<u64>, PathBuf)> = None;
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !(n.starts_with("Claude_") && n.ends_with(&suffix)) {
                continue;
            }
            let exe = e.path().join("app").join("claude.exe");
            if let (Some(v), true) = (parse_ver(&n), exe.exists()) {
                if best.as_ref().is_none_or(|(bv, _)| v > *bv) {
                    best = Some((v, exe));
                }
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
    }
    // Fallback: ask Windows where the package lives.
    let out = hidden_powershell("(Get-AppxPackage -Name Claude).InstallLocation").ok()?;
    let loc = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    let exe = Path::new(&loc).join("app").join("claude.exe");
    exe.exists().then_some(exe)
}

pub(super) fn launch(profile: Option<&str>) -> Result<(), String> {
    match profile {
        None => Command::new("explorer.exe")
            .arg(format!("shell:AppsFolder\\{PKG_FAMILY}!Claude"))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not start Claude Desktop: {e}")),
        Some(name) => {
            let exe = find_claude_exe().ok_or("Claude Desktop installation not found")?;
            let dir = profile_dir(name);
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
            Command::new(exe)
                .arg(format!("--user-data-dir={}", dir.display()))
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("Could not start Claude Desktop: {e}"))
        }
    }
}

/// Which profile a process belongs to: None = not Claude Desktop,
/// Some(None) = default profile, Some(Some(name)) = named profile.
fn classify(proc_: &sysinfo::Process, root: &str) -> Option<Option<String>> {
    let cmd: Vec<String> = proc_
        .cmd()
        .iter()
        .map(|s| s.to_string_lossy().to_string())
        .collect();
    let exe = proc_
        .exe()
        .map(|p| p.to_string_lossy().to_string())
        .or_else(|| cmd.first().cloned())
        .unwrap_or_default()
        .to_lowercase();
    // Only the MSIX Claude Desktop; the Claude Code CLI is also named claude.exe.
    if !exe.contains("windowsapps") || !exe.contains(PUBLISHER_ID) {
        return None;
    }
    let udd = cmd
        .iter()
        .find_map(|a| a.strip_prefix("--user-data-dir="))
        .map(norm);
    match udd {
        Some(d) if d.starts_with(&format!("{root}\\")) => {
            let rest = &d[root.len() + 1..];
            Some(Some(rest.split('\\').next().unwrap_or(rest).to_string()))
        }
        _ => Some(None),
    }
}

pub(super) fn scan(sys: &mut System) -> RunState {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet),
    );
    let root = norm(&profiles_root().to_string_lossy());
    let mut st = RunState::default();
    for (pid, p) in sys.processes() {
        if !p
            .name()
            .to_string_lossy()
            .eq_ignore_ascii_case("claude.exe")
        {
            continue;
        }
        if let Some(name) = classify(p, &root) {
            st.record(*pid, name.as_deref());
        }
    }
    st
}

pub(super) fn create_shortcut(profile: Option<&str>) -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let out =
        hidden_powershell("[Environment]::GetFolderPath('Desktop')").map_err(|e| e.to_string())?;
    let desktop = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let label = profile.unwrap_or("Default");
    let lnk = Path::new(&desktop).join(format!("Claude ({label}).lnk"));
    let args = match profile {
        Some(n) => format!("--launch \"{n}\""),
        None => "--launch".into(),
    };
    let icon = find_claude_exe().unwrap_or_else(|| me.clone());
    let q = |s: &str| s.replace('\'', "''");
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='{}';$s.IconLocation='{},0';$s.Description='Claude Desktop - {}';$s.Save()",
        q(&lnk.display().to_string()),
        q(&me.display().to_string()),
        q(&args),
        q(&icon.display().to_string()),
        q(label)
    );
    let out = hidden_powershell(&script).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(lnk)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub(super) fn profile_key(name: &str) -> String {
    name.to_lowercase()
}

pub(super) fn same_profile(first: &str, second: &str) -> bool {
    first.eq_ignore_ascii_case(second)
}

pub(super) fn open_folder(path: &Path) -> std::io::Result<()> {
    Command::new("explorer.exe").arg(path).spawn()?;
    Ok(())
}

pub(super) fn fallback_fonts() -> (PathBuf, &'static [&'static str]) {
    let dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    let fonts = &[
        "LeelawUI.ttf",
        "msyh.ttc",
        "YuGothM.ttc",
        "malgun.ttf",
        "Nirmala.ttc",
        "seguisym.ttf",
        "seguiemj.ttf",
    ];
    (dir, fonts)
}

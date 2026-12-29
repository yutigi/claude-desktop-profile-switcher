use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_foundation::NSString;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::{RunState, profile_dir, valid_name};

const BUNDLE_ID: &str = "com.anthropic.claudefordesktop";
const USER_DATA_ARG: &str = "--user-data-dir=";

fn home() -> PathBuf {
    std::env::home_dir().expect("Could not determine the user's home directory")
}

pub(super) fn profiles_root() -> PathBuf {
    home().join("Library/Application Support/Claude-Profiles")
}

pub(super) fn profile_key(name: &str) -> String {
    name.to_owned()
}

pub(super) fn same_profile(first: &str, second: &str) -> bool {
    profile_dir(first)
        .canonicalize()
        .ok()
        .zip(profile_dir(second).canonicalize().ok())
        .is_some_and(|(first, second)| first == second)
}

// The outer Option distinguishes an unmanaged process from the default profile.
fn classify(cmd: &[OsString], root: &Path) -> Option<Option<String>> {
    cmd.first()?;
    if cmd.iter().skip(1).any(|arg| arg == "--user-data-dir") {
        return None;
    }
    let path = cmd.iter().skip(1).find_map(|arg| {
        arg.as_bytes()
            .strip_prefix(USER_DATA_ARG.as_bytes())
            .map(OsStr::from_bytes)
    });
    let Some(path) = path else {
        return Some(None);
    };
    let relative = Path::new(path).strip_prefix(root).ok()?;
    let name = relative.file_name()?;
    (Path::new(name) == relative).then_some(Some(name.to_str()?.to_owned()))
}

pub(super) fn scan(sys: &mut System) -> RunState {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(
        BUNDLE_ID,
    ));
    let pids: Vec<Pid> = apps
        .iter()
        .filter_map(|app| usize::try_from(app.processIdentifier()).ok())
        .map(Pid::from)
        .collect();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet),
    );

    let root = profiles_root();
    let root = root.canonicalize().unwrap_or(root);
    let mut state = RunState::default();
    for pid in pids {
        if let Some(profile) = sys.process(pid).and_then(|p| classify(p.cmd(), &root)) {
            state.record(pid, profile.as_deref());
        }
    }
    state
}

pub(super) fn launch(profile: Option<&str>) -> Result<(), String> {
    let dir = profile
        .map(|name| {
            valid_name(name)?;
            let dir = profile_dir(name);
            fs::create_dir_all(&dir)
                .and_then(|()| dir.canonicalize())
                .map_err(|e| format!("Could not prepare {}: {e}", dir.display()))
        })
        .transpose()?;
    let name = dir
        .as_deref()
        .and_then(Path::file_name)
        .and_then(OsStr::to_str);
    let state = scan(&mut System::new());
    if let Some(app) = state
        .pids(name)
        .iter()
        .filter_map(|pid| {
            NSRunningApplication::runningApplicationWithProcessIdentifier(pid.as_u32() as i32)
        })
        .find(|app| !app.isTerminated())
    {
        return if app.activateWithOptions(NSApplicationActivationOptions::empty()) {
            Ok(())
        } else {
            Err("Could not focus Claude Desktop".into())
        };
    }

    // Always request a new instance when this profile is stopped, since a
    // different profile can already be running under the same bundle ID.
    let mut command = Command::new("/usr/bin/open");
    command.args(["-n", "-b", BUNDLE_ID]);
    if let Some(dir) = dir {
        let mut arg = OsString::from(USER_DATA_ARG);
        arg.push(dir);
        command.arg("--args").arg(arg);
    }
    let output = command
        .output()
        .map_err(|e| format!("Could not start Claude Desktop: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Could not start Claude Desktop: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

pub(super) fn open_folder(path: &Path) -> io::Result<()> {
    let status = Command::new("/usr/bin/open").arg(path).status()?;
    if !status.success() {
        return Err(io::Error::other(format!("open exited with {status}")));
    }
    Ok(())
}

pub(super) fn create_shortcut(profile: Option<&str>) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe
        .to_str()
        .ok_or("The switcher's path must be valid UTF-8")?;
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    // Keep the default shortcut distinct from a named profile called Default.
    let file = match profile {
        Some(name) => format!("Claude ({name}).command"),
        None => "Claude.command".into(),
    };
    let path = home().join("Desktop").join(file);
    let mut script = format!("#!/bin/sh\nexec {} --launch", quote(exe));
    if let Some(name) = profile {
        script.push(' ');
        script.push_str(&quote(name));
    }
    script.push('\n');
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(&path)
        .and_then(|mut file| file.write_all(script.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub(super) fn fallback_fonts() -> (PathBuf, &'static [&'static str]) {
    let fonts = &[
        "ThonburiUI.ttc",
        "AppleSDGothicNeo.ttc",
        "ヒラギノ角ゴシック W3.ttc",
        "Hiragino Sans GB.ttc",
        "Supplemental/Arial Unicode.ttf",
        "Apple Symbols.ttf",
    ];
    (PathBuf::from("/System/Library/Fonts"), fonts)
}

#[cfg(test)]
mod tests {
    use super::classify;
    use std::path::Path;

    #[test]
    fn distinguishes_default_named_and_unmanaged_invocations() {
        let root = Path::new("/Users/example/Library/Application Support/Claude-Profiles");
        let exe = "/Applications/Claude.app/Contents/MacOS/Claude";
        assert_eq!(classify(&[], root), None);
        assert_eq!(classify(&[exe.into()], root), Some(None));
        let name = "งาน & work";
        let arg = format!("--user-data-dir={}", root.join(name).display());
        assert_eq!(
            classify(&[exe.into(), arg.into()], root),
            Some(Some(name.into()))
        );
        let arg =
            "--user-data-dir=/Users/example/Library/Application Support/Claude-Profiles-Other/work";
        assert_eq!(classify(&[exe.into(), arg.into()], root), None);
        assert_eq!(
            classify(&[exe.into(), "--user-data-dir".into()], root),
            None
        );
    }
}

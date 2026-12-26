//! Keeps STFU up to date: finds new versions, swaps the .exe and starts the new one.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};

use crate::autostart::QUIET_ARGUMENT;
use crate::state::Shared;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// Tells the new version that it's taking over from the old one, which may still be closing.
pub const TAKE_OVER_ARGUMENT: &str = "--take-over";
pub const PAUSED_ARGUMENT: &str = "--paused";

/// A small file published with every release. GitHub's own list of releases would do, but it
/// turns people away when their internet address is shared with too many others.
const LATEST: &str =
    "https://github.com/SoraPlays1/stfu-downloads/releases/latest/download/latest.json";
const LARGEST_BYTES: u64 = 100 * 1024 * 1024;

/// Leaves the PC alone while it's still starting up.
const FIRST_CHECK: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY_AFTER: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpdateStatus {
    #[default]
    NotChecked,
    Checking,
    Downloading(String),
    /// The .exe is the new version now, but the old one is still running.
    Installed(String),
    Restarting,
    UpToDate,
    Failed(String),
}

type Version = (u64, u64, u64);

/// What `latest.json` says. `release.ps1` writes it.
#[derive(Debug, Deserialize)]
struct Release {
    version: String,
    url: String,
    size: u64,
    /// The .exe's fingerprint.
    sha256: String,
}

/// Looks for updates from now on. Anything sent to the result makes it look at once.
/// `source` replaces the usual address while testing.
pub fn start(shared: Shared, source: Option<String>, just_updated: bool) -> Sender<()> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || run(&shared, source.as_deref(), just_updated, &receiver));
    sender
}

fn run(shared: &Shared, source: Option<&str>, just_updated: bool, receiver: &Receiver<()>) {
    if let Ok(exe) = std::env::current_exe() {
        // Left over from the last update. The old version can't go until it has closed.
        let _ = fs::remove_file(beside(&exe, "new"));
        let _ = patiently(|| match fs::remove_file(beside(&exe, "old")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        });
    }
    // If a release ever holds the wrong version, this stops it installing over and over.
    let mut wait = if just_updated {
        CHECK_EVERY
    } else {
        FIRST_CHECK
    };
    loop {
        let asked = match receiver.recv_timeout(wait) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        wait = CHECK_EVERY;
        if !asked && !shared.lock().settings.update_automatically {
            continue;
        }
        shared.lock().update = UpdateStatus::Checking;
        let result = install_latest(source, |version| {
            shared.lock().update = UpdateStatus::Downloading(version.to_owned());
        });
        // Clicks while it was busy have been answered by this check.
        while receiver.try_recv().is_ok() {}
        let status = match result {
            Ok(Some(version)) => UpdateStatus::Installed(version),
            Ok(None) => UpdateStatus::UpToDate,
            Err(problem) => {
                wait = RETRY_AFTER;
                UpdateStatus::Failed(problem)
            }
        };
        let installed = matches!(status, UpdateStatus::Installed(_));
        shared.lock().update = status;
        if installed {
            return; // The main thread restarts STFU when it won't be in the way.
        }
    }
}

/// Returns the version that was put in place, if there was a newer one.
fn install_latest(
    source: Option<&str>,
    downloading: impl Fn(&str),
) -> Result<Option<String>, String> {
    let agent = agent(source.is_none());
    let offline = |e: ureq::Error| format!("Couldn't reach the download page. {e}");
    let answer = agent
        .get(source.unwrap_or(LATEST))
        .call()
        .map_err(offline)?
        .body_mut()
        .read_to_string()
        .map_err(offline)?;
    let Some(release) = newer(&answer, CURRENT)? else {
        return Ok(None);
    };
    downloading(&release.version);

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = beside(&exe, "new");
    let result = download(&agent, &release, &new).and_then(|()| swap(&exe));
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    result.map(|()| Some(release.version))
}

fn agent(https_only: bool) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .https_only(https_only)
        .user_agent(format!("STFU/{CURRENT}"))
        .timeout_resolve(Some(Duration::from_secs(20)))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(15 * 60)))
        .build()
        .into()
}

/// Reads `latest.json`. `None` if it isn't newer than `current`.
fn newer(answer: &str, current: &str) -> Result<Option<Release>, String> {
    const UNCLEAR: &str = "The download page gave an answer STFU doesn't understand.";
    let release: Release = serde_json::from_str(answer).map_err(|_| UNCLEAR)?;
    let latest = version(&release.version).ok_or(UNCLEAR)?;
    let is_newer = version(current).is_none_or(|current| latest > current);
    Ok(is_newer.then_some(release))
}

fn version(text: &str) -> Option<Version> {
    let mut numbers = text.split('.').map(|number| number.parse().ok());
    let version = (numbers.next()??, numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(version)
}

/// Saves the file, and fails unless it's exactly the one that was published.
fn download(agent: &Agent, release: &Release, to: &Path) -> Result<(), String> {
    if release.size > LARGEST_BYTES {
        return Err("The download is far too big, so it wasn't installed.".into());
    }
    let mut file = File::create(to).map_err(|e| {
        format!("STFU can't save files in its own folder. Move STFU.exe to another one. {e}")
    })?;
    let response = agent.get(&release.url).call();
    let mut response = response.map_err(|e| format!("The download failed. {e}"))?;
    let body = response.body_mut().with_config().limit(release.size);
    let actual = copy(&mut body.reader(), &mut file)
        .and_then(|digest| file.sync_all().map(|()| digest))
        .map_err(|e| format!("The download failed. {e}"))?;
    if !actual.eq_ignore_ascii_case(&release.sha256) {
        return Err("The download was damaged, so it wasn't installed.".into());
    }
    Ok(())
}

/// Copies everything and returns its SHA-256 fingerprint.
fn copy(from: &mut impl Read, to: &mut impl Write) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match from.read(&mut buffer)? {
            0 => break,
            n => {
                hash.update(&buffer[..n]);
                to.write_all(&buffer[..n])?;
            }
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Puts the new .exe in place of the current one. Windows lets a running .exe be renamed,
/// but not deleted or written to.
fn swap(exe: &Path) -> Result<(), String> {
    let old = beside(exe, "old");
    let problem = |e: io::Error| format!("STFU couldn't replace itself. {e}");
    patiently(|| fs::rename(exe, &old)).map_err(problem)?;
    patiently(|| fs::rename(beside(exe, "new"), exe)).map_err(|e| {
        let _ = fs::rename(&old, exe);
        problem(e)
    })
}

/// Undoes `swap`.
fn swap_back(exe: &Path) {
    // Replaces the new version.
    let _ = patiently(|| fs::rename(beside(exe, "old"), exe));
}

/// Starts the version that was just put in place, or goes back to this one if it won't run.
pub fn start_new_version(quiet: bool, paused: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let arguments = arguments(std::env::args_os().skip(1), quiet, paused);
    unsafe {
        // Otherwise Windows can show an error box of its own, and wait there.
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
    }
    match Command::new(&exe).args(arguments).spawn() {
        Ok(_) => Ok(()),
        Err(e) => {
            swap_back(&exe);
            Err(format!("The new version wouldn't start. {e}"))
        }
    }
}

/// What this copy was started with, adjusted for the new one.
fn arguments(current: impl Iterator<Item = OsString>, quiet: bool, paused: bool) -> Vec<OsString> {
    const REPLACED: [&str; 3] = [QUIET_ARGUMENT, PAUSED_ARGUMENT, TAKE_OVER_ARGUMENT];
    current
        .filter(|argument| !REPLACED.iter().any(|replaced| argument == replaced))
        .chain([TAKE_OVER_ARGUMENT.into()])
        .chain(quiet.then(|| QUIET_ARGUMENT.into()))
        .chain(paused.then(|| PAUSED_ARGUMENT.into()))
        .collect()
}

fn beside(exe: &Path, ending: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(ending);
    exe.with_file_name(name)
}

/// Virus scanners hold on to new programs for a moment.
fn patiently(mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..50 {
        match action() {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
    action()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(version: &str) -> String {
        format!(
            r#"{{"version": "{version}", "url": "https://example.com/STFU.exe",
                "size": 5, "sha256": "ab"}}"#
        )
    }

    #[test]
    fn only_newer_versions_are_installed() {
        let is_newer = |version: &str| newer(&answer(version), "0.9.1").unwrap().is_some();
        for version in ["0.9.2", "0.10.0", "1.0.0"] {
            assert!(is_newer(version), "{version}");
        }
        for version in ["0.9.1", "0.9.0", "0.8.7"] {
            assert!(!is_newer(version), "{version}");
        }
    }

    #[test]
    fn unclear_answers_are_refused() {
        let unclear = ["latest", "1.2", "1.2.3.4", "1.2.x", "v1.2.3"].map(answer);
        for text in ["", "<html>", "{}", r#"{"version": "9.0.0"}"#]
            .into_iter()
            .chain(unclear.iter().map(String::as_str))
        {
            assert!(newer(text, "0.1.0").is_err(), "{text}");
        }
    }

    #[test]
    fn this_version_can_be_compared() {
        assert!(version(CURRENT).is_some());
    }

    #[test]
    fn copies_are_fingerprinted() {
        let mut to = Vec::new();
        let digest = copy(&mut &b"abc"[..], &mut to).unwrap();
        assert_eq!(to, b"abc");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn swapping_can_be_undone() {
        let folder = std::env::temp_dir().join(format!("stfu-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let exe = folder.join("My STFU.exe");
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        fs::write(&exe, "one").unwrap();
        fs::write(beside(&exe, "old"), "left over").unwrap();
        fs::write(folder.join("My STFU.exe.new"), "two").unwrap();

        swap(&exe).unwrap();
        assert_eq!(
            (read(&exe), read(&beside(&exe, "old"))),
            ("two".into(), "one".into())
        );
        swap_back(&exe);
        assert_eq!(read(&exe), "one");
        assert!(!beside(&exe, "old").exists());

        // Without a new file, the current one stays where it was.
        assert!(swap(&exe).is_err());
        assert_eq!(read(&exe), "one");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_new_version_starts_the_same_way() {
        let given = |list: &[&str]| -> Vec<OsString> { list.iter().map(Into::into).collect() };
        let current = given(&["--quiet", "--settings-file", "a b.json", "--take-over"]);
        assert_eq!(
            arguments(current.clone().into_iter(), false, true),
            given(&["--settings-file", "a b.json", "--take-over", "--paused"])
        );
        assert_eq!(
            arguments(current.into_iter(), true, false),
            given(&["--settings-file", "a b.json", "--take-over", "--quiet"])
        );
    }
}

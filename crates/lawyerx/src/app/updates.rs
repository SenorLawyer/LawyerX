//! Updates (ShareX's GitHubUpdateManager, UpdateMessageWindow and DownloaderWindow): with
//! Automatically check for updates on, a check at start and every hour on the chosen channel;
//! Install dev build checks the development build at once. A found update is offered, and
//! Yes downloads it, checks it against the release's SHA-256 list, puts the new program in
//! place of this one and offers to restart.

use super::*;
use lx_core::update::{self, Channel, Current, Release};

/// What a check or an installation came back with.
#[derive(Debug)]
pub enum UpdateMsg {
    /// The hourly check is due.
    Tick,
    /// `manual`: asked for (Install dev build), so "up to date" and errors are said too.
    Found { release: Box<Release>, manual: bool },
    UpToDate { manual: bool },
    Failed { error: String, manual: bool },
    Installed { version: String },
    InstallFailed(String),
}

#[derive(Default)]
pub(super) struct Updates {
    /// "No" to an offered update turns the automatic checks off until LawyerX restarts.
    declined: bool,
    busy: bool,
    offered: Option<Release>,
    ticking: bool,
    /// `lawyerx update`: install what is found and restart, without the questions.
    unattended: bool,
}

/// This build: its version, and the commit for a development build.
pub fn current() -> Current {
    let commit = option_env!("LAWYERX_COMMIT").filter(|c| c.len() == 40).map(str::to_string);
    Current { version: env!("CARGO_PKG_VERSION").into(), dev: option_env!("LAWYERX_DEV_BUILD").is_some(), commit }
}

/// The program's files are replaced while it runs: Windows lets a running program be renamed,
/// so each old file becomes `<name>.old` (removed at the next start) and the new one takes its
/// name. If anything fails, what was renamed goes back.
pub fn replace_files(dir: &std::path::Path, files: &[(&str, Vec<u8>)]) -> Result<(), String> {
    let mut moved: Vec<(std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    let undo = |moved: &[(std::path::PathBuf, std::path::PathBuf)]| {
        for (now, was) in moved.iter().rev() {
            let _ = std::fs::remove_file(was);
            let _ = std::fs::rename(now, was);
        }
    };
    for (name, data) in files {
        let target = dir.join(name);
        let old = dir.join(format!("{name}.old"));
        let _ = std::fs::remove_file(&old);
        if target.exists() {
            if let Err(e) = std::fs::rename(&target, &old) {
                undo(&moved);
                return Err(format!("{}: {e}", target.display()));
            }
            moved.push((old.clone(), target.clone()));
        }
        if let Err(e) = std::fs::write(&target, data) {
            undo(&moved);
            return Err(format!("{}: {e}", target.display()));
        }
    }
    Ok(())
}

/// The old files an update left beside the program.
pub fn remove_old_files() {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_path_buf())) {
        for name in ["lawyerx.exe.old", "lx.exe.old"] {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }
}

/// Checks a downloaded package against `SHA256SUMS.txt` and takes its programs out of it.
pub fn unpack(zip: &[u8], sums: &str, name: &str) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let expected = update::expected_hash(sums, name).ok_or_else(|| format!("{name} is not in SHA256SUMS.txt"))?;
    let mut digest = lx_platform::os::tools::digest(lx_core::hash::HashKind::Sha256).ok_or("SHA-256 is not available")?;
    digest.update(zip);
    let got = lx_core::hash::hex_upper(&digest.finish()).to_ascii_lowercase();
    if got != expected {
        return Err(format!("The download does not match its checksum (expected {expected}, got {got}). Nothing was changed."));
    }
    let entries = lx_core::effects::package::read_zip(zip)?;
    let file = |name: &str| entries.iter().find(|e| e.name.rsplit(['/', '\\']).next() == Some(name)).map(|e| e.data.clone());
    let main = file("lawyerx.exe").ok_or("the package has no lawyerx.exe")?;
    let mut files = vec![("lawyerx.exe", main)];
    if let Some(lx) = file("lx.exe") {
        files.push(("lx.exe", lx));
    }
    Ok(files)
}

/// Downloads the release's package, checks it and puts its programs in place.
fn install(release: &Release) -> Result<(), String> {
    let package = release.package().ok_or("the release has no Windows package")?;
    let sums = release.sums().ok_or("the release has no SHA256SUMS.txt, so the download cannot be checked")?;
    let sums = String::from_utf8(update::download(&sums.url, 1 << 20, |_| {})?).map_err(|e| e.to_string())?;
    // Refused before the large download when the list does not name the package.
    update::expected_hash(&sums, &package.name).ok_or_else(|| format!("{} is not in SHA256SUMS.txt", package.name))?;
    let zip = update::download(&package.url, 512 << 20, |_| {})?;
    let files = unpack(&zip, &sums, &package.name)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("the program's folder is unknown")?;
    replace_files(dir, &files)
}

impl App {
    /// At start: the automatic checks (when on), and the old files of an update removed.
    pub(super) fn start_updates(&mut self) {
        let _ = std::thread::Builder::new().name("lx-update-cleanup".into()).spawn(|| {
            remove_old_files();
            lx_platform::os::install::refresh_registration(env!("CARGO_PKG_VERSION"));
        });
        if !self.updates.ticking {
            self.updates.ticking = true;
            let proxy = self.proxy.clone();
            let _ = std::thread::Builder::new().name("lx-update-timer".into()).spawn(move || loop {
                // UpdateCheckInterval: at once, then every hour.
                if proxy.send_event(UserEvent::Update(UpdateMsg::Tick)).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(3600));
            });
        }
    }

    fn channel(&self) -> Channel {
        if self.settings.app_doc().str("UpdateChannel") == "PreRelease" {
            Channel::PreRelease
        } else {
            Channel::Release
        }
    }

    /// A check on another thread; `manual` says the answer whatever it is.
    pub(super) fn check_updates(&mut self, channel: Channel, manual: bool) {
        if self.updates.busy {
            return;
        }
        self.updates.busy = true;
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new().name("lx-update-check".into()).spawn(move || {
            let msg = match update::fetch() {
                Ok(list) => match update::newer(&list, &current(), channel) {
                    Some(r) => UpdateMsg::Found { release: Box::new(r.clone()), manual },
                    None => UpdateMsg::UpToDate { manual },
                },
                Err(error) => UpdateMsg::Failed { error, manual },
            };
            let _ = proxy.send_event(UserEvent::Update(msg));
        });
    }

    /// `lawyerx update` (the chosen channel) and `lawyerx update-dev`: check now, install a
    /// newer build and restart, with no questions; a failure is still shown.
    pub(super) fn update_now(&mut self, channel: Option<Channel>) {
        let channel = channel.unwrap_or_else(|| self.channel());
        self.updates.unattended = true;
        self.updates.offered = None;
        log::info!("update requested from the command line ({channel:?})");
        self.check_updates(channel, true);
    }

    pub(super) fn update_msg(&mut self, msg: UpdateMsg) {
        use crate::msgbox::{Buttons, Icon};
        match msg {
            UpdateMsg::Tick => {
                let doc = self.settings.app_doc();
                if doc.bool("AutoCheckUpdate") && !self.updates.declined && self.updates.offered.is_none() {
                    let channel = self.channel();
                    self.check_updates(channel, false);
                }
            }
            UpdateMsg::Found { release, manual } => {
                self.updates.busy = false;
                if self.updates.offered.is_some() {
                    return;
                }
                let c = current();
                let mine = match (&c.commit, c.dev) {
                    (Some(sha), true) => format!("{} (dev {})", c.version, &sha[..7]),
                    _ => c.version.clone(),
                };
                let pre = if release.prerelease && release.tag != update::DEV_TAG { " (Pre-release)" } else { "" };
                let text = format!(
                    "LawyerX update is available\n\nWould you like to download and install it?\n\nCurrent version: {mine}\nLatest version: {}{pre}\n\nChangelog: {}",
                    release.version_text(),
                    release.page
                );
                let _ = manual;
                self.updates.offered = Some(*release);
                if self.updates.unattended {
                    log::info!("installing {} (asked from the command line)", self.updates.offered.as_ref().map(|r| r.version_text()).unwrap_or_default());
                    self.update_answer(true);
                    return;
                }
                self.boxes.ask(crate::boxes::Ask::Message { text, caption: "Update is available".into(), buttons: Buttons::YesNo, icon: Icon::Information }, crate::boxes::Then::InstallUpdate);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            UpdateMsg::UpToDate { manual } => {
                self.updates.busy = false;
                self.updates.unattended = false;
                log::info!("update check: up to date");
                if manual {
                    self.boxes.ask(crate::boxes::Ask::message("LawyerX is up to date.", "LawyerX", Icon::Information), crate::boxes::Then::Nothing);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
            UpdateMsg::Failed { error, manual } => {
                self.updates.busy = false;
                self.updates.unattended = false;
                log::warn!("update check failed: {error}");
                if manual {
                    self.boxes.ask(crate::boxes::Ask::message(format!("Update check failed.\n\n{error}"), "LawyerX", Icon::Error), crate::boxes::Then::Nothing);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                }
            }
            UpdateMsg::Installed { version } => {
                self.updates.busy = false;
                self.updates.offered = None;
                log::info!("updated to {version}");
                if std::mem::take(&mut self.updates.unattended) {
                    RESTART.store(RESTART_NORMAL, std::sync::atomic::Ordering::SeqCst);
                    self.pending_cmds.push(Cmd::Exit);
                    let _ = self.proxy.send_event(UserEvent::Wake);
                    return;
                }
                let text = format!("LawyerX was updated to {version}.\n\nRestart now to use it?");
                self.boxes.ask(crate::boxes::Ask::Message { text, caption: "LawyerX".into(), buttons: Buttons::YesNo, icon: Icon::Question }, crate::boxes::Then::RestartAfterUpdate);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
            UpdateMsg::InstallFailed(e) => {
                self.updates.busy = false;
                self.updates.unattended = false;
                self.updates.offered = None;
                log::error!("update failed: {e}");
                self.boxes.ask(crate::boxes::Ask::message(format!("The update could not be installed.\n\n{e}"), "LawyerX", Icon::Error), crate::boxes::Then::Nothing);
                let _ = self.proxy.send_event(UserEvent::Wake);
            }
        }
    }

    /// The answer to "update is available": Yes installs it; No stops the automatic checks
    /// for this session (as ShareX's AutoUpdateEnabled = false).
    pub(super) fn update_answer(&mut self, yes: bool) {
        let Some(release) = self.updates.offered.clone() else { return };
        if !yes {
            self.updates.declined = true;
            self.updates.offered = None;
            return;
        }
        self.updates.busy = true;
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new().name("lx-update-install".into()).spawn(move || {
            let msg = match install(&release) {
                Ok(()) => UpdateMsg::Installed { version: release.version_text() },
                Err(e) => UpdateMsg::InstallFailed(e),
            };
            let _ = proxy.send_event(UserEvent::Update(msg));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_is_used_only_when_its_hash_matches() {
        use lx_core::effects::package::{write_zip, Entry};
        let zip = write_zip(&[Entry { name: "LawyerX/lawyerx.exe".into(), data: b"MZ new".to_vec() }, Entry { name: "LawyerX/README.md".into(), data: b"#".to_vec() }]);
        let mut d = lx_platform::os::tools::digest(lx_core::hash::HashKind::Sha256).unwrap();
        d.update(&zip);
        let hash = lx_core::hash::hex_upper(&d.finish()).to_ascii_lowercase();
        let sums = format!("{hash}  LawyerX-1.0.0-windows-x64.zip
");
        let files = unpack(&zip, &sums, "LawyerX-1.0.0-windows-x64.zip").unwrap();
        assert_eq!(files, vec![("lawyerx.exe", b"MZ new".to_vec())]);
        // One byte changed: refused.
        let mut bad = zip.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(unpack(&bad, &sums, "LawyerX-1.0.0-windows-x64.zip").unwrap_err().contains("does not match its checksum"));
        assert!(unpack(&zip, &sums, "other.zip").is_err());
    }

    /// The whole check against the real repository: the release list, the dev build, its
    /// download and checksum. Nothing is replaced. Needs the network.
    #[test]
    #[ignore]
    fn the_dev_build_downloads_and_checks_out() {
        let list = update::fetch().unwrap();
        let mine = Current { version: "0.0.1".into(), commit: Some("0".repeat(40)), dev: true };
        let dev = update::newer(&list, &mine, Channel::Dev).expect("a dev build is out");
        let package = dev.package().unwrap();
        let sums = String::from_utf8(update::download(&dev.sums().unwrap().url, 1 << 20, |_| {}).unwrap()).unwrap();
        let zip = update::download(&package.url, 512 << 20, |_| {}).unwrap();
        let files = unpack(&zip, &sums, &package.name).unwrap();
        assert_eq!(files.iter().map(|f| f.0).collect::<Vec<_>>(), ["lawyerx.exe", "lx.exe"]);
        // The running build is that commit: nothing to offer.
        let same = Current { commit: dev.commit.clone(), ..mine };
        assert!(update::newer(&list, &same, Channel::Dev).is_none());
    }

    /// A package made by tools\package.ps1: `$env:LAWYERX_PACKAGE="dist\LawyerX-...zip"`.
    #[test]
    #[ignore]
    fn reads_a_real_package() {
        let Some(path) = std::env::var_os("LAWYERX_PACKAGE").map(std::path::PathBuf::from) else { return };
        let zip = std::fs::read(&path).unwrap();
        let sums = std::fs::read_to_string(path.with_file_name("SHA256SUMS.txt")).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let files = unpack(&zip, &sums, &name).unwrap();
        assert_eq!(files.iter().map(|f| f.0).collect::<Vec<_>>(), ["lawyerx.exe", "lx.exe"]);
        assert!(files.iter().all(|f| f.1.starts_with(b"MZ")));
    }

    #[test]
    fn files_are_swapped_and_put_back_when_one_fails() {
        let dir = std::env::temp_dir().join(format!("lx-update-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lawyerx.exe"), b"old").unwrap();
        replace_files(&dir, &[("lawyerx.exe", b"new".to_vec()), ("lx.exe", b"lx".to_vec())]).unwrap();
        assert_eq!(std::fs::read(dir.join("lawyerx.exe")).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("lawyerx.exe.old")).unwrap(), b"old");
        assert_eq!(std::fs::read(dir.join("lx.exe")).unwrap(), b"lx");
        // A file that cannot be written (its folder is missing): everything goes back.
        let r = replace_files(&dir, &[("lawyerx.exe", b"newer".to_vec()), ("missing/x.exe", b"?".to_vec())]);
        assert!(r.is_err());
        assert_eq!(std::fs::read(dir.join("lawyerx.exe")).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

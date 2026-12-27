//! Self-update from GitHub releases: find a newer tag, download the build for this system, swap
//! it in place of the running one, restart. Blocking calls; run them on a worker thread.

use base64::prelude::{BASE64_STANDARD as BASE64, Engine as _};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const REPO: &str = "Agapenordev/sonavelt";
/// Longest a download may go without a byte before it fails; a dead connection must not hang the install.
const STALL: std::time::Duration = std::time::Duration::from_secs(30);

pub(crate) fn download(url: &str) -> ureq::Request {
    ureq::AgentBuilder::new().https_only(true).timeout_read(STALL).build().get(url).set("User-Agent", "sonavelt")
}
/// No release build is this big; a download that reaches the limit is cut short, not complete.
const MAX_DOWNLOAD: u64 = 200 << 20;
/// Release asset holding the build for this system, in the form this copy runs from.
fn asset() -> &'static str {
    if cfg!(windows) {
        "sonavelt-x86_64-windows.exe"
    } else if cfg!(target_os = "macos") {
        "sonavelt-aarch64-macos.zip"
    } else if appimage().is_some() {
        "sonavelt-x86_64.AppImage"
    } else {
        "sonavelt-x86_64-linux"
    }
}
/// The key releases are signed with (Ed25519, base64), made by packaging/release-key.sh. With one here, an update without
/// its signature isn't installed: whoever could replace a file of the release doesn't have the key.
const RELEASE_KEY: Option<&str> = Some("ss1EfSy/4co4xNihNekJ0PuJuY58SK+HvGHseq4oYzc=");
/// How a valid build for this system starts: an executable, or on macOS the app in a zip.
const MAGIC: &[u8] = if cfg!(windows) {
    b"MZ"
} else if cfg!(target_os = "macos") {
    b"PK\x03\x04"
} else {
    b"\x7fELF"
};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHANGELOG: &str = include_str!("../CHANGELOG.md");

#[derive(Clone)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// What changed, one line each
    pub notes: Vec<String>,
}

/// What changed in this build, from the CHANGELOG.md it was built with.
pub fn whats_new() -> Vec<String> {
    changes(CHANGELOG, VERSION)
}

/// The lines under `## version` in a changelog.
fn changes(changelog: &str, version: &str) -> Vec<String> {
    let section = format!("\n{changelog}").split("\n## ").skip(1).find(|s| s.split_whitespace().next() == Some(version)).map(str::to_string);
    section.map(|s| notes(&s)).unwrap_or_default()
}

/// The points of a release's notes: its `- ` or `* ` lines, without GitHub's "by @someone in <link>".
fn notes(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("- ").or_else(|| l.trim().strip_prefix("* ")))
        .map(|l| l.split(" by @").next().unwrap_or(l).trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The latest release if it is newer than this build, `None` when already up to date.
pub fn check() -> Result<Option<Release>, String> {
    let resp = ureq::get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .set("User-Agent", "sonavelt-updater")
        .set("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(10))
        .call();
    let json: serde_json::Value = match resp {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(404, _)) => return Ok(None), // no releases yet
        Err(e) => return Err(format!("Couldn't reach GitHub: {e}")),
    };
    let version = json["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    if !newer(&version, VERSION) {
        return Ok(None);
    }
    let url = json["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == asset()))
        .and_then(|x| x["browser_download_url"].as_str())
        .ok_or("The new release has no build for your system yet")?;
    Ok(Some(Release { version, url: url.to_string(), notes: notes(json["body"].as_str().unwrap_or_default()) }))
}

/// Download the release binary and replace `exe` with it. The running process keeps its copy;
/// the new one takes effect on restart.
pub fn install(r: &Release, exe: &Path) -> Result<(), String> {
    let resp = download(&r.url).call().map_err(|e| format!("Download failed: {e}"))?;
    let expected = resp.header("Content-Length").and_then(|l| l.parse::<u64>().ok());
    let bytes = read_capped(resp.into_reader(), MAX_DOWNLOAD, expected)?;
    // never swap in something that isn't an executable for this system (an error page, a truncated file)
    if bytes.len() < 1 << 20 || !bytes.starts_with(MAGIC) {
        return Err("The download wasn't a valid Sonavelt build".into());
    }
    if let Some(key) = RELEASE_KEY {
        let (folder, name) = r.url.rsplit_once('/').ok_or("The new release has no address")?;
        let get = |file: &str| {
            let resp = download(&format!("{folder}/{file}")).call().map_err(|e| format!("Couldn't check the update: {e}"))?;
            read_capped(resp.into_reader(), 1 << 16, None)
        };
        if !signed(key, &get("SIGNED-SUMS")?, &get("SIGNED-SUMS.sig")?, &r.version, name, &bytes) {
            return Err("The update isn't signed by Sonavelt, so it wasn't installed".into());
        }
    }
    #[cfg(target_os = "macos")]
    return swap_app(&bytes, exe);
    #[cfg(not(target_os = "macos"))]
    {
        let tmp = exe.with_extension("new");
        write_synced(&tmp, &bytes).map_err(|e| format!("Couldn't write the update: {e}"))?;
        replace(&tmp, exe)
    }
}

/// On macOS the app is a folder, swapped whole: its signature covers every file in it. Unpacked beside the old one, so
/// the swap is two renames, and a failed one puts the old app back.
#[cfg(target_os = "macos")]
fn swap_app(zip: &[u8], exe: &Path) -> Result<(), String> {
    // macOS runs a downloaded app that was never moved from a read-only copy
    if exe.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Err("Move Sonavelt to your Applications folder and open it from there to update".into());
    }
    let app = exe.ancestors().find(|a| a.extension().is_some_and(|e| e == "app")).ok_or("This copy isn't an app, so it can't update itself")?;
    let work = app.with_extension("update");
    let _ = std::fs::remove_dir_all(&work);
    let swapped = (|| {
        let couldnt = |e: std::io::Error| format!("Couldn't replace the app (is its folder writable?): {e}");
        std::fs::create_dir(&work).map_err(couldnt)?;
        let file = work.join("update.zip");
        write_synced(&file, zip).map_err(|e| format!("Couldn't write the update: {e}"))?;
        let unpacked = std::process::Command::new("/usr/bin/ditto").args(["-xk".as_ref(), file.as_os_str(), work.as_os_str()]).status();
        let (new, old) = (work.join("Sonavelt.app"), work.join("old.app"));
        if !unpacked.is_ok_and(|s| s.success()) || !new.join("Contents/MacOS/sonavelt").is_file() {
            return Err("The download wasn't a valid Sonavelt build".to_string());
        }
        std::fs::rename(app, &old).map_err(couldnt)?;
        std::fs::rename(&new, app).map_err(|e| {
            let _ = std::fs::rename(&old, app); // put the working copy back
            couldnt(e)
        })
    })();
    // the old app goes with it, unless it couldn't be put back
    if app.exists() {
        let _ = std::fs::remove_dir_all(&work);
    }
    swapped
}

/// Whether `sums` is signed with `key`, and says that `bytes` is the file `name` of this version: an older release, or
/// another file of the same one, is signed too.
fn signed(key: &str, sums: &[u8], sig: &[u8], version: &str, name: &str, bytes: &[u8]) -> bool {
    use ring::signature::{ED25519, UnparsedPublicKey};
    let Ok(key) = BASE64.decode(key) else { return false };
    let Ok(sums) = std::str::from_utf8(sums) else { return false };
    let mut hash = crate::tools::Sha256::new();
    hash.update(bytes);
    let line = format!("{}  {name}", hash.hex());
    let mut lines = sums.lines();
    UnparsedPublicKey::new(&ED25519, key).verify(sums.as_bytes(), sig).is_ok()
        && lines.next() == Some(&format!("Sonavelt {version}"))
        && lines.any(|l| l == line)
}

/// The whole body of a download. Reaching `cap` or ending short of `expected` (its Content-Length) is an
/// error: a cut-off file must not be installed as if it were complete.
pub(crate) fn read_capped(body: impl Read, cap: u64, expected: Option<u64>) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    body.take(cap + 1).read_to_end(&mut bytes).map_err(|e| format!("Download failed: {e}"))?;
    let len = bytes.len() as u64;
    if len > cap {
        return Err("The download is larger than Sonavelt expects, so it wasn't installed".into());
    }
    if expected.is_some_and(|n| n != len) {
        return Err("The download stopped early, so it wasn't installed".into());
    }
    Ok(bytes)
}

/// Write a file that will be run and flush it to disk, so the rename after it can't leave an empty or
/// partial file under the new name if the power goes.
pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    f.write_all(bytes)?;
    f.sync_all()
}

/// Swap the downloaded file in. A rename is atomic: the old file stays intact until the new one is complete.
#[cfg(not(windows))]
pub(crate) fn replace(tmp: &Path, exe: &Path) -> Result<(), String> {
    std::fs::rename(tmp, exe).map_err(|e| {
        let _ = std::fs::remove_file(tmp);
        format!("Couldn't replace the app (is its folder writable?): {e}")
    })?;
    // the rename itself is only durable once its folder is flushed; best effort, the swap has happened either way
    if let Some(dir) = exe.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// Windows won't replace a running .exe, but it will rename it: move it aside, then swap in.
#[cfg(windows)]
pub(crate) fn replace(tmp: &Path, exe: &Path) -> Result<(), String> {
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old); // left over from the previous update
    std::fs::rename(exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(tmp);
        format!("Couldn't replace the app (is its folder writable?): {e}")
    })?;
    std::fs::rename(tmp, exe).map_err(|e| {
        let _ = std::fs::rename(&old, exe); // put the working copy back
        let _ = std::fs::remove_file(tmp);
        format!("Couldn't replace the app: {e}")
    })
}

/// The file to update, restart and launch: this executable, or the AppImage it runs from.
pub fn current_exe() -> PathBuf {
    appimage().or_else(|| std::env::current_exe().ok()).unwrap_or_else(|| PathBuf::from("sonavelt"))
}

/// The AppImage this copy runs from, if any.
fn appimage() -> Option<PathBuf> {
    let mount = std::env::var_os("APPDIR").and_then(|d| std::fs::canonicalize(d).ok());
    appimage_of(&std::env::current_exe().ok()?, std::env::var_os("APPIMAGE").map(PathBuf::from), mount)
}

/// An AppImage runs from a temporary read-only mount and names its own file in `APPIMAGE`. Programs it
/// starts inherit that, so it only counts when `exe` is inside the mount.
fn appimage_of(exe: &Path, file: Option<PathBuf>, mount: Option<PathBuf>) -> Option<PathBuf> {
    file.filter(|_| mount.is_some_and(|m| exe.starts_with(m)))
}

/// Numeric dotted-version comparison: is `a` newer than `b`?
fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(a), parse(b));
    !a.is_empty() && a.iter().any(|&x| x > 0) && a > b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_needs_its_own_signature() {
        // made by packaging/sign-update.sh with a key thrown away since; git may have changed the line ends
        let key = "hOQ5O5MJehR4aPx8gf+IsWCgs3BsjzJqHiw7adR2mC0=";
        let sums = include_str!("testdata/signed-sums").replace("\r\n", "\n");
        let sig = include_bytes!("testdata/signed-sums.sig");
        let (linux, windows) = ("sonavelt-x86_64-linux", "sonavelt-x86_64-windows.exe");
        let ok = |key: &str, sums: &str, sig: &[u8], version: &str, name: &str, bytes: &[u8]| signed(key, sums.as_bytes(), sig, version, name, bytes);
        assert!(ok(key, &sums, sig, "9.9.9", linux, b"linux build"));
        assert!(ok(key, &sums, sig, "9.9.9", windows, b"windows build"));
        assert!(!ok(key, &sums, sig, "9.9.9", linux, b"another build"));
        assert!(!ok(key, &sums, sig, "9.9.9", linux, b"windows build"), "another file of the release");
        assert!(!ok(key, &sums, sig, "10.0.0", linux, b"linux build"), "an older release");
        assert!(!ok(key, &sums.replace("9.9.9", "10.0.0"), sig, "10.0.0", linux, b"linux build"), "changed after signing");
        assert!(!ok(key, &sums, &[], "9.9.9", linux, b"linux build"));
        assert!(!ok(&BASE64.encode([7; 32]), &sums, sig, "9.9.9", linux, b"linux build"), "another key");
        // the key in this build, once there is one, is one that can be used
        assert!(RELEASE_KEY.is_none_or(|k| BASE64.decode(k).is_ok_and(|k| k.len() == 32)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_app_is_swapped_whole_or_left_alone() {
        let dir = std::env::temp_dir().join(format!("sonavelt-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let build = |at: &Path, says: &str| {
            let exe = at.join("Sonavelt.app/Contents/MacOS/sonavelt");
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, says).unwrap();
            exe
        };
        // renamed by whoever installed it
        let exe = build(&dir, "old");
        std::fs::rename(dir.join("Sonavelt.app"), dir.join("My Music.app")).unwrap();
        let exe = dir.join("My Music.app").join(exe.strip_prefix(dir.join("Sonavelt.app")).unwrap());
        build(&dir.join("new"), "new");
        let zip = dir.join("new.zip");
        assert!(std::process::Command::new("ditto").args(["-ck", "--keepParent"]).arg(dir.join("new/Sonavelt.app")).arg(&zip).status().unwrap().success());

        assert!(swap_app(b"not a zip", &exe).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");
        swap_app(&std::fs::read(&zip).unwrap(), &exe).unwrap();
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new");
        assert!(!dir.join("My Music.update").exists());
        assert!(
            swap_app(b"", Path::new("/private/var/folders/x/AppTranslocation/y/d/Sonavelt.app/Contents/MacOS/sonavelt")).unwrap_err().contains("Applications")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_download_must_fit_the_cap_and_reach_its_length() {
        assert_eq!(read_capped(&b"0123"[..], 4, None).unwrap(), b"0123".to_vec());
        assert!(read_capped(&b"01234"[..], 4, None).is_err(), "one byte past the cap is refused, not cut short");
        assert_eq!(read_capped(&b"0123"[..], 10, Some(4)).unwrap(), b"0123".to_vec());
        assert!(read_capped(&b"0123"[..], 10, Some(10)).is_err(), "ends before its Content-Length");
    }

    #[test]
    fn an_appimage_is_its_own_file_not_the_mount() {
        use super::appimage_of;
        use std::path::Path;
        let exe = Path::new("/tmp/.mount_sonaveAbC/usr/bin/sonavelt");
        let (file, dir) = (Some("/home/me/sonavelt.AppImage".into()), Some("/tmp/.mount_sonaveAbC".into()));
        assert_eq!(appimage_of(exe, file.clone(), dir.clone()).as_deref(), Some(Path::new("/home/me/sonavelt.AppImage")));
        // started from another AppImage, such as a terminal: its variables are inherited, its file isn't ours to replace
        assert_eq!(appimage_of(Path::new("/home/me/sonavelt"), file.clone(), dir), None);
        assert_eq!(appimage_of(exe, file, None), None);
        assert_eq!(appimage_of(exe, None, None), None);
    }

    #[test]
    fn whats_new_is_the_section_of_this_version() {
        let log = "# Changelog\n\nIntro\n- not a change\n\n## 0.7.0\n\n- Albums\n- Tour\n\n## 0.6.0\n- Home\n";
        assert_eq!(changes(log, "0.7.0"), ["Albums", "Tour"]);
        assert_eq!(changes(log, "0.6.0"), ["Home"]);
        assert!(changes(log, "0.5.0").is_empty());
        assert!(changes(log, "0.7").is_empty());
    }

    #[test]
    fn release_notes_lose_githubs_credits() {
        let body = "## What's Changed\n* Release 0.6.0 by @someone in https://github.com/x/y/pull/5\n\n**Full Changelog**: link";
        assert_eq!(notes(body), ["Release 0.6.0"]);
        assert_eq!(notes("- Faster albums\n- Notifications"), ["Faster albums", "Notifications"]);
    }

    #[test]
    fn every_version_says_what_changed() {
        assert!(!super::whats_new().is_empty(), "add a ## {} section to CHANGELOG.md", super::VERSION);
    }

    // Talks to GitHub; run with `cargo test -- --ignored updater`.
    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn updater_live_release() {
        assert!(super::check().unwrap().is_none(), "this build should be the latest release");
        // install the published binary over a scratch file, through the real download and checks
        let url = format!("https://github.com/{}/releases/latest/download/{}", super::REPO, super::asset());
        let dir = std::env::temp_dir().join(format!("sonavelt-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("sonavelt");
        std::fs::write(&exe, b"old").unwrap();
        super::install(&super::Release { version: super::VERSION.into(), url, notes: vec![] }, &exe).unwrap();
        let new = std::fs::read(&exe).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(new.starts_with(b"\x7fELF") && new.len() > 1 << 20);
    }

    #[test]
    fn version_ordering() {
        assert!(newer("0.2.0", "0.1.0"));
        assert!(newer("0.10.0", "0.9.3"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.0.9", "0.1.0"));
        assert!(!newer("", "0.1.0"));
    }
}

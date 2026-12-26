//! The programs Sonavelt plays through: ffmpeg, yt-dlp and deno (which yt-dlp needs for YouTube).
//! Found wherever they were installed, even after Sonavelt started, or downloaded on request from
//! their official releases into Sonavelt's own folder, checked against the published SHA-256. yt-dlp signs its list of
//! those, which is checked too: whoever could swap the program on the server could swap a list beside it.

use base64::prelude::{BASE64_STANDARD as BASE64, Engine as _};
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const NEEDED: [&str; 3] = ["ffmpeg", "yt-dlp", "deno"];

/// Where downloaded tools live.
pub(crate) fn bin_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_default().join("sonavelt").join("bin")
}

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// Folders to look in, Sonavelt's own first. On Windows a program keeps the PATH it started with,
/// so tools installed afterwards are only in the PATH saved in the registry, which is read fresh.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![bin_dir()];
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    #[cfg(windows)]
    {
        dirs.extend(windows::saved_path());
        let local = dirs::data_local_dir().unwrap_or_default();
        dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
        dirs.push(dirs::home_dir().unwrap_or_default().join("scoop").join("shims"));
    }
    // an app opened from the Dock gets a bare PATH, without the folders of Homebrew and MacPorts
    #[cfg(target_os = "macos")]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| !d.as_os_str().is_empty() && seen.insert(d.clone()));
    dirs
}

/// The full path of a tool, if it's installed anywhere Sonavelt knows to look.
pub fn find(name: &str) -> Option<PathBuf> {
    search_dirs().into_iter().map(|d| d.join(exe(name))).find(|p| p.is_file())
}

/// The PATH to give ffmpeg and yt-dlp, so yt-dlp finds deno and ffmpeg the same way.
pub fn child_path() -> OsString {
    std::env::join_paths(search_dirs()).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

pub fn missing() -> Vec<&'static str> {
    NEEDED.into_iter().filter(|n| find(n).is_none()).collect()
}

enum Pack {
    Bare,
    /// The file inside a zip whose path ends like this.
    Zip(&'static str),
    TarXz(&'static str),
}

/// Download address, checksum list and packaging, per tool and platform. A list that is only an ending stands beside
/// the file the address leads to.
fn source(name: &str) -> Option<(&'static str, &'static str, Pack)> {
    let (windows, mac) = (cfg!(windows), cfg!(target_os = "macos"));
    Some(match name {
        "yt-dlp" if mac => (
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS",
            Pack::Bare,
        ),
        // ffmpeg.org links no build for Apple's own chips; these are static and signed
        "ffmpeg" if mac => ("https://ffmpeg.martin-riedl.de/redirect/latest/macos/arm64/release/ffmpeg.zip", ".sha256", Pack::Zip("ffmpeg")),
        "deno" if mac => (
            "https://github.com/denoland/deno/releases/latest/download/deno-aarch64-apple-darwin.zip",
            "https://github.com/denoland/deno/releases/latest/download/deno-aarch64-apple-darwin.zip.sha256sum",
            Pack::Zip("deno"),
        ),
        "yt-dlp" if windows => (
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS",
            Pack::Bare,
        ),
        "yt-dlp" => (
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux",
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS",
            Pack::Bare,
        ),
        // the build ffmpeg.org links for Windows (winget's too): half the size of the GitHub one
        "ffmpeg" if windows => (
            "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
            "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip.sha256",
            Pack::Zip("/bin/ffmpeg.exe"),
        ),
        "ffmpeg" => (
            "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-linux64-gpl.tar.xz",
            "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/checksums.sha256",
            Pack::TarXz("/bin/ffmpeg"),
        ),
        "deno" if windows => (
            "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip",
            "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip.sha256sum",
            Pack::Zip("deno.exe"),
        ),
        "deno" => (
            "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-unknown-linux-gnu.zip",
            "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-unknown-linux-gnu.zip.sha256sum",
            Pack::Zip("deno"),
        ),
        _ => return None,
    })
}

/// The key yt-dlp signs its releases with (RSA, exponent 65537): AC0C BBE6 848D 6A87 3464 AF4E 57CF 6593 3B5A 7581.
const YTDLP_KEY: &str = "9Kxfc4xjwLdLYZbeQtXm83HAFV+zW9b/nqkI5PlhGXUxE1QoN1gDOZ4AK5R3Zv32as1IDvqQGKwetBinoO331A3/ktFxShGXXkS2HgGqqioUom1WpQ47zgTs7bt1utOxyxE0AKgO8Ez7\
    iLdlqpqS+tDSHMq9uy8apoHTd5jb2doizvmz9Jykfwvj4BPR+MrcsA2tdszMej5mQp1Tjjrul2RBZnVMcXUPXxQ6nfS3ASmNiwznEmKNbGmNGFomVh7c1aGbtZDs450uRY6v8gRySyJg\
    x+6TcR5u7Pz52rq6ZkBbQxa7pLftpYQ56SlJhq/yP9yB6h/1/vZz6EuLoqkOR6W5QfASvuFn6WohIO+S577jj32SDymMl2v9AO0KIzMIDqw/PKM0/lQpCpJCfoo12e4BzY5nAWlHSiu3\
    wyBDmCOty8nOkFpBkE4oBX30lF1hwwjvWlzYT93o6hVoBjLQlLK25HCZFrlmO6uQEcv9OR20jNyuA1PXqrZ8ZoldVkPJ17iPSYCUEb4eT05J8uS7cas3Jqr1jvU4xwW67NeATxDvX3F8\
    Si/whQW81w0r7wIAK3aqpTKJ3EP8onE5Xy+qsyfBChYqlteEDE3QJ+krrmU6HVwk4iJ8KE+1o47hTyinb3x9Rj+G56nc058y8QkgyBLX8nz7CF/vRiOyZJP82Y0=";

/// Whether `sig`, a detached OpenPGP signature, is yt-dlp's for `data`.
fn signed_by_ytdlp(data: &[u8], sig: &[u8]) -> bool {
    signed(data, sig).unwrap_or(false)
}

fn signed(data: &[u8], sig: &[u8]) -> Option<bool> {
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_2048_8192_SHA512, RsaPublicKeyComponents};
    let two = |at: usize| Some(u16::from_be_bytes([*sig.get(at)?, *sig.get(at + 1)?]) as usize);
    // the packet's kind, and its length in the old or the new way of writing one
    let start = match *sig.first()? {
        0x88 => 2,
        0x89 => 3,
        0xc2 => match *sig.get(1)? {
            ..192 => 2,
            192..224 => 3,
            255 => 6,
            _ => return None,
        },
        _ => return None,
    };
    let body = sig.get(start..)?;
    // version 4, over a file, by RSA
    let [4, 0, 1, digest, ..] = *body else { return None };
    let how = match digest {
        8 => &RSA_PKCS1_2048_8192_SHA256,
        10 => &RSA_PKCS1_2048_8192_SHA512,
        _ => return None,
    };
    let hashed = 6 + two(start + 4)?;
    // after what isn't signed and two bytes to tell a wrong one early comes the number itself, without its leading zeros
    let number = hashed + 2 + two(start + hashed)? + 2;
    let given = body.get(number + 2..number + 2 + two(start + number)?.div_ceil(8))?;
    let n = BASE64.decode(YTDLP_KEY).ok()?;
    let mut whole = vec![0; n.len().checked_sub(given.len())?];
    whole.extend_from_slice(given);
    let message = [data, body.get(..hashed)?, &[4, 0xff], &(hashed as u32).to_be_bytes()].concat();
    Some(RsaPublicKeyComponents { n: &n[..], e: &[1, 0, 1][..] }.verify(how, &message, &whole).is_ok())
}

/// The checksums published for a tool; yt-dlp's only with its signature.
fn published(name: &str, sums: &str) -> Result<String, String> {
    let get = |u: &str| {
        let mut bytes = vec![];
        let answer = crate::updater::download(u).call().map_err(|e| format!("Couldn't download {name}: {e}"))?;
        answer.into_reader().take(1 << 20).read_to_end(&mut bytes).map_err(|e| format!("Couldn't download {name}: {e}"))?;
        Ok::<_, String>(bytes)
    };
    let list = get(sums)?;
    if name == "yt-dlp" && !signed_by_ytdlp(&list, &get(&format!("{sums}.sig"))?) {
        return Err("The yt-dlp download isn't signed by its makers, so it wasn't installed".into());
    }
    String::from_utf8(list).map_err(|e| e.to_string())
}

/// The hash for `file` in a checksum list: on its line ("<hash>  file"), or the only hash in a
/// one-file list (deno's, which is PowerShell output on Windows; gyan.dev's, a bare hash).
fn expected_hash(list: &str, file: &str) -> Option<String> {
    let hex = |w: &str| w.len() == 64 && w.chars().all(|c| c.is_ascii_hexdigit());
    let on_line = list.lines().find(|l| l.split_whitespace().any(|w| w.trim_start_matches('*') == file));
    on_line.unwrap_or(list).split(|c: char| !c.is_ascii_hexdigit()).find(|w| hex(w)).map(str::to_lowercase)
}

/// Deletes a scratch file when it goes out of scope, so an install that fails part way leaves nothing behind.
struct Leftover(PathBuf);

impl Drop for Leftover {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Download, check and unpack one tool into Sonavelt's folder. `progress` goes from 0 to 1000.
pub fn install(name: &str, progress: &AtomicU32) -> Result<(), String> {
    let (url, sums, pack) = source(name).ok_or(format!("No download of {name} for this computer"))?;
    let file = url.rsplit('/').next().unwrap_or(url);
    let get = |u: &str| crate::updater::download(u).call().map_err(|e| format!("Couldn't download {name}: {e}"));
    let (url, sums) = if sums.starts_with('.') {
        let found = get(url)?.get_url().to_string();
        let sums = format!("{found}{sums}");
        (found, sums)
    } else {
        (url.to_string(), sums.to_string())
    };
    let list = published(name, &sums)?;
    let want = expected_hash(&list, file).ok_or(format!("No checksum published for {file}"))?;

    let dir = bin_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let part = dir.join(format!("{file}.part"));
    let _part = Leftover(part.clone());
    let resp = get(&url)?;
    let total: u64 = resp.header("Content-Length").and_then(|l| l.parse().ok()).unwrap_or(0);
    let (mut body, mut out) = (resp.into_reader(), std::fs::File::create(&part).map_err(|e| e.to_string())?);
    let (mut hash, mut buf, mut done) = (Sha256::new(), vec![0u8; 1 << 16], 0u64);
    loop {
        let n = body.read(&mut buf).map_err(|e| format!("Download of {name} stopped: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if let Some(permille) = (done * 1000).checked_div(total) {
            progress.store(permille as u32, Relaxed);
        }
    }
    if total > 0 && done != total {
        return Err(format!("The {name} download stopped early, so it wasn't installed"));
    }
    if hash.hex() != want {
        return Err(format!("The {name} download didn't match its published checksum, so it wasn't installed"));
    }
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);

    let target = dir.join(exe(name));
    let unpacked = match pack {
        // runnable before it takes the old one's place, which a song may be starting with right now
        Pack::Bare => runnable(&part).and_then(|_| starts(&part, name)).and_then(|_| place(&part, &target)),
        // unpacked whole into a scratch file first, so a failure part way never leaves a cut-off program at the path
        Pack::Zip(inside) => unzip_one(&part, inside).and_then(|bytes| {
            let new = dir.join(format!("{name}.new"));
            let _new = Leftover(new.clone());
            crate::updater::write_synced(&new, &bytes).map_err(|e| e.to_string())?;
            place(&new, &target)
        }),
        Pack::TarXz(inside) => {
            let tmp = dir.join(format!("{name}-unpack"));
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
            let ok = crate::sources::tool("tar").arg("-xJf").arg(&part).arg("-C").arg(&tmp).status().is_ok_and(|s| s.success());
            let found = walkdir::WalkDir::new(&tmp).into_iter().flatten().find(|e| e.path().to_string_lossy().replace('\\', "/").ends_with(inside));
            let moved = match (ok, found) {
                (true, Some(e)) => std::fs::rename(e.path(), &target).map_err(|e| e.to_string()),
                _ => Err(format!("Couldn't unpack {name}")),
            };
            let _ = std::fs::remove_dir_all(&tmp);
            moved
        }
    };
    unpacked?;
    runnable(&target)?;
    progress.store(1000, Relaxed);
    Ok(())
}

/// Move a finished download to `target`, replacing an old copy the way the app replaces itself.
fn place(from: &Path, target: &Path) -> Result<(), String> {
    if target.exists() { crate::updater::replace(from, target) } else { std::fs::rename(from, target).map_err(|e| e.to_string()) }
}

/// A downloaded program has to start before it replaces anything, or a build that won't run becomes the
/// copy every lookup uses.
fn starts(part: &Path, name: &str) -> Result<(), String> {
    if runs_within(part, &["--version"], PROBE) { Ok(()) } else { Err(format!("The downloaded {name} doesn't start, so it wasn't installed")) }
}

/// Whether `program` exits successfully within `limit`. A program that hangs is killed and counts as not running.
/// Not `sources::tool`: that starts the installed copy, and this is the download.
fn runs_within(program: &Path, args: &[&str], limit: Duration) -> bool {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn runnable(file: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

const REFRESH: Duration = Duration::from_secs(24 * 3600);
/// Longest a yt-dlp may take to print its version before it counts as broken.
const PROBE: Duration = Duration::from_secs(20);
/// Set while a refresh runs, so a stalled one isn't joined by the next hourly tick writing the same file.
static REFRESHING: AtomicBool = AtomicBool::new(false);

/// YouTube changes and an old yt-dlp stops working, so the copy Sonavelt downloaded is replaced when a
/// newer one is out. One installed any other way is left to its package manager. True when it changed.
pub fn refresh_ytdlp() -> Result<bool, String> {
    if REFRESHING.swap(true, Relaxed) {
        return Ok(false);
    }
    let result = refresh_ytdlp_now();
    REFRESHING.store(false, Relaxed);
    result
}

fn refresh_ytdlp_now() -> Result<bool, String> {
    let (ours, checked) = (bin_dir().join(exe("yt-dlp")), bin_dir().join("yt-dlp.checked"));
    let age = std::fs::metadata(&checked).and_then(|m| m.modified()).ok().map(|t| t.elapsed().unwrap_or(REFRESH));
    if !ours.is_file() || age.is_some_and(|a| a < REFRESH) {
        return Ok(false);
    }
    let (url, sums, _) = source("yt-dlp").ok_or("No download of yt-dlp for this computer")?;
    let list = published("yt-dlp", sums)?;
    let newest = expected_hash(&list, url.rsplit('/').next().unwrap_or(url)).ok_or("No checksum published for yt-dlp")?;
    // a copy that won't start is replaced even when its hash is the newest one, which the hash alone can't show
    let old = file_hash(&ours).map_err(|e| e.to_string())? != newest || !runs_within(&ours, &["--version"], PROBE);
    if old {
        install("yt-dlp", &AtomicU32::new(0))?;
    }
    std::fs::write(&checked, "").map_err(|e| e.to_string())?;
    Ok(old)
}

fn file_hash(path: &Path) -> std::io::Result<String> {
    let (mut f, mut hash, mut buf) = (std::fs::File::open(path)?, Sha256::new(), vec![0u8; 1 << 16]);
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(hash.hex()),
            n => hash.update(&buf[..n]),
        }
    }
}

fn unzip_one(zip: &Path, suffix: &str) -> Result<Vec<u8>, String> {
    let wanted = |name: &str| name == suffix || name.ends_with(&format!("/{}", suffix.trim_start_matches('/')));
    unzip_find(zip, wanted, |_, b| Some(b))?.ok_or_else(|| format!("{suffix} isn't in the download"))
}

/// The first wanted file in a zip that `read`, given its name and contents, makes something of: found through the central directory (local headers
/// may leave sizes out), stored or deflated.
pub(crate) fn unzip_find<T>(zip: &Path, wanted: impl Fn(&str) -> bool, mut read: impl FnMut(&str, Vec<u8>) -> Option<T>) -> Result<Option<T>, String> {
    let bad = || "This isn't a readable zip".to_string();
    let mut f = std::fs::File::open(zip).map_err(|e| e.to_string())?;
    let len = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let tail_len = len.min(66_000);
    let mut tail = vec![0u8; tail_len as usize];
    f.seek(SeekFrom::Start(len - tail_len)).and_then(|_| f.read_exact(&mut tail)).map_err(|e| e.to_string())?;
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as u64;
    let end = tail.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(bad)?;
    let (count, cd_size, cd_at) = (u16_at(&tail, end + 10), u32_at(&tail, end + 12), u32_at(&tail, end + 16));
    let mut cd = vec![0u8; cd_size as usize];
    f.seek(SeekFrom::Start(cd_at)).and_then(|_| f.read_exact(&mut cd)).map_err(|_| bad())?;
    let mut at = 0;
    for _ in 0..count {
        if cd.get(at..at + 46).is_none_or(|h| h[..4] != [0x50, 0x4b, 0x01, 0x02]) {
            return Err(bad());
        }
        let (method, size, name_len) = (u16_at(&cd, at + 10), u32_at(&cd, at + 20), u16_at(&cd, at + 28));
        let (extra, comment, local) = (u16_at(&cd, at + 30), u16_at(&cd, at + 32), u32_at(&cd, at + 42));
        let name = String::from_utf8_lossy(cd.get(at + 46..at + 46 + name_len).ok_or_else(bad)?).replace('\\', "/");
        at += 46 + name_len + extra + comment;
        if !wanted(&name) {
            continue;
        }
        let mut head = [0u8; 30];
        f.seek(SeekFrom::Start(local)).and_then(|_| f.read_exact(&mut head)).map_err(|_| bad())?;
        f.seek(SeekFrom::Start(local + 30 + (u16_at(&head, 26) + u16_at(&head, 28)) as u64)).map_err(|_| bad())?;
        let data = (&mut f).take(size);
        let mut out = vec![];
        match method {
            0 => data.take(size).read_to_end(&mut out),
            8 => flate2::read::DeflateDecoder::new(data).read_to_end(&mut out),
            _ => return Err(bad()),
        }
        .map_err(|_| bad())?;
        if let Some(found) = read(&name, out) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// SHA-256 (FIPS 180-4), to check downloads against the checksums their projects publish.
pub(crate) struct Sha256 {
    h: [u32; 8],
    block: Vec<u8>,
    len: u64,
}

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74,
    0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d,
    0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e,
    0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
    0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    pub(crate) fn new() -> Self {
        Self { h: [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19], block: Vec::with_capacity(64), len: 0 }
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.len += data.len() as u64;
        while !data.is_empty() {
            let take = (64 - self.block.len()).min(data.len());
            self.block.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.block.len() == 64 {
                let block: [u8; 64] = self.block[..].try_into().unwrap();
                self.compress(&block);
                self.block.clear();
            }
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let t1 = h
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in self.h.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    pub(crate) fn hex(mut self) -> String {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.block.len() != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        self.h.iter().map(|v| format!("{v:08x}")).collect()
    }
}

/// A Windows wide string up to its first NUL. Expanding %SystemRoot% in place leaves a shorter
/// string, then a NUL, then leftovers of the original: a NUL in PATH stops every program from starting.
#[cfg_attr(not(windows), allow(dead_code))]
fn until_nul(wide: &[u16]) -> String {
    String::from_utf16_lossy(wide.split(|&c| c == 0).next().unwrap_or_default())
}

#[cfg(windows)]
mod windows {
    use std::path::PathBuf;
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    /// The PATH new programs get (user, then system), with %VARIABLES% expanded.
    pub fn saved_path() -> Vec<PathBuf> {
        let read = |root: HKEY, key: &str| -> Option<String> {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            let (key, value) = (wide(key), wide("Path"));
            let mut size = 0u32;
            // REG_EXPAND_SZ values come back expanded when asked for as REG_SZ
            let ok = unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) } == 0;
            if !ok || size == 0 {
                return None;
            }
            let mut buf = vec![0u16; size as usize / 2 + 1];
            size = (buf.len() * 2) as u32;
            let ok = unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) } == 0;
            ok.then(|| super::until_nul(&buf))
        };
        [read(HKEY_CURRENT_USER, "Environment"), read(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")]
            .into_iter()
            .flatten()
            .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_standard_vectors() {
        let hex = |data: &[u8]| {
            let mut h = Sha256::new();
            h.update(data);
            h.hex()
        };
        assert_eq!(hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        // fed in pieces across block boundaries, as a download is
        let mut h = Sha256::new();
        for chunk in vec![b'a'; 1000].chunks(7) {
            h.update(chunk);
        }
        assert_eq!(h.hex(), hex(&[b'a'; 1000]));
    }

    #[test]
    fn registry_strings_end_at_the_first_nul() {
        let wide: Vec<u16> = "C:\\WINDOWS\\system32\0oot%\\system32\0\0".encode_utf16().collect();
        assert_eq!(until_nul(&wide), "C:\\WINDOWS\\system32");
        assert_eq!(until_nul(&[]), "");
    }

    #[test]
    fn only_yt_dlps_own_signature_counts() {
        // the list of a real release; git may have changed its line ends
        let list = include_str!("testdata/yt-dlp-sums").replace("\r\n", "\n");
        let sig = include_bytes!("testdata/yt-dlp-sums.sig");
        assert!(signed_by_ytdlp(list.as_bytes(), sig));
        assert!(!signed_by_ytdlp(list.replacen('a', "b", 1).as_bytes(), sig), "another list");
        for at in 0..sig.len() {
            let mut other = sig.to_vec();
            other[at] ^= 1;
            // neither the length written in the packet nor what it says unsigned is part of what counts
            let counts = !(1..3).contains(&at) && !(38..52).contains(&at);
            assert!(!counts || !signed_by_ytdlp(list.as_bytes(), &other), "byte {at} changed");
            assert!(!signed_by_ytdlp(list.as_bytes(), &sig[..at]), "cut off at {at}");
        }
        // the key is the one its fingerprint names
        let n = BASE64.decode(YTDLP_KEY).unwrap();
        let mut key = vec![4];
        key.extend(1677455406u32.to_be_bytes());
        key.extend([&[1, 16, 0][..], &n, &[0, 17, 1, 0, 1]].concat());
        let packet = [&[0x99][..], &(key.len() as u16).to_be_bytes(), &key].concat();
        let print = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &packet);
        assert_eq!(print.as_ref().iter().map(|b| format!("{b:02X}")).collect::<String>(), "AC0CBBE6848D6A873464AF4E57CF65933B5A7581");
    }

    // Network: cargo test -- --ignored newest_yt_dlp_is_signed
    #[test]
    #[ignore]
    fn newest_yt_dlp_is_signed() {
        let (url, sums, _) = source("yt-dlp").unwrap();
        assert!(expected_hash(&published("yt-dlp", sums).unwrap(), url.rsplit('/').next().unwrap()).is_some());
    }

    #[test]
    fn checksum_lists_in_every_format() {
        let sums = "622ed48023cac1daa52a3bf3a6ac38f03514de214b5f0fa069389fd0f6d17e5c  yt-dlp.exe\n249ddb058234276bc449b9cd9492aad9f133bda5923c61a9e39983ae114ef17d  yt-dlp_linux\n";
        assert_eq!(expected_hash(sums, "yt-dlp_linux").unwrap(), "249ddb058234276bc449b9cd9492aad9f133bda5923c61a9e39983ae114ef17d");
        let deno = "\r\nAlgorithm : SHA256\r\nHash      : CBA84B26E0DF5AE7F74FC66B86A95B866872A86292EBD84FA1E959927EDD93BF\r\nPath      : C:\\a\\deno.zip\r\n";
        assert_eq!(expected_hash(deno, "deno-x86_64-pc-windows-msvc.zip").unwrap(), "cba84b26e0df5ae7f74fc66b86a95b866872a86292ebd84fa1e959927edd93bf");
        let gyan = "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd";
        assert_eq!(expected_hash(gyan, "ffmpeg-release-essentials.zip").unwrap(), gyan);
        assert_eq!(expected_hash("no hashes here", "x"), None);
    }

    // Downloads about 150 to 200 MB into Sonavelt's real folder; run with `cargo test -- --ignored installs_every_tool`
    // (set XDG_DATA_HOME on Linux to try it in a scratch folder).
    #[test]
    #[ignore]
    fn installs_every_tool() {
        for name in NEEDED {
            install(name, &AtomicU32::new(0)).unwrap();
            let path = bin_dir().join(exe(name));
            assert_eq!(find(name).as_deref(), Some(path.as_path()));
            let out = std::process::Command::new(&path).arg(if name == "ffmpeg" { "-version" } else { "--version" }).output().unwrap();
            assert!(out.status.success(), "{name} doesn't run");
        }
        let https = crate::sources::tool("ffmpeg")
            .args(["-v", "error", "-t", "1", "-i", "https://ice1.somafm.com/groovesalad-128-mp3", "-f", "null", "-"])
            .output()
            .unwrap();
        assert!(https.status.success(), "ffmpeg can't open https: {}", String::from_utf8_lossy(&https.stderr));
    }

    // Downloads yt-dlp into Sonavelt's folder: only with a scratch one,
    // `XDG_DATA_HOME=$(mktemp -d) cargo test -- --ignored replaces_an_old_ytdlp`
    #[test]
    #[ignore]
    fn replaces_an_old_ytdlp() {
        let ours = bin_dir().join(exe("yt-dlp"));
        if ours.exists() {
            return; // a real copy: not ours to break
        }
        assert_eq!(refresh_ytdlp(), Ok(false), "nothing to refresh when Sonavelt didn't download it");
        std::fs::create_dir_all(bin_dir()).unwrap();
        std::fs::write(&ours, "an old one").unwrap();
        assert_eq!(refresh_ytdlp(), Ok(true));
        assert!(std::process::Command::new(&ours).arg("--version").output().unwrap().status.success());
        assert_eq!(refresh_ytdlp(), Ok(false), "looked at a moment ago");
        std::fs::remove_file(bin_dir().join("yt-dlp.checked")).unwrap();
        assert_eq!(refresh_ytdlp(), Ok(false), "already the newest");
        let _ = std::fs::remove_file(ours);
    }

    #[test]
    fn one_file_out_of_a_zip() {
        // a zip with a stored and a deflated file, written by hand
        fn zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
            let (mut out, mut cd) = (vec![], vec![]);
            for (name, data, deflate) in files {
                let body = if *deflate {
                    let mut e = flate2::write::DeflateEncoder::new(vec![], flate2::Compression::default());
                    e.write_all(data).unwrap();
                    e.finish().unwrap()
                } else {
                    data.to_vec()
                };
                let method: u16 = if *deflate { 8 } else { 0 };
                let at = out.len() as u32;
                out.extend([0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0]);
                out.extend(method.to_le_bytes());
                out.extend([0u8; 16]); // time, crc and sizes: left out, as with data descriptors
                out.extend((name.len() as u16).to_le_bytes());
                out.extend([0, 0]);
                out.extend(name.as_bytes());
                out.extend(&body);
                cd.extend([0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
                cd.extend(method.to_le_bytes());
                cd.extend([0u8; 8]);
                cd.extend((body.len() as u32).to_le_bytes());
                cd.extend((data.len() as u32).to_le_bytes());
                cd.extend((name.len() as u16).to_le_bytes());
                cd.extend([0u8; 12]);
                cd.extend(at.to_le_bytes());
                cd.extend(name.as_bytes());
            }
            let cd_at = out.len() as u32;
            out.extend(&cd);
            out.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
            out.extend((files.len() as u16).to_le_bytes());
            out.extend((files.len() as u16).to_le_bytes());
            out.extend((cd.len() as u32).to_le_bytes());
            out.extend(cd_at.to_le_bytes());
            out.extend([0, 0]);
            out
        }
        let dir = std::env::temp_dir().join(format!("sonavelt-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.zip");
        let big = b"ffmpeg ".repeat(5000);
        std::fs::write(&path, zip(&[("ffmpeg-x/LICENSE.txt", b"license", false), ("ffmpeg-x/bin/ffmpeg.exe", &big, true), ("deno.exe", b"deno", false)]))
            .unwrap();
        assert_eq!(unzip_one(&path, "/bin/ffmpeg.exe").unwrap(), big);
        assert_eq!(unzip_one(&path, "deno.exe").unwrap(), b"deno");
        assert!(unzip_one(&path, "/bin/ffprobe.exe").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_hangs_or_fails_does_not_pass_the_probe() {
        assert!(runs_within(Path::new("true"), &[], Duration::from_secs(5)));
        assert!(!runs_within(Path::new("false"), &[], Duration::from_secs(5)));
        assert!(!runs_within(Path::new("/no/such/program"), &[], Duration::from_secs(5)));
        let started = Instant::now();
        assert!(!runs_within(Path::new("sleep"), &["30"], Duration::from_millis(200)));
        assert!(started.elapsed() < Duration::from_secs(10), "a hung program is killed at the limit");
    }
}

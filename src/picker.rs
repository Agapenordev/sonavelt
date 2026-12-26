//! The desktop's own "open file" dialog: the XDG portal on Linux, the common dialog on Windows, "choose file" on macOS.

use std::path::PathBuf;

/// Ask for a picture. None when cancelled or when there is no dialog to ask with.
/// Blocks until the dialog closes: call it from a worker thread.
pub fn image() -> Option<PathBuf> {
    file("Choose a profile picture", "Pictures", &["png", "jpg", "jpeg", "webp"])
}

/// Ask for a file of one of these kinds.
pub fn file(title: &str, kind: &str, extensions: &[&str]) -> Option<PathBuf> {
    imp::file(title, kind, extensions)
}

#[cfg(target_os = "linux")]
mod imp {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    pub fn file(title: &str, kind: &str, extensions: &[&str]) -> Option<PathBuf> {
        let conn = zbus::blocking::Connection::session().ok()?;
        let token = format!("sonavelt{}", std::process::id());
        let sender = conn.unique_name()?.trim_start_matches(':').replace('.', "_");
        let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
        let request = zbus::blocking::Proxy::new(&conn, "org.freedesktop.portal.Desktop", path, "org.freedesktop.portal.Request").ok()?;
        // listen before asking, or an answer that comes quickly is missed
        let mut answers = request.receive_signal("Response").ok()?;
        let chooser =
            zbus::blocking::Proxy::new(&conn, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser")
                .ok()?;
        let filter = (kind, extensions.iter().map(|e| (0u32, format!("*.{e}"))).collect::<Vec<_>>());
        let mut options: HashMap<&str, Value> = HashMap::new();
        options.insert("handle_token", Value::from(token.as_str()));
        options.insert("filters", Value::from(vec![filter.clone()]));
        options.insert("current_filter", Value::from(filter));
        let _: OwnedObjectPath = chooser.call("OpenFile", &("", title, options)).ok()?;
        let answer = answers.next()?;
        let (code, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize().ok()?;
        if code != 0 {
            return None; // cancelled
        }
        let uris: Vec<String> = results.get("uris")?.try_clone().ok()?.try_into().ok()?;
        uris.first().and_then(|u| super::file_path(u))
    }
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;

    pub fn file(title: &str, kind: &str, extensions: &[&str]) -> Option<PathBuf> {
        let patterns = extensions.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; \
            $d.Title = '{title}'; $d.Filter = '{kind}|{patterns}'; if ($d.ShowDialog() -eq 'OK') {{ $d.FileName }}"
        );
        let out = crate::sources::tool("powershell").args(["-NoProfile", "-STA", "-Command", &script]).output().ok()?;
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!path.is_empty()).then(|| PathBuf::from(path))
    }
}

/// macOS asks through its own script runner. The words go in as arguments, never as script.
#[cfg(target_os = "macos")]
mod imp {
    const ASK: &str = "on run {title, kinds}
        set AppleScript's text item delimiters to {\",\"}
        tell me to activate
        POSIX path of (choose file with prompt title of type (text items of kinds))
    end run";

    pub fn file(title: &str, _: &str, extensions: &[&str]) -> Option<std::path::PathBuf> {
        let out = std::process::Command::new("/usr/bin/osascript").args(["-e", ASK, title, &extensions.join(",")]).output().ok()?;
        let path = String::from_utf8(out.stdout).ok()?;
        out.status.success().then(|| path.trim_end_matches('\n').into())
    }
}

/// The path in a `file://` address, with its %-escapes decoded.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn file_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let mut it = rest.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = [it.next()?, it.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_addresses_become_paths() {
        assert_eq!(file_path("file:///home/me/My%20Pictures/caf%C3%A9.png"), Some(PathBuf::from("/home/me/My Pictures/café.png")));
        assert_eq!(file_path("https://example.com/a.png"), None);
    }
}

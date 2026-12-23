//! One running Sonavelt at a time: two would save over each other's library. A second launch shows the first one's
//! window instead.

use crate::tray::TrayCmd;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// This copy is quitting for an updated one, which waits for it instead of handing over.
pub static LEAVING: AtomicBool = AtomicBool::new(false);

/// Held while Sonavelt runs. Empty where files can't be locked.
pub struct Claim(#[allow(dead_code)] Option<File>);

fn ask(dir: &Path) -> PathBuf {
    dir.join("show")
}

/// None when another copy is running and was asked to show itself. One that doesn't answer in three seconds hangs, so
/// this one starts anyway.
pub fn claim(dir: &Path) -> Option<Claim> {
    let _ = std::fs::create_dir_all(dir);
    let Ok(file) = File::create(dir.join("running.lock")) else { return Some(Claim(None)) };
    for n in 0..30 {
        if !matches!(file.try_lock(), Err(TryLockError::WouldBlock)) {
            break;
        }
        if n == 0 {
            let _ = std::fs::write(ask(dir), "");
        } else if !ask(dir).exists() {
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(ask(dir));
    Some(Claim(Some(file)))
}

/// Shows the window when a second launch asks for it.
pub fn answer(dir: PathBuf, tx: Sender<TrayCmd>) {
    std::thread::spawn(move || {
        loop {
            if !LEAVING.load(Relaxed) && std::fs::remove_file(ask(&dir)).is_ok() && tx.send(TrayCmd::Show).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_second_launch_shows_the_first_and_leaves() {
        let dir = std::env::temp_dir().join(format!("sonavelt-single-{}", std::process::id()));
        let first = super::claim(&dir).expect("nothing else runs");
        let (tx, rx) = std::sync::mpsc::channel();
        super::answer(dir.clone(), tx);
        assert!(super::claim(&dir).is_none());
        assert!(matches!(rx.recv_timeout(std::time::Duration::from_secs(2)), Ok(crate::tray::TrayCmd::Show)));
        drop(first);
        assert!(super::claim(&dir).is_some(), "free again once the first has quit");
        let _ = std::fs::remove_dir_all(dir);
    }
}

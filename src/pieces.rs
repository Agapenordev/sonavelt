//! A video's address asked for in pieces, for an ffmpeg that can't do that itself (before 8.1): it reads from an address
//! on this computer, and what it reads there is fetched piece by piece.

use crate::sources;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread;
use std::time::Duration;

/// Bytes asked for at a time.
pub const PIECE: u64 = 4_000_000;

/// Serves one address until dropped.
pub struct Pieces {
    addr: SocketAddr,
    over: Arc<AtomicBool>,
}

impl Drop for Pieces {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
        // it waits for the next connection: this one ends it
        let _ = TcpStream::connect(self.addr);
    }
}

impl Pieces {
    pub fn of(url: &str) -> Option<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
        let addr = listener.local_addr().ok()?;
        let over = Arc::new(AtomicBool::new(false));
        let (done, url) = (over.clone(), url.to_owned());
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { break };
                if done.load(Relaxed) {
                    break;
                }
                // a jump opens the next connection while the last one may still wait for its piece
                let url = url.clone();
                thread::spawn(move || serve(conn, &url));
            }
        });
        Some(Self { addr, over })
    }

    pub fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }
}

/// Answers one request with everything from where it starts, until it's all sent or the reader is gone.
fn serve(mut conn: TcpStream, url: &str) -> Option<()> {
    conn.set_read_timeout(Some(Duration::from_secs(8))).ok()?;
    let mut at = 0;
    for line in BufReader::new(conn.try_clone().ok()?.take(16 * 1024)).lines() {
        let line = line.ok()?.to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(range) = line.strip_prefix("range: bytes=") {
            at = range.split('-').next()?.trim().parse().ok()?;
        }
    }
    let mut total = None;
    let mut buf = vec![0; 64 * 1024];
    while total.is_none_or(|t| at < t) {
        let (mut body, length) = match piece(url, at) {
            Ok(p) => p,
            Err(code) if total.is_none() => {
                write!(conn, "HTTP/1.1 {code} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok()?;
                return None;
            }
            Err(_) => return None,
        };
        if total.is_none() {
            let (last, left) = (length.checked_sub(1)?, length.checked_sub(at)?);
            write!(
                conn,
                "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {at}-{last}/{length}\r\nContent-Length: {left}\r\nConnection: close\r\n\r\n"
            )
            .ok()?;
            total = Some(length);
        }
        let from = at;
        // one that breaks off goes on with a piece from there
        while let Ok(n @ 1..) = body.read(&mut buf) {
            conn.write_all(&buf[..n]).ok()?;
            at += n as u64;
        }
        if at == from {
            return None;
        }
    }
    Some(())
}

/// The piece that starts at `from`, and how long the whole is. The status it was refused with otherwise.
fn piece(url: &str, from: u64) -> Result<(Box<dyn Read + Send + Sync>, u64), u16> {
    let answer = sources::MEDIA.get(url).set("Range", &format!("bytes={from}-{}", from + PIECE - 1)).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => code,
        ureq::Error::Transport(_) => 502,
    })?;
    let length = answer.header("Content-Range").and_then(|r| r.rsplit_once('/')?.1.parse().ok()).filter(|_| answer.status() == 206).ok_or(502u16)?;
    Ok((answer.into_reader(), length))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn a_whole_address_is_fetched_in_pieces() {
        let data: Arc<Vec<u8>> = Arc::new((0..PIECE as usize * 2 + 1000).map(|i| (i % 251) as u8).collect());
        let asked: Arc<Mutex<Vec<(usize, usize)>>> = Arc::default();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let there = format!("http://{}", server.local_addr().unwrap());
        let (bytes, log) = (data.clone(), asked.clone());
        thread::spawn(move || {
            for conn in server.incoming() {
                let mut conn = conn.unwrap();
                let head: Vec<String> = BufReader::new(conn.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                if head[0].contains("/refused") {
                    let _ = conn.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let range = head.iter().find_map(|l| l.strip_prefix("Range: bytes=")).unwrap();
                let (from, last) = range.split_once('-').unwrap();
                let (from, last): (usize, usize) = (from.parse().unwrap(), last.parse().expect("an open end is slow"));
                let end = (last + 1).min(bytes.len());
                log.lock().unwrap().push((from, last));
                let (length, total) = (end - from, bytes.len());
                let _ = write!(conn, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{total}\r\nContent-Length: {length}\r\n\r\n", end - 1);
                // the second one breaks off halfway
                let sent = if log.lock().unwrap().len() == 2 { length / 2 } else { length };
                let _ = conn.write_all(&bytes[from..from + sent]);
            }
        });
        let all = Pieces::of(&format!("{there}/video")).unwrap();
        let answer = ureq::get(&all.url()).set("Range", "bytes=5-").call().unwrap();
        assert_eq!(answer.header("Content-Range"), Some(format!("bytes 5-{}/{}", data.len() - 1, data.len()).as_str()));
        let mut got = vec![];
        answer.into_reader().read_to_end(&mut got).unwrap();
        assert!(got == data[5..], "{} of {} bytes", got.len(), data.len() - 5);
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert!(asked.iter().all(|(from, last)| last - from < PIECE as usize), "{asked:?}");

        let refused = Pieces::of(&format!("{there}/refused")).unwrap();
        assert!(matches!(ureq::get(&refused.url()).call(), Err(ureq::Error::Status(403, _))));
        let addr = refused.addr;
        drop(refused);
        let gone = (0..100).any(|_| {
            thread::sleep(Duration::from_millis(10));
            TcpStream::connect(addr).is_err()
        });
        assert!(gone, "still listening");
    }
}

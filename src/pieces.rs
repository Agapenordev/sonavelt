//! A video's address asked for in pieces, ahead of ffmpeg: it reads from an address on this computer, and what it reads there is fetched
//! piece by piece. YouTube sends an open-ended download little faster than it plays, and one asked for in pieces at full speed: the
//! difference between a jump taking half a second or five.

use crate::sources;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

/// Bytes asked for at a time.
const PIECE: u64 = 4_000_000;
/// Kept ready for ffmpeg, which holds next to nothing itself: 16 MB, some 20 seconds at 1080p and more below it. The sound has 8 seconds, so a
/// connection that's gone for a moment stopped only the picture.
const BLOCK: usize = 64 * 1024;
const AHEAD: usize = 16 * 1024 * 1024 / BLOCK;
/// How long a lost connection is asked again.
const LOST: Duration = Duration::from_secs(20);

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
    let (body, length) = match piece(url, at) {
        Ok(p) => p,
        Err(code) => {
            write!(conn, "HTTP/1.1 {code} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok()?;
            return None;
        }
    };
    let (last, left) = (length.checked_sub(1)?, length.checked_sub(at)?);
    write!(
        conn,
        "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {at}-{last}/{length}\r\nContent-Length: {left}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let (to, blocks) = sync_channel(AHEAD);
    let url = url.to_owned();
    thread::spawn(move || fetch(&url, at, length, body, &to));
    for block in blocks {
        conn.write_all(&block).ok()?;
    }
    Some(())
}

/// Reads from `at` to the end at `length`, until it's refused, the connection stays lost or nobody takes it anymore.
fn fetch(url: &str, mut at: u64, length: u64, mut body: Body, to: &SyncSender<Vec<u8>>) -> Option<()> {
    let mut got = Instant::now();
    loop {
        // one that breaks off goes on with a piece from there
        loop {
            let mut block = Vec::with_capacity(BLOCK);
            let _ = body.by_ref().take(BLOCK as u64).read_to_end(&mut block);
            if block.is_empty() {
                break;
            }
            at += block.len() as u64;
            to.send(block).ok()?;
            got = Instant::now();
        }
        if at >= length {
            return Some(());
        }
        // also after an answer without anything in it
        if got.elapsed() > Duration::from_millis(500) {
            thread::sleep(Duration::from_millis(500));
        }
        body = match piece(url, at) {
            Ok(p) => p.0,
            Err(UNREACHED) if got.elapsed() < LOST => Box::new(std::io::empty()),
            Err(_) => return None,
        };
    }
}

type Body = Box<dyn Read + Send + Sync>;
/// What stands for no answer at all.
const UNREACHED: u16 = 502;

/// The piece that starts at `from`, and how long the whole is. The status it was refused with otherwise.
fn piece(url: &str, from: u64) -> Result<(Body, u64), u16> {
    let answer = sources::MEDIA.get(url).set("Range", &format!("bytes={from}-{}", from + PIECE - 1)).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => code,
        ureq::Error::Transport(_) => UNREACHED,
    })?;
    let length = answer.header("Content-Range").and_then(|r| r.rsplit_once('/')?.1.parse().ok()).filter(|_| answer.status() == 206).ok_or(UNREACHED)?;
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

    #[test]
    fn it_reads_ahead_and_asks_again_for_a_piece_that_was_lost() {
        let length = PIECE as usize * 3;
        let asked: Arc<Mutex<Vec<usize>>> = Arc::default();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/video", server.local_addr().unwrap());
        let log = asked.clone();
        thread::spawn(move || {
            for conn in server.incoming() {
                let mut conn = conn.unwrap();
                let head: Vec<String> = BufReader::new(conn.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let from: usize = head.iter().find_map(|l| l.strip_prefix("Range: bytes=")?.split('-').next()?.parse().ok()).unwrap();
                log.lock().unwrap().push(from);
                // the connection is gone the first time it asks for the second piece
                if log.lock().unwrap().len() == 2 {
                    continue;
                }
                let end = (from + PIECE as usize).min(length);
                let _ =
                    write!(conn, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{length}\r\nContent-Length: {}\r\n\r\n", end - 1, end - from);
                let _ = conn.write_all(&vec![7; end - from]);
            }
        });
        let all = Pieces::of(&url).unwrap();
        let mut body = ureq::get(&all.url()).call().unwrap().into_reader();
        // ffmpeg has all it can take for now: the rest is fetched meanwhile
        let piece = PIECE as usize;
        let ahead = (0..500).any(|_| {
            thread::sleep(Duration::from_millis(10));
            *asked.lock().unwrap() == [0, piece, piece, 2 * piece]
        });
        assert!(ahead, "{:?}", asked.lock().unwrap());
        let mut got = vec![];
        body.read_to_end(&mut got).unwrap();
        assert_eq!(got.len(), length);
    }
}

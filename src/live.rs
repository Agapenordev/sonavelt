//! A stream that's live, handed to ffmpeg piece by piece. ffmpeg can follow one itself, but asks for the whole list of
//! pieces again with every new one, and that list can hold an hour: megabytes a second, and a picture that stutters.

use crate::sources::MEDIA;
use std::io::{Read, Write};
use std::process::ChildStdin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread;
use std::time::Duration;

/// Seconds after which a broadcast's clock starts over: 33 bits of 90,000 a second.
const CLOCK: f64 = 95443.717689;
/// Seconds kept between the newest piece there is and what's playing, so one that comes late isn't noticed.
const BEHIND: f64 = 10.0;

/// Feeds one stream until it's over, its reader is gone or this is dropped.
pub struct Feed(Arc<AtomicBool>);

impl Drop for Feed {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

struct Piece {
    time: Option<f64>,
    long: f64,
    bytes: Vec<u8>,
}

/// `list` from the broadcast's second `from` on, or from what's happening now. `aired` hears of each piece before it's
/// handed over: when it was broadcast and how long it is.
pub fn feed(list: &str, from: Option<f64>, to: ChildStdin, aired: impl FnMut(f64, f64) + Send + 'static) -> Feed {
    let over = Arc::new(AtomicBool::new(false));
    let (stop, list) = (over.clone(), list.to_owned());
    thread::spawn(move || load(&list, from, &stop, to, aired));
    Feed(over)
}

fn load(address: &str, from: Option<f64>, stop: &AtomicBool, mut to: ChildStdin, mut aired: impl FnMut(f64, f64) + Send + 'static) -> Option<()> {
    let mut list = List::ask(address)?;
    let mut next = list.first + list.start() as u64;
    let mut found = from.is_none();
    let long = list.pieces.first()?.0;
    let (send, pieces) = sync_channel::<Piece>((BEHIND / long).ceil().clamp(2.0, 10.0) as usize);
    thread::spawn(move || {
        // what's waiting is let go as soon as nobody reads
        for p in pieces {
            if let Some(time) = p.time {
                aired(time, p.long);
            }
            if to.write_all(&p.bytes).is_err() {
                return;
            }
        }
    });
    let (mut missed, mut turns) = (0, 0);
    while !stop.load(Relaxed) {
        // paused for longer than the stream goes back
        next = next.max(list.first);
        let Some((long, url)) = list.pieces.get((next - list.first) as usize) else {
            if list.over {
                return Some(());
            }
            thread::sleep(Duration::from_secs_f64((long / 2.0).clamp(1.5, 2.5)));
            match List::ask(address) {
                Some(l) => (list, missed) = (l, 0),
                None if missed == 4 => return None,
                None => missed += 1,
            }
            continue;
        };
        // where the picture has to begin is only known from the pieces: at most a few are looked into
        let wanted = from.filter(|_| !found && turns < 4);
        match get(url, *long, wanted) {
            Some(Got::Piece(bytes)) => {
                (found, missed) = (true, 0);
                put(&send, stop, Piece { time: time_of(&bytes), long: *long, bytes })?;
                next += 1;
            }
            Some(Got::Off(by)) => {
                turns += 1;
                next = next.saturating_add_signed(by).clamp(list.first, list.first + list.pieces.len() as u64 - 1);
            }
            None if missed < 3 => {
                missed += 1;
                thread::sleep(Duration::from_millis(500));
            }
            // gone for good: the ones after it may not be
            None => {
                (next, missed) = (next + 1, 0);
                list = List::ask(address)?;
            }
        }
    }
    None
}

/// Waits for room, which a paused stream doesn't make for a long time.
fn put(send: &SyncSender<Piece>, stop: &AtomicBool, mut piece: Piece) -> Option<()> {
    use std::sync::mpsc::TrySendError::{Disconnected, Full};
    loop {
        match send.try_send(piece) {
            Ok(()) => return Some(()),
            Err(Full(p)) if !stop.load(Relaxed) => piece = p,
            Err(Full(_) | Disconnected(_)) => return None,
        }
        thread::sleep(Duration::from_millis(50));
    }
}

enum Got {
    Piece(Vec<u8>),
    /// The one wanted is this many pieces further
    Off(i64),
}

/// One piece, or how far off it is when the broadcast's second `wanted` isn't in it.
fn get(url: &str, long: f64, wanted: Option<f64>) -> Option<Got> {
    let mut read = MEDIA.get(url).call().ok()?.into_reader().take(64_000_000);
    let mut bytes = vec![];
    if let Some(wanted) = wanted {
        read.by_ref().take(4096).read_to_end(&mut bytes).ok()?;
        let off = time_of(&bytes).map_or(0, |time| (apart(wanted, time) / long + 0.001).floor() as i64);
        if off != 0 {
            return Some(Got::Off(off));
        }
    }
    read.read_to_end(&mut bytes).ok()?;
    Some(Got::Piece(bytes))
}

/// Seconds from `b` to `a` on a clock that starts over.
fn apart(a: f64, b: f64) -> f64 {
    (a - b + CLOCK / 2.0).rem_euclid(CLOCK) - CLOCK / 2.0
}

/// A second of the broadcast as its pieces write it.
pub fn on_clock(time: f64) -> f64 {
    time.rem_euclid(CLOCK)
}

struct List {
    /// The number of the first piece
    first: u64,
    /// How long each is, and its address
    pieces: Vec<(f64, String)>,
    over: bool,
}

impl List {
    fn ask(address: &str) -> Option<Self> {
        // written out it's a hundred times as much
        let answer = MEDIA.get(address).set("Accept-Encoding", "gzip").call().ok()?;
        let zipped = answer.header("content-encoding") == Some("gzip");
        let (read, mut text) = (answer.into_reader(), String::new());
        let mut read: Box<dyn Read> = if zipped { Box::new(flate2::read::GzDecoder::new(read)) } else { Box::new(read) };
        read.by_ref().take(64_000_000).read_to_string(&mut text).ok()?;
        Self::parse(&text)
    }

    fn parse(text: &str) -> Option<Self> {
        let mut list = List { first: 0, pieces: vec![], over: false };
        let mut long = None;
        for line in text.lines() {
            if let Some(n) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                list.first = n.trim().parse().ok()?;
            } else if let Some(n) = line.strip_prefix("#EXTINF:") {
                long = n.split(',').next()?.parse::<f64>().ok().filter(|n| *n > 0.0);
            } else if line.starts_with("#EXT-X-ENDLIST") {
                list.over = true;
            } else if !line.starts_with('#')
                && let Some(long) = long.take()
            {
                list.pieces.push((long, crate::sources::media(line)?));
            }
        }
        (!list.pieces.is_empty()).then_some(list)
    }

    /// The piece to begin with for what's happening now.
    fn start(&self) -> usize {
        let mut left = 0.0;
        let back = self.pieces.iter().rev().take_while(|p| {
            let more = left < BEHIND;
            left += p.0;
            more
        });
        self.pieces.len().saturating_sub(back.count().max(3))
    }
}

/// When a piece begins, in the broadcast's seconds: from the tag before the sound, or the first time in a picture's packets.
fn time_of(bytes: &[u8]) -> Option<f64> {
    if bytes.starts_with(b"ID3") {
        const OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";
        let head = &bytes[..bytes.len().min(1024)];
        let at = head.windows(OWNER.len()).position(|w| w == OWNER)? + OWNER.len();
        return Some(u64::from_be_bytes(head.get(at..at + 8)?.try_into().ok()?) as f64 / 90_000.0);
    }
    bytes.as_chunks::<188>().0.iter().take_while(|p| p[0] == 0x47).find_map(|p| {
        // a packet that begins something, after what may be filled in before it
        let skip = if p[3] & 0x20 != 0 { 5 + p[4] as usize } else { 4 };
        let b = p.get(skip..).filter(|b| p[1] & 0x40 != 0 && b.len() >= 14 && b.starts_with(&[0, 0, 1]) && b[7] & 0x80 != 0)?;
        let n = |i: usize| b[i] as u64;
        Some(((n(9) >> 1 & 7) << 30 | n(10) << 22 | (n(11) >> 1) << 15 | n(12) << 7 | n(13) >> 1) as f64 / 90_000.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(long: f64, n: usize) -> List {
        List { first: 100, pieces: vec![(long, String::new()); n], over: false }
    }

    #[test]
    fn a_stream_begins_ten_seconds_back_and_never_with_the_newest_pieces() {
        assert_eq!(list(5.0, 720).start(), 717);
        assert_eq!(list(2.0, 450).start(), 445);
        assert_eq!(list(1.0, 3600).start(), 3590);
        assert_eq!(list(1.0, 4).start(), 0);
    }

    #[test]
    fn a_list_is_read_with_its_numbers() {
        let piece = |n: u32| format!("#EXTINF:0.966666,\nhttps://rr2.googlevideo.com/videoplayback/sq/{n}/seg.ts\n");
        let text = format!("#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXT-X-MEDIA-SEQUENCE:866\n{}#EXT-X-DISCONTINUITY\n{}", piece(866), piece(867));
        let l = List::parse(&text).unwrap();
        assert_eq!((l.first, l.pieces.len(), l.pieces[1].0, l.over), (866, 2, 0.966666, false));
        assert!(l.pieces[1].1.contains("/sq/867/"));
        assert!(List::parse(&format!("{text}#EXT-X-ENDLIST")).unwrap().over);
        assert!(List::parse("#EXTINF:1.0,\nhttps://example.com/a.ts").is_none(), "only from YouTube");
    }

    #[test]
    fn a_piece_says_when_it_was_broadcast() {
        let mut sound = b"ID3\x04\0\0\0\0\0\x3fPRIV\0\0\0\x35\0\0com.apple.streaming.transportStreamTimestamp\0".to_vec();
        sound.extend((90_000u64 * 4562).to_be_bytes());
        assert_eq!(time_of(&sound), Some(4562.0));
        // a table first, then a picture after some filling
        let mut table = vec![0x47, 0x40, 0, 0x30];
        table.resize(188, 0xff);
        let t = 90_000u64 * 69_000 + 45_000;
        let mut picture = vec![0x47, 0x41, 0, 0x30, 7, 0x50, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5];
        picture.extend([0x21 | (t >> 29) as u8 & 0x0e, (t >> 22) as u8, (t >> 14) as u8 | 1, (t >> 7) as u8, (t << 1) as u8 | 1]);
        picture.resize(188, 0);
        assert_eq!(time_of(&[table, picture].concat()), Some(69_000.5));
        assert_eq!(time_of(b"<html>"), None);
    }

    #[test]
    fn times_are_told_apart_over_the_start_of_the_clock() {
        assert!((apart(2.0, CLOCK - 3.0) - 5.0).abs() < 0.001);
        assert!((apart(CLOCK - 3.0, 2.0) + 5.0).abs() < 0.001);
    }
}

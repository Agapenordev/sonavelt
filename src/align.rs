//! Lyrics in time with the upload that's playing. LRCLIB's timings follow the album recording; a slowed edit, a lyrics
//! channel's copy or a music video runs at another speed or starts later. So the upload is compared with the recording
//! itself (YouTube Music's copy of it, as long as the lyrics) by when the sound gets louder, and the lyrics are moved
//! and stretched to where the two line up. Done once per song and kept. The Android app's Align.kt does the same.

use crate::library::{Source, Track};
use crate::sources::{self, Lyrics};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

/// One cache writer at a time: two songs can finish their fits together, and each write would drop the other's entry.
static CACHE_WRITE: Mutex<()> = Mutex::new(());

/// Loudness frames per second.
const FPS: usize = 50;
const RATE: usize = 11_025;
/// How much of the recording is compared, in seconds: enough for its opening and first verse.
const WINDOW: f64 = 90.0;
/// Real matches score 0.35 and up, other songs under 0.1.
const MIN_SCORE: f32 = 0.2;
/// How many of the recording's four parts must line up on their own.
const MIN_PARTS: usize = 3;

/// Lyric time in the upload = time in the recording × `ratio` + `offset`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fit {
    pub ratio: f64,
    pub offset: f64,
}

/// Whether the upload may differ from the recording the lyrics were timed to.
pub fn needed(t: &Track, l: &Lyrics) -> bool {
    matches!(t.source, Source::YouTube(_)) && l.length > 0.0 && (sources::speed_edit(&t.title) || t.duration.is_none_or(|d| (d - l.length).abs() > 1.0))
}

/// Where the lyrics fall in this upload; None when no recording of the right length turns up or the two don't line up
/// clearly. Slow (it downloads a minute or two of both): call it off the UI thread.
pub fn lyric_fit(t: &Track, l: &Lyrics) -> Option<Fit> {
    let Source::YouTube(id) = &t.source else { return None };
    let file = dirs::cache_dir()?.join("sonavelt").join("lyric-fit.json");
    let read = || -> HashMap<String, Option<Fit>> { std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() };
    let key = format!("{id}@{:.0}", l.length);
    if let Some(fit) = read().get(&key) {
        return *fit;
    }
    // YouTube refuses a lookup now and then: once more a little later, and if that fails too, on the next play
    let again = |_| {
        std::thread::sleep(std::time::Duration::from_secs(31));
        measure(id, t, l)
    };
    let fit = measure(id, t, l).or_else(again).ok()?;
    let _writing = CACHE_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut saved = read();
    saved.insert(key, fit);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = serde_json::to_vec(&saved).map(|b| write_atomic(&file, &b));
    fit
}

/// Written beside the cache and renamed over it, so a crash mid-write can't leave a truncated file.
fn write_atomic(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, file)
}

fn measure(id: &str, t: &Track, l: &Lyrics) -> Result<Option<Fit>, ()> {
    let Some((rec, rec_url)) = sources::recording(&l.artist, &l.title, l.length)? else { return Ok(None) };
    if rec == id {
        return Ok(Some(Fit { ratio: 1.0, offset: 0.0 }));
    }
    // a speed edit's length says roughly how fast it runs; reverb ringing on at the end makes it a little less
    let guess = t.duration.filter(|_| sources::speed_edit(&t.title)).map(|d| (d / l.length).clamp(0.65, 1.8));
    let up_url = sources::audio_url(id).ok_or(())?;
    // a video may open with up to a minute of something else; an edit starts about when the song does
    let up_secs = guess.map_or(WINDOW + 60.0, |g| WINDOW * g * 1.05 + 20.0);
    let (reference, upload) = std::thread::scope(|s| {
        let reference = s.spawn(|| onsets(&rec_url, WINDOW));
        (reference.join().ok().flatten(), onsets(&up_url, up_secs))
    });
    let (reference, upload) = (reference.ok_or(())?, upload.ok_or(())?);
    Ok(best_fit(&reference, &upload, guess).map(|(ratio, lag)| Fit { ratio, offset: lag as f64 / FPS as f64 }))
}

/// Onset strength (how much louder each 20 ms is than the one before) of the first `secs` seconds of an address.
fn onsets(url: &str, secs: f64) -> Option<Vec<f32>> {
    let mut cmd = sources::tool("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-user_agent", sources::PLAYER_UA, "-rw_timeout", "20000000", "-i", url, "-t", &format!("{secs:.1}")]);
    let out = cmd.args(["-vn", "-ac", "1", "-ar", &RATE.to_string(), "-f", "f32le", "pipe:1"]).output().ok()?;
    onsets_from_pcm(out.status.success(), &out.stdout)
}

/// The onsets of mono f32 PCM at `RATE`. None when the decode failed, since what it left behind is partial and a
/// partial result must not be kept as "no match", or when there is too little to match.
fn onsets_from_pcm(decoded: bool, pcm: &[u8]) -> Option<Vec<f32>> {
    if !decoded {
        return None;
    }
    let hop = RATE / FPS;
    let samples: Vec<f32> = pcm.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let energy: Vec<f32> = samples.chunks_exact(hop).map(|c| (c.iter().map(|x| x * x).sum::<f32>() / hop as f32 + 1e-10).log10()).collect();
    (energy.len() >= 20 * FPS).then(|| (0..energy.len()).map(|i| if i == 0 { 0.0 } else { (energy[i] - energy[i - 1]).max(0.0) }).collect())
}

/// The stretch and shift (in frames) at which the upload's onsets match the recording's, if they clearly do. Without a
/// `guess` at the speed only the shift is looked for; with one, every speed around it: half a percent off is a second
/// by the end of a song.
fn best_fit(reference: &[f32], upload: &[f32], guess: Option<f64>) -> Option<(f64, i32)> {
    let (r, u) = (sharpen(reference), sharpen(upload));
    let f = FPS as i32;
    let best = |ratios: &mut dyn Iterator<Item = f64>, from: i32, to: i32| {
        ratios.filter_map(|x| best_lag(&stretch(&r, x), &u, from, to, 20 * FPS).map(|(lag, score)| (x, lag, score))).max_by(|a, b| a.2.total_cmp(&b.2))
    };
    let (ratio, lag, score) = match guess {
        None => best(&mut std::iter::once(1.0), -10 * f, 60 * f)?,
        Some(g) => {
            let near = best(&mut (0..=40).map(|i| g * 0.93 + i as f64 * 0.0025), -10 * f, 20 * f)?;
            best(&mut (-5..=5).map(|i| near.0 + i as f64 * 0.0005), near.1 - f, near.1 + f)?
        }
    };
    if score < MIN_SCORE {
        return None;
    }
    // music that repeats every bar can match one bar off; then its parts don't agree on where they are
    let whole = stretch(&r, ratio);
    let part = whole.len() / 4;
    let agree = (0..4).filter(|k| {
        let at = (k * part) as i32 + lag;
        best_lag(&whole[k * part..(k + 1) * part], &u, at - 3 * f / 2, at + 3 * f / 2, part * 3 / 4).is_some_and(|(l, _)| (l - at).abs() <= f / 10)
    });
    (agree.count() >= MIN_PARTS).then_some((ratio, lag))
}

/// Onsets against their own half second: a loud passage or reverb's long tails no longer outweigh the beats.
fn sharpen(env: &[f32]) -> Vec<f32> {
    let e: Vec<f32> = env.iter().map(|x| x.sqrt()).collect();
    let half = FPS / 4;
    (0..e.len()).map(|i| e[i] - e[i.saturating_sub(half)..(i + half + 1).min(e.len())].iter().sum::<f32>() / (2 * half + 1) as f32).collect()
}

/// The shift (in frames, positive: the upload starts later) where the two correlate best, and that correlation.
fn best_lag(reference: &[f32], upload: &[f32], from: i32, to: i32, overlap: usize) -> Option<(i32, f32)> {
    let mut best: Option<(i32, f32)> = None;
    for lag in from..=to {
        let (skip, start) = ((-lag).max(0) as usize, lag.max(0) as usize);
        if skip >= reference.len() || start >= upload.len() {
            continue;
        }
        let (a, b) = (&reference[skip..], &upload[start..]);
        if a.len().min(b.len()) < overlap {
            continue;
        }
        let (mut xx, mut yy, mut xy) = (0f32, 0f32, 0f32);
        for (x, y) in a.iter().zip(b) {
            xx += x * x;
            yy += y * y;
            xy += x * y;
        }
        let score = xy / (xx * yy).sqrt();
        if score.is_finite() && best.is_none_or(|b| score > b.1) {
            best = Some((lag, score));
        }
    }
    best
}

/// The frames as they'd be at `ratio` times the length (slowed: longer).
fn stretch(env: &[f32], ratio: f64) -> Vec<f32> {
    let last = env.len().saturating_sub(1);
    (0..(env.len() as f64 * ratio) as usize)
        .map(|i| {
            let x = i as f64 / ratio;
            let (a, f) = ((x as usize).min(last), x.fract() as f32);
            env[a] * (1.0 - f) + env[(a + 1).min(last)] * f
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beats at random moments, like a song's onsets.
    fn song(seed: u32, secs: usize) -> Vec<f32> {
        let mut x = seed;
        let mut next = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 8) as f32 / (1 << 24) as f32
        };
        (0..secs * FPS).map(|_| if next() < 0.16 { next() } else { 0.0 }).collect()
    }

    #[test]
    fn lyrics_line_up_with_the_upload_by_sound() {
        let rec = song(7, 90);
        let intro: Vec<f32> = song(8, 6).iter().map(|x| x * 0.2).collect();
        let quiet = vec![0.0; 30 * FPS];
        assert_eq!(best_fit(&rec, &[&intro[..], &rec, &quiet].concat(), None), Some((1.0, 6 * FPS as i32)));
        // the length says 1.17, the sound 1.15
        let (ratio, lag) = best_fit(&rec, &[&intro[..], &stretch(&rec, 1.15), &quiet].concat(), Some(1.17)).unwrap();
        assert!((ratio - 1.15).abs() <= 0.0005 && lag == 6 * FPS as i32, "{ratio} {lag}");
        assert_eq!(best_fit(&rec, &song(9, 150), None), None);
        assert_eq!(best_fit(&rec, &song(9, 150), Some(1.15)), None);
    }

    #[test]
    fn failed_or_short_decodes_give_no_onsets() {
        let pcm = vec![0u8; 4 * RATE * 21];
        assert!(onsets_from_pcm(true, &pcm).is_some());
        assert!(onsets_from_pcm(false, &pcm).is_none());
        assert!(onsets_from_pcm(true, &pcm[..4 * RATE * 5]).is_none());
    }

    #[test]
    fn cache_writes_replace_the_file_whole() {
        let dir = std::env::temp_dir().join(format!("sonavelt-align-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("lyric-fit.json");
        write_atomic(&file, b"{\"a\":1}").unwrap();
        write_atomic(&file, b"{}").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"{}");
        assert!(!dir.join("lyric-fit.json.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore] // network, ffmpeg, yt-dlp: cargo test -- --ignored slowed_song_live
    fn slowed_song_live() {
        let t = Track {
            title: "poker face - lady gaga ( slowed + reverb + bass boosted )".into(),
            artist: "v e i l".into(),
            source: Source::YouTube("ZP-KMvYzg5s".into()),
            duration: Some(301.0),
            art: None,
            album: None,
        };
        let l = sources::lyrics(&t).unwrap();
        assert!((l.length - 237.0).abs() <= 2.0, "{}", l.length);
        let start = std::time::Instant::now();
        let fit = measure("ZP-KMvYzg5s", &t, &l).unwrap().unwrap();
        println!("{fit:?} in {:?}", start.elapsed());
        let at = l.raw.iter().find(|(_, s)| s.contains("he's been hooked")).unwrap().0 * fit.ratio + fit.offset;
        // heard at 45 to 46 seconds
        assert!((44.5..46.5).contains(&at), "{at}");
    }
}

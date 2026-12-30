//! Video poster frames. The video file lives on disk, never in RAM: FFmpeg
//! reads it, decodes one frame and writes a PNG. Memory stays flat no matter
//! how long the video is.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Pulls the first decodable frame of `video` into a PNG at `out`.
pub fn first_frame(video: &Path, out: &Path) -> Result<PathBuf, String> {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .arg("-i")
        .arg(video)
        .args(["-frames:v", "1", "-f", "image2"])
        .arg(out)
        .status()
        .map_err(|e| format!("ffmpeg not available: {e}"))?;
    if status.success() && out.exists() {
        Ok(out.to_path_buf())
    } else {
        Err(format!("ffmpeg could not read a frame ({status})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_ask_for_the_next_range() {
        assert_eq!(range_header(0).1, format!("bytes=0-{}", CHUNK - 1));
        assert_eq!(range_header(CHUNK).1, format!("bytes={}-{}", CHUNK, 2 * CHUNK - 1));
    }

    #[test]
    fn poster_from_a_generated_clip() {
        // Skips where FFmpeg is not installed, so local `cargo test` needs no extra tools.
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("caius-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let made = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=duration=2:size=320x240:rate=10")
            .args(["-c:v", "mpeg4"])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(made.success());
        let png = first_frame(&clip, &dir.join("poster.png")).unwrap();
        let head = std::fs::read(&png).unwrap();
        assert_eq!(&head[1..4], b"PNG");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Bytes asked for in one range request. Only one chunk is in RAM at a time.
pub const CHUNK: u64 = 1 << 20;

/// The range header for the chunk that starts at `start`.
pub fn range_header(start: u64) -> (String, String) {
    ("range".into(), format!("bytes={}-{}", start, start + CHUNK - 1))
}

/// Copies a video into `out` in chunks, one range request each, so RAM holds one chunk.
/// `first` is signalled once the first chunk is on disk. Returns the bytes written.
/// A server that ignores ranges and sends the whole file in one reply is handled too.
pub fn fetch_to_disk(
    net: &crate::net::Net,
    page: &url::Url,
    video: &url::Url,
    out: &Path,
    first: Option<std::sync::mpsc::Sender<()>>,
) -> Result<u64, String> {
    use std::io::Write;
    let mut file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut start = 0u64;
    let mut first = first;
    loop {
        let send = crate::net::Send { headers: vec![range_header(start)], ..crate::net::Send::get(video.clone()) };
        let got = net.part(page, &send).map_err(|e| e.to_string())?;
        if got.status >= 400 {
            return Err(format!("video answered {}", got.status));
        }
        file.write_all(&got.bytes).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        if let Some(tx) = first.take() {
            let _ = tx.send(());
        }
        let n = got.bytes.len() as u64;
        start += n;
        // A whole-file reply (200) or a short last chunk ends the download.
        if got.status == 200 || n < CHUNK {
            break;
        }
    }
    Ok(start)
}

/// Starts a background download of `video` into `dir` and returns a handle to its poster.
/// The poster is made from the first chunk if that has the frame. Some MP4 files keep their
/// index at the end, so the first chunk has no frame: then the poster is made once the whole
/// file is on disk. The handle resolves to `None` only if no frame can be read at all.
pub fn start(
    net: crate::net::Net,
    page: url::Url,
    video: url::Url,
    dir: PathBuf,
) -> std::thread::JoinHandle<Option<PathBuf>> {
    std::thread::spawn(move || {
        std::fs::create_dir_all(&dir).ok()?;
        let file = dir.join("video.bin");
        let poster = dir.join("poster.png");
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (f2, n2, p2, v2) = (file.clone(), net.clone(), page.clone(), video.clone());
        let download = std::thread::spawn(move || {
            let r = fetch_to_disk(&n2, &p2, &v2, &f2, Some(tx));
            if let Err(e) = &r {
                eprintln!("video download stopped: {e}");
            }
            r
        });
        // Wait until the first chunk is on disk. If the download fails before it, there is no poster.
        if rx.recv().is_ok() && first_frame(&file, &poster).is_ok() {
            return Some(poster);
        }
        // No frame in the first chunk: the index is at the end, so wait for the whole file.
        download.join().ok()?.ok()?;
        first_frame(&file, &poster).ok()
    })
}

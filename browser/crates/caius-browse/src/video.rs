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

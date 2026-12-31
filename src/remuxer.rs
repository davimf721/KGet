//! Lossless media stream remuxer and transmuxer.
//!
//! Merges separate audio and video streams or converts transport stream (.ts)
//! and fragmented MP4 containers into clean MP4/MKV files using direct stream copy
//! (`-c copy`) without quality loss or re-encoding. Video, audio and subtitle
//! tracks are kept; data tracks are not (see [`build_remux_args`]).
//!
//! ffmpeg is found as for yt-dlp ([`crate::ytdlp::locate_ffmpeg`]). Only local
//! files are accepted. ffmpeg writes to a temporary directory next to the
//! destination, which is renamed into place once it succeeded, so a failure
//! never damages an existing file.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type BoxError = Box<dyn Error + Send + Sync>;

/// How much of ffmpeg's error output is kept in the error message.
const STDERR_TAIL_CHARS: usize = 2000;

/// Check if ffmpeg is available.
pub fn is_ffmpeg_available() -> bool {
    crate::ytdlp::locate_ffmpeg().is_some()
}

/// Options controlling stream remuxing.
#[derive(Debug, Clone)]
pub struct RemuxOptions {
    /// Target output format (e.g., "mp4", "mkv", "ts")
    pub target_format: String,
    /// Apply faststart flag for progressive MP4 web streaming
    pub faststart: bool,
    /// Overwrite destination if it already exists
    pub overwrite: bool,
}

impl Default for RemuxOptions {
    fn default() -> Self {
        Self {
            target_format: "mp4".into(),
            faststart: true,
            overwrite: true,
        }
    }
}

/// What [`remux_lossless`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemuxOutcome {
    /// The output was written.
    Written,
    /// The output already existed and `overwrite` is off: left untouched.
    Kept,
}

/// Build ffmpeg command line arguments for lossless stream copy.
pub fn build_remux_args(inputs: &[&Path], output: &Path, options: &RemuxOptions) -> Vec<String> {
    let mut args = vec!["-nostdin".to_string()];
    args.push(if options.overwrite { "-y" } else { "-n" }.to_string());
    for input in inputs {
        args.push("-i".to_string());
        args.push(input.to_string_lossy().into_owned());
    }
    // Keep every video, audio and subtitle track of every input.
    for index in 0..inputs.len() {
        args.push("-map".to_string());
        args.push(index.to_string());
    }
    // Data tracks are left out: the timecode track (`tmcd`) of a camera or
    // phone `.mov` makes ffmpeg fail for mp4 ("Could not find tag for codec
    // none") and for mkv alike. ffmpeg still writes the timecode of an mp4
    // from the metadata of the video track.
    for index in 0..inputs.len() {
        args.push("-map".to_string());
        args.push(format!("-{index}:d"));
    }
    // Lossless direct stream copy
    args.push("-c".to_string());
    args.push("copy".to_string());

    if options.faststart && options.target_format.eq_ignore_ascii_case("mp4") {
        args.push("-movflags".to_string());
        args.push("+faststart".to_string());
    }

    args.push(output.to_string_lossy().into_owned());
    args
}

/// The end of ffmpeg's error output, safe to print.
fn stderr_tail(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let skip = text.chars().count().saturating_sub(STDERR_TAIL_CHARS);
    text.chars()
        .skip(skip)
        // File metadata quoted by ffmpeg is untrusted.
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Local, existing inputs only, none of them the output itself.
fn check_paths(inputs: &[&Path], output: &Path) -> Result<Vec<PathBuf>, BoxError> {
    if inputs.is_empty() {
        return Err("Nothing to remux: no input file".into());
    }
    if output.is_dir() {
        return Err(format!("Output '{}' is a directory", output.display()).into());
    }
    let mut absolute = Vec::with_capacity(inputs.len());
    for input in inputs {
        if input.to_string_lossy().contains("://") {
            return Err("Remuxing takes local files, not URLs: download the file first".into());
        }
        if !input.is_file() {
            return Err(format!("Input file not found: {}", input.display()).into());
        }
        // Compares the files themselves: other spellings (case), hard links
        // and symbolic links are all caught.
        if output.exists() && same_file::is_same_file(input, output)? {
            return Err(format!(
                "Input and output are the same file ('{}'); choose another output with -O",
                input.display()
            )
            .into());
        }
        // An absolute path is never read by ffmpeg as an option or protocol.
        absolute.push(std::path::absolute(input)?);
    }
    Ok(absolute)
}

/// Move the finished file to `output`; `Kept` when it appeared meanwhile and
/// must not be overwritten.
fn publish(finished: &Path, output: &Path, overwrite: bool) -> std::io::Result<RemuxOutcome> {
    if !overwrite {
        // Claims the name atomically; the rename then replaces our empty file.
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Ok(RemuxOutcome::Kept);
            }
            Err(e) => return Err(e),
        }
    }
    if let Err(e) = std::fs::rename(finished, output) {
        if !overwrite {
            let _ = std::fs::remove_file(output);
        }
        return Err(e);
    }
    Ok(RemuxOutcome::Written)
}

/// Remux input media streams into the target container without re-encoding.
///
/// # Errors
///
/// An input is not a local file or is the output itself, ffmpeg is missing or
/// fails (the message ends with its error output), or the output cannot be
/// written. An existing output is left as it was.
pub fn remux_lossless(
    inputs: &[&Path],
    output: &Path,
    options: &RemuxOptions,
) -> Result<RemuxOutcome, BoxError> {
    let inputs = check_paths(inputs, output)?;
    if !options.overwrite && output.exists() {
        return Ok(RemuxOutcome::Kept);
    }
    let binary = crate::ytdlp::locate_ffmpeg().ok_or(
        "ffmpeg was not found in PATH or KGET_FFMPEG_PATH. Install ffmpeg to enable lossless remuxing.",
    )?;

    let output = std::path::absolute(output)?;
    // ffmpeg picks the container from the extension.
    let extension = output
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| options.target_format.clone());
    let parent = output.parent().ok_or("Invalid output path")?;
    // Removed with its content when this function returns.
    let temp = tempfile::Builder::new()
        .prefix(".kget-remux-")
        .tempdir_in(parent)?;
    let partial = temp.path().join(format!("output.{extension}"));

    let inputs: Vec<&Path> = inputs.iter().map(PathBuf::as_path).collect();
    let result = Command::new(binary)
        .args(build_remux_args(&inputs, &partial, options))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()?;

    if !result.status.success() {
        return Err(format!(
            "ffmpeg remux failed with {} (if the container cannot hold one of the tracks, try mkv):\n{}",
            result.status,
            stderr_tail(&result.stderr)
        )
        .into());
    }
    Ok(publish(&partial, &output, options.overwrite)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_input_remux_args() {
        let input = Path::new("input.ts");
        let output = Path::new("output.mp4");
        let opts = RemuxOptions::default();

        let args = build_remux_args(&[input], output, &opts);
        assert_eq!(
            args,
            vec![
                "-nostdin",
                "-y",
                "-i",
                "input.ts",
                "-map",
                "0",
                "-map",
                "-0:d",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                "output.mp4"
            ]
        );
    }

    #[test]
    fn dual_input_video_audio_merging_args() {
        let video = Path::new("video.mp4");
        let audio = Path::new("audio.m4a");
        let output = Path::new("final.mkv");
        let opts = RemuxOptions {
            target_format: "mkv".into(),
            faststart: false,
            overwrite: false,
        };

        let args = build_remux_args(&[video, audio], output, &opts);
        assert_eq!(
            args,
            vec![
                "-nostdin",
                "-n",
                "-i",
                "video.mp4",
                "-i",
                "audio.m4a",
                "-map",
                "0",
                "-map",
                "1",
                "-map",
                "-0:d",
                "-map",
                "-1:d",
                "-c",
                "copy",
                "final.mkv"
            ]
        );
    }

    #[test]
    fn stderr_tail_keeps_the_end_without_control_characters() {
        let mut long = vec![b'x'; 10_000];
        long.extend_from_slice(b"\x1b[31mboom\n");
        let tail = stderr_tail(&long);
        assert!(tail.ends_with("[31mboom") && !tail.contains('\x1b'));
        assert!(tail.len() <= STDERR_TAIL_CHARS);
    }
}

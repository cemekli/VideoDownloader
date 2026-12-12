//! Short clips: one stretch of a local video, re-encoded to MP4 (SPEC §7.8
//! SHO-03, SHO-05, SHO-06, §14.1 "Kodlama"; STATE.md F9.1; ADR-0040).
//!
//! The rest of VideoVault never encodes video (ADR-0006). A short must be
//! encoded because it is cropped or reframed, so this module picks the
//! encoder by what the build and the platform allow:
//!
//! - Windows: Media Foundation (`h264_mf`, `aac_mf`), the encoders Windows
//!   ships and licenses itself. The pinned LGPL build has them.
//! - Elsewhere (Linux CI and development only; not a release target):
//!   `libopenh264` and FFmpeg's own `aac`, so the same graph is tested.
//!
//! The filter graph is built here from typed numbers only. No user text
//! goes into it; the output size is computed in Rust so the graph has no
//! expressions that depend on the input. `gblur` is used for the blurred
//! background because `boxblur` is GPL-only and not in the build.

use crate::args::{file_arg, ArgsError, COMMON, INPUT};
use std::ffi::OsString;
use std::path::Path;

/// Shortest and longest clip (SHO-03).
pub const MIN_MS: i64 = 5_000;
pub const MAX_MS: i64 = 180_000;
/// The 9:16 frame a short is made for (SHO-05). Smaller sources are not
/// scaled up.
pub const VERTICAL_WIDTH: u32 = 1080;
pub const VERTICAL_HEIGHT: u32 = 1920;
/// The longest side of an "original ratio" clip.
pub const MAX_SIDE: u32 = 1920;

/// Output side after the filter graph, before the encoder (fixed flags; see
/// `tests/fixtures/ffmpeg/args.json` `shortOutput`). `-progress pipe:1`
/// prints `out_time_us=` lines that [`parse_progress`] reads; `-n` never
/// overwrites.
pub const SHORT_OUTPUT: &[&str] = &[
    "-map",
    "[v]",
    "-map",
    "0:a:0?",
    "-sn",
    "-dn",
    "-movflags",
    "+faststart",
    "-progress",
    "pipe:1",
    "-nostats",
    "-protocol_whitelist",
    "file",
    "-f",
    "mp4",
    "-n",
];

/// How the picture is placed in the clip (SHO-05).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// The source ratio, scaled down to [`MAX_SIDE`] at most.
    Original,
    /// 9:16, the middle of the picture.
    Center,
    /// 9:16, the whole picture over a blurred, filled copy of itself.
    Blur,
    /// 9:16, the crop window placed by the user: 0 = left (or top for a
    /// source taller than 9:16), 1000 = right (or bottom).
    Manual { pos_milli: u16 },
}

/// The H.264 + AAC encoders a clip may use (DEC-18, ADR-0040).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    /// Windows Media Foundation: `h264_mf` + `aac_mf`.
    MediaFoundation,
    /// `libopenh264` + FFmpeg's `aac`: tests and development off Windows.
    OpenH264,
}

impl Encoder {
    /// The encoder of this platform.
    pub fn platform() -> Encoder {
        if cfg!(windows) {
            Encoder::MediaFoundation
        } else {
            Encoder::OpenH264
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Encoder::MediaFoundation => "mf",
            Encoder::OpenH264 => "openh264",
        }
    }

    pub fn parse(s: &str) -> Option<Encoder> {
        match s {
            "mf" => Some(Encoder::MediaFoundation),
            "openh264" => Some(Encoder::OpenH264),
            _ => None,
        }
    }

    /// Encoder flags, picked so both encoders get the same picture format
    /// and the same audio (48 kHz stereo; `aac_mf` takes no other rates).
    pub fn flags(self, video_kbps: u32) -> Vec<String> {
        let b = format!("{video_kbps}k");
        match self {
            Encoder::MediaFoundation => vec![
                "-c:v".into(),
                "h264_mf".into(),
                "-b:v".into(),
                b,
                "-pix_fmt".into(),
                "nv12".into(),
                "-c:a".into(),
                "aac_mf".into(),
                "-b:a".into(),
                "160k".into(),
                "-ar".into(),
                "48000".into(),
                "-ac".into(),
                "2".into(),
            ],
            Encoder::OpenH264 => vec![
                "-c:v".into(),
                "libopenh264".into(),
                "-b:v".into(),
                b,
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-c:a".into(),
                "aac".into(),
                "-b:a".into(),
                "160k".into(),
                "-ar".into(),
                "48000".into(),
                "-ac".into(),
                "2".into(),
            ],
        }
    }
}

/// One clip to encode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortRender {
    pub start_ms: i64,
    pub end_ms: i64,
    /// The source picture size (ffprobe's, as stored on the asset).
    pub src_width: u32,
    pub src_height: u32,
    pub framing: Framing,
    pub encoder: Encoder,
    /// Burn in [`crate::ass::CAPTIONS_FILE`] with the font in
    /// [`crate::ass::FONTS_DIR`]; ffmpeg must run in the folder that holds
    /// them (F9.3, SHO-08).
    pub captions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortError {
    NotAbsolute,
    /// Shorter than [`MIN_MS`], longer than [`MAX_MS`], or negative.
    BadRange,
    /// The source has no usable picture size.
    BadSize,
}

impl From<ArgsError> for ShortError {
    fn from(_: ArgsError) -> Self {
        ShortError::NotAbsolute
    }
}

/// Checks a clip range (SHO-03). `duration_ms` is the source's, when known.
pub fn check_range(start_ms: i64, end_ms: i64, duration_ms: Option<i64>) -> Result<(), ShortError> {
    let len = end_ms - start_ms;
    if start_ms < 0 || !(MIN_MS..=MAX_MS).contains(&len) {
        return Err(ShortError::BadRange);
    }
    // A few ms past the end is the source's rounding, not a bad range.
    if duration_ms.is_some_and(|d| end_ms > d + 50) {
        return Err(ShortError::BadRange);
    }
    Ok(())
}

fn even(v: u32) -> u32 {
    (v / 2 * 2).max(2)
}

/// The output picture size of a clip.
pub fn output_size(r: &ShortRender) -> (u32, u32) {
    let (w, h) = (r.src_width.max(2), r.src_height.max(2));
    match r.framing {
        Framing::Original => {
            let long = w.max(h);
            if long <= MAX_SIDE {
                (even(w), even(h))
            } else if w >= h {
                (
                    MAX_SIDE,
                    even((h as u64 * MAX_SIDE as u64 / w as u64) as u32),
                )
            } else {
                (
                    even((w as u64 * MAX_SIDE as u64 / h as u64) as u32),
                    MAX_SIDE,
                )
            }
        }
        Framing::Blur => vertical(even(w.min(VERTICAL_WIDTH))),
        Framing::Center | Framing::Manual { .. } => {
            let (cw, _) = crop_window(w, h);
            vertical(even(cw.min(VERTICAL_WIDTH)))
        }
    }
}

/// A 9:16 frame `width` wide.
fn vertical(width: u32) -> (u32, u32) {
    let h = (width as u64 * 16 / 9) as u32;
    (width, even(h.min(VERTICAL_HEIGHT)))
}

/// The largest 9:16 window inside a `w`×`h` picture.
fn crop_window(w: u32, h: u32) -> (u32, u32) {
    // w/h > 9/16  ⇔  16w > 9h: wider than 9:16, the height is kept.
    if 16 * w as u64 > 9 * h as u64 {
        (even((h as u64 * 9 / 16) as u32), even(h))
    } else {
        (even(w), even((w as u64 * 16 / 9) as u32))
    }
}

/// The `-filter_complex` graph of a clip: input `[0:v:0]`, output `[v]`.
pub fn filter(r: &ShortRender) -> String {
    let (w, h) = (r.src_width.max(2), r.src_height.max(2));
    let (ow, oh) = output_size(r);
    // Captions go on last, on the final picture, so their size is in
    // output pixels (the ASS file's PlayRes is the output size).
    let subs = format!(
        "setsar=1,subtitles=filename={}:fontsdir={}",
        crate::ass::CAPTIONS_FILE,
        crate::ass::FONTS_DIR
    );
    let tail = if r.captions {
        subs.as_str()
    } else {
        "setsar=1"
    };
    match r.framing {
        Framing::Original => format!("[0:v:0]scale=w={ow}:h={oh},{tail}[v]"),
        Framing::Center | Framing::Manual { .. } => {
            let (cw, ch) = crop_window(w, h);
            let pos = match r.framing {
                Framing::Manual { pos_milli } => u32::from(pos_milli.min(1000)),
                _ => 500,
            };
            // Offsets may be 0; only sizes have a floor of 2.
            let x = (w.saturating_sub(cw) as u64 * pos as u64 / 1000) as u32 / 2 * 2;
            let y = (h.saturating_sub(ch) as u64 * pos as u64 / 1000) as u32 / 2 * 2;
            // A source narrower than 9:16 has its free room up and down.
            let (x, y) = if 16 * w as u64 > 9 * h as u64 {
                (x, 0)
            } else {
                (0, y)
            };
            format!("[0:v:0]crop=w={cw}:h={ch}:x={x}:y={y},scale=w={ow}:h={oh},{tail}[v]")
        }
        Framing::Blur => {
            // The background is blurred at half size (cheaper, and the
            // blur hides the scaling back up).
            let (bw, bh) = (even(ow / 2), even(oh / 2));
            format!(
                "[0:v:0]split=2[bg][fg];\
                 [bg]scale=w={bw}:h={bh}:force_original_aspect_ratio=increase,crop=w={bw}:h={bh},gblur=sigma=12,scale=w={ow}:h={oh}[b];\
                 [fg]scale=w={ow}:h={oh}:force_original_aspect_ratio=decrease:force_divisible_by=2[f];\
                 [b][f]overlay=x=(W-w)/2:y=(H-h)/2,{tail}[v]"
            )
        }
    }
}

/// Video bit rate for the output size: about 8 Mbit/s at 1080×1920.
pub fn video_kbps(r: &ShortRender) -> u32 {
    let (w, h) = output_size(r);
    let px = w as u64 * h as u64;
    ((px * 8_000 / (1080 * 1920)) as u32).clamp(1_000, 10_000)
}

fn secs(ms: i64) -> String {
    let ms = ms.max(0);
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Full ffmpeg argv for one clip. Seeking before `-i` is exact here: the
/// video is decoded from the keyframe before `start` and re-encoded from
/// `start` on.
pub fn short_args(
    input: &Path,
    output: &Path,
    r: &ShortRender,
) -> Result<Vec<OsString>, ShortError> {
    if !input.is_absolute() || !output.is_absolute() {
        return Err(ShortError::NotAbsolute);
    }
    check_range(r.start_ms, r.end_ms, None)?;
    if r.src_width < 2 || r.src_height < 2 {
        return Err(ShortError::BadSize);
    }
    let mut v: Vec<OsString> = COMMON.iter().map(OsString::from).collect();
    v.push("-nostdin".into());
    v.extend(INPUT.iter().map(OsString::from));
    v.push("-ss".into());
    v.push(secs(r.start_ms).into());
    v.push("-i".into());
    v.push(file_arg(input));
    v.push("-t".into());
    v.push(secs(r.end_ms - r.start_ms).into());
    v.push("-filter_complex".into());
    v.push(filter(r).into());
    v.extend(
        r.encoder
            .flags(video_kbps(r))
            .into_iter()
            .map(OsString::from),
    );
    v.extend(SHORT_OUTPUT.iter().map(OsString::from));
    v.push(file_arg(output));
    Ok(v)
}

/// Milliseconds encoded so far, from one `-progress` line.
pub fn parse_progress(line: &str) -> Option<i64> {
    let v = line.trim().strip_prefix("out_time_us=")?;
    let us: i64 = v.parse().ok()?;
    (us >= 0).then_some(us / 1000)
}

//! Burned-in captions for short clips (SPEC §7.8 SHO-08, §14.1 "Kodlama
//! (M7)"; STATE.md F9.3; ADR-0042).
//!
//! The captions are an ASS file written next to the encoder's working
//! files and read by FFmpeg's `subtitles` filter (libass). Transcript text
//! never goes into the filter graph: the graph names fixed relative files
//! ([`CAPTIONS_FILE`], [`FONTS_DIR`]) and ffmpeg runs in the job's folder.
//! Text that ASS would read as markup (`{…}` override blocks, `\N`-style
//! escapes) is neutralised here.
//!
//! The font is bundled (Noto Sans Bold, SIL Open Font License; see
//! `fonts/OFL.txt`) so captions look the same on every PC and Turkish
//! letters are always there.

/// The ASS file's name in the working folder.
pub const CAPTIONS_FILE: &str = "captions.ass";
/// The folder with the bundled font, in the working folder.
pub const FONTS_DIR: &str = "fonts";
/// The bundled font's file name and family.
pub const FONT_FILE: &str = "NotoSans-Bold.ttf";
pub const FONT_FAMILY: &str = "Noto Sans";
/// Noto Sans Bold (SIL OFL 1.1), from notofonts.github.io.
pub const FONT: &[u8] = include_bytes!("../fonts/NotoSans-Bold.ttf");

/// Shortest time one caption stays on screen.
const MIN_SHOW_MS: i64 = 300;

/// The look of the captions (SHO-08).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptionStyle {
    /// White, thick black outline.
    Bold,
    /// White on a dark box.
    Box,
    /// Yellow, black outline.
    Yellow,
}

/// One timed piece of caption text, in clip time (0 = clip start).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptionLine {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// One transcript segment, in source time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// The caption font size for a `w`×`h` picture: large on a 9:16 clip
/// (read on a phone), smaller on a wide one.
pub fn font_size(w: u32, h: u32) -> u32 {
    let per_mille = if h > w { 88 } else { 65 };
    (w.min(h) * per_mille / 1000).max(12)
}

/// About how many characters fit on one caption line.
fn chars_per_line(w: u32, h: u32) -> usize {
    let usable = w as f64 * 0.84;
    // Noto Sans Bold averages a bit over half an em per character.
    ((usable / (font_size(w, h) as f64 * 0.56)) as usize).max(8)
}

/// Text safe to put in an ASS `Dialogue` line: one line, no override
/// blocks, no backslash escapes, no control characters.
pub fn clean(text: &str) -> String {
    let t: String = text
        .chars()
        .map(|c| match c {
            '{' => '(',
            '}' => ')',
            '\\' => '/',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Splits `text` into pieces of at most `max` characters at word breaks
/// (a single longer word stays whole).
fn pieces(text: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in text.split_whitespace() {
        if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > max {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    // Avoid a lonely last word: balance the last two pieces.
    if out.len() >= 2 && out.last().is_some_and(|l| l.chars().count() < max / 4) {
        let last = out.pop().unwrap_or_default();
        let prev = out.pop().unwrap_or_default();
        let words: Vec<&str> = prev.split(' ').chain(last.split(' ')).collect();
        let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
        let mut a = String::new();
        let mut i = 0;
        while i < words.len() - 1 && a.chars().count() + words[i].chars().count() < total / 2 {
            if !a.is_empty() {
                a.push(' ');
            }
            a.push_str(words[i]);
            i += 1;
        }
        out.push(a);
        out.push(words[i..].join(" "));
        out.retain(|p| !p.is_empty());
    }
    out
}

/// The captions of the clip `[clip_start, clip_end)` from transcript
/// segments: each segment clipped to the clip and moved to clip time, long
/// text split into pieces that fit two lines, the segment's time shared by
/// the pieces' lengths. Times are exactly the transcript's where a segment
/// starts or ends inside the clip (AC-63, NFR-10).
pub fn caption_lines(
    segments: &[Segment],
    clip_start: i64,
    clip_end: i64,
    w: u32,
    h: u32,
) -> Vec<CaptionLine> {
    let max = chars_per_line(w, h) * 2;
    let mut out = Vec::new();
    for s in segments {
        let a = s.start_ms.max(clip_start);
        let b = s.end_ms.min(clip_end);
        if b - a < MIN_SHOW_MS.min(s.end_ms - s.start_ms).max(1) {
            continue;
        }
        let text = clean(&s.text);
        if text.is_empty() {
            continue;
        }
        let parts = pieces(&text, max);
        let weight: Vec<i64> = parts.iter().map(|p| p.chars().count() as i64 + 1).collect();
        let total: i64 = weight.iter().sum::<i64>().max(1);
        // Time is shared over the whole segment, then clipped, so a piece
        // starts when it would be said.
        let span = s.end_ms - s.start_ms;
        let mut at = s.start_ms;
        let mut sum = 0;
        for (p, wgt) in parts.into_iter().zip(weight) {
            sum += wgt;
            let next = s.start_ms + span * sum / total;
            let (pa, pb) = (at.max(clip_start), next.min(clip_end));
            if pb - pa >= MIN_SHOW_MS.min(pb - at).max(1) && pb > pa {
                out.push(CaptionLine {
                    start_ms: pa - clip_start,
                    end_ms: pb - clip_start,
                    text: p,
                });
            }
            at = next;
        }
    }
    // Overlapping segments: a caption ends when the next one starts.
    for i in 1..out.len() {
        let next = out[i].start_ms;
        if out[i - 1].end_ms > next && next > out[i - 1].start_ms {
            out[i - 1].end_ms = next;
        }
    }
    out
}

/// `h:mm:ss.cc`, rounded to the nearest hundredth.
fn ass_time(ms: i64) -> String {
    let cs = (ms.max(0) + 5) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6_000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

/// The ASS file for a `w`×`h` clip.
pub fn ass(lines: &[CaptionLine], style: CaptionStyle, w: u32, h: u32) -> String {
    let size = font_size(w, h);
    let vertical = h > w;
    let margin_v = if vertical { h * 22 / 100 } else { h * 6 / 100 };
    let margin_lr = w * 8 / 100;
    // Colours are &HAABBGGRR; alpha 00 is opaque.
    let (primary, outline_colour, back, border_style, outline) = match style {
        CaptionStyle::Bold => (
            "&H00FFFFFF",
            "&H00000000",
            "&H80000000",
            1,
            (size / 12).max(2),
        ),
        CaptionStyle::Yellow => (
            "&H0000FFFF",
            "&H00000000",
            "&H80000000",
            1,
            (size / 12).max(2),
        ),
        // BorderStyle 3: the outline colour fills a box behind the text.
        CaptionStyle::Box => (
            "&H00FFFFFF",
            "&H40000000",
            "&H40000000",
            3,
            (size / 5).max(2),
        ),
    };
    let mut s = format!(
        "[Script Info]\n\
         ScriptType: v4.00+\n\
         PlayResX: {w}\n\
         PlayResY: {h}\n\
         WrapStyle: 0\n\
         ScaledBorderAndShadow: yes\n\
         YCbCr Matrix: TV.709\n\
         \n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,{FONT_FAMILY},{size},{primary},{primary},{outline_colour},{back},-1,0,0,0,100,100,0,0,{border_style},{outline},0,2,{margin_lr},{margin_lr},{margin_v},1\n\
         \n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    for l in lines {
        let text = clean(&l.text);
        if text.is_empty() || l.end_ms <= l.start_ms {
            continue;
        }
        s.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{text}\n",
            ass_time(l.start_ms),
            ass_time(l.end_ms)
        ));
    }
    s
}

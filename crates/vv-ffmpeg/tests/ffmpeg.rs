//! FFmpeg adapter (STATE.md F0.8c, ADR-0006): fixed flags against
//! `args.json`, ffprobe output of the playback matrix, and the AC-59
//! rejections recorded by `scripts/ffmpeg-probe.mjs`.

use serde_json::Value;
use std::path::{Path, PathBuf};
use vv_domain::error::ErrorCode;
use vv_ffmpeg::args::{self, ArgsError};
use vv_ffmpeg::probe::rejected_demuxer;
use vv_ffmpeg::short::{self, Encoder, Framing, ShortRender};
use vv_ffmpeg::*;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn json(rel: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(repo().join(rel)).unwrap()).unwrap()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_owned())
        .collect()
}

fn os(v: Vec<std::ffi::OsString>) -> Vec<String> {
    v.into_iter().map(|s| s.into_string().unwrap()).collect()
}

#[test]
fn fixed_args_match_the_probe_script() {
    let a = json("tests/fixtures/ffmpeg/args.json");
    assert_eq!(a["formatWhitelist"], args::FORMAT_WHITELIST);
    assert_eq!(strings(&a["common"]), args::COMMON);
    assert_eq!(strings(&a["input"]), args::INPUT);
    assert_eq!(strings(&a["probe"]), args::PROBE);
    assert_eq!(strings(&a["remuxOutput"]), args::REMUX_OUTPUT);
    assert_eq!(strings(&a["thumbnailOutput"]), args::THUMBNAIL_OUTPUT);
    assert_eq!(strings(&a["audioWavOutput"]), args::AUDIO_WAV_OUTPUT);
    assert_eq!(strings(&a["framesOutput"]), args::FRAMES_OUTPUT);
    assert_eq!(strings(&a["shortOutput"]), short::SHORT_OUTPUT);
    // The build the fixtures are checked against is the one the manifest pins.
    let m = json("tools/manifest.json");
    let ff = m["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "ffmpeg")
        .unwrap();
    assert_eq!(a["ffmpegBuild"], ff["build"]);
}

#[test]
fn whitelist_has_no_demuxer_that_follows_references() {
    for name in args::FORMAT_WHITELIST.split(',') {
        assert!(!probe::REFERENCING_DEMUXERS.contains(&name), "{name}");
    }
    for name in ["mov,mp4,m4a,3gp,3g2,mj2", "matroska,webm"] {
        assert!(Container::from_format_name(name).is_some());
        assert!(name
            .split(',')
            .all(|n| args::FORMAT_WHITELIST.split(',').any(|w| w == n)));
    }
}

#[test]
fn argv_keeps_paths_whole_and_absolute() {
    let input = if cfg!(windows) {
        PathBuf::from(r"C:\Users\a\Videos\concat:x|http:y.mkv")
    } else {
        PathBuf::from("/home/a/Videos/concat:x|http:y.mkv")
    };
    let out = input.with_file_name("out.mp4");
    let p = os(args::probe_args(&input).unwrap());
    let n = p.len();
    assert_eq!(p[n - 2], "-i");
    assert_eq!(p[n - 1], format!("file:{}", input.display()));
    assert_eq!(&p[3..7], args::INPUT);

    let r = os(args::remux_args(&input, &out).unwrap());
    assert_eq!(r.last().unwrap(), &format!("file:{}", out.display()));
    assert!(r.contains(&"-nostdin".to_owned()));
    let i = r.iter().position(|a| a == "-i").unwrap();
    assert_eq!(
        &r[i - 4..i],
        args::INPUT,
        "whitelists come before the input"
    );

    assert_eq!(
        args::probe_args(Path::new("video.mkv")),
        Err(ArgsError::NotAbsolute)
    );
    assert_eq!(
        args::remux_args(&input, Path::new("out.mp4")),
        Err(ArgsError::NotAbsolute)
    );
}

#[test]
fn playback_matrix_probes_classify() {
    let media = json("tests/fixtures/media/manifest.json");
    for f in media["files"].as_array().unwrap() {
        let id = f["id"].as_str().unwrap();
        let stdout =
            std::fs::read_to_string(repo().join(format!("tests/fixtures/ffmpeg/probe/{id}.json")))
                .unwrap();
        let p = classify(true, &stdout, "").unwrap_or_else(|e| panic!("{id}: {e:?}"));
        let want = match f["container"].as_str().unwrap() {
            "mp4" | "mov" => Container::Mp4,
            "mkv" | "webm" => Container::Matroska,
            other => panic!("{other}"),
        };
        assert_eq!(p.container, want, "{id}");
        assert_eq!(p.video.as_deref(), f["video"].as_str(), "{id}");
        assert_eq!(p.audio.as_deref(), f["audio"].as_str(), "{id}");
        assert_eq!(p.size_bytes, f["bytes"].as_u64(), "{id}");
        let d = p.duration_s.unwrap();
        assert!(
            (d - f["durationS"].as_f64().unwrap()).abs() < 0.1,
            "{id} {d}"
        );
    }
}

#[test]
fn referencing_inputs_are_rejected() {
    let r = json("tests/fixtures/ffmpeg/rejections.json");
    let mut restricted = 0;
    for c in r["cases"].as_array().unwrap() {
        let name = c["case"].as_str().unwrap();
        assert_eq!(
            c["httpRequests"].as_u64(),
            Some(if name == "url-input-unrestricted" {
                1
            } else {
                0
            }),
            "{name}"
        );
        if c["restricted"] != true {
            continue;
        }
        restricted += 1;
        let stderr = strings(&c["stderr"]).join("\n");
        let e = classify(c["exitOk"] == true, "", &stderr).unwrap_err();
        assert_eq!(e.code(), ErrorCode::InputRejected, "{name}: {e:?}");
    }
    assert_eq!(restricted, 4);
    // The control: with only the protocol whitelist, ffprobe opened the HLS
    // playlist (and the file outside the import folder it names).
    let control = r["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["case"] == "hls-protocol-whitelist-only")
        .unwrap();
    assert_eq!(control["exitOk"], true);
    assert_eq!(control["formatName"], "hls");
    // Had such output reached classify, it is still refused.
    let fake = r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"h264"}],"format":{"format_name":"hls"}}"#;
    assert_eq!(
        classify(true, fake, "").unwrap_err().code(),
        ErrorCode::InputRejected
    );
}

#[test]
fn other_failures_are_media_corrupt() {
    let avi = "[avi @ 0x1] Format not on whitelist 'mov,mp4'\nfile:/x.avi: Invalid argument";
    assert_eq!(rejected_demuxer(avi), Some("avi"));
    let e = classify(false, "", avi).unwrap_err();
    assert_eq!(
        e,
        ProbeError::UnsupportedFormat {
            format: "avi".into()
        }
    );
    assert_eq!(e.code(), ErrorCode::MediaCorrupt);

    let broken = "file:/x.mp4: Invalid data found when processing input";
    assert_eq!(classify(false, "", broken), Err(ProbeError::Unreadable));
    assert_eq!(classify(true, "not json", ""), Err(ProbeError::Unreadable));

    let no_streams =
        r#"{"streams":[{"index":0,"codec_type":"data"}],"format":{"format_name":"matroska,webm"}}"#;
    assert_eq!(
        classify(true, no_streams, ""),
        Err(ProbeError::NoMediaStreams)
    );
    let other = r#"{"streams":[{"index":0,"codec_type":"video","codec_name":"mpeg4"}],"format":{"format_name":"avi"}}"#;
    assert_eq!(
        classify(true, other, "").unwrap_err().code(),
        ErrorCode::MediaCorrupt
    );
    // Only the error line names the demuxer; ordinary log lines do not.
    assert_eq!(
        rejected_demuxer("[mov,mp4 @ 0x2] moov atom not found"),
        None
    );
}

#[test]
fn frames_keep_sparse_and_scene_frames_and_read_their_times() {
    let p = args::FramePick {
        every_ms: 2500,
        scene_gap_ms: 1000,
        scene_milli: 300,
        max_frames: 300,
        max_width: 1920,
        keyframes_only: true,
    };
    let dir = std::env::temp_dir();
    let a = os(args::frames_args(&dir.join("in.mp4"), &dir, &p).unwrap());
    assert_eq!(
        a[a.iter().position(|x| x == "-skip_frame").unwrap() + 1],
        "nokey"
    );
    let vf = &a[a.iter().position(|x| x == "-vf").unwrap() + 1];
    assert!(vf.starts_with("select='isnan(prev_selected_t)+gte(t-prev_selected_t\\,2.500)+gt(scene\\,0.300)*gte(t-prev_selected_t\\,1.000)'"), "{vf}");
    assert!(vf.ends_with("metadata=mode=print:file=frames.txt"), "{vf}");
    assert_eq!(
        a[a.iter().position(|x| x == "-frames:v").unwrap() + 1],
        "300"
    );
    assert!(a.last().unwrap().ends_with("f-%05d.png"));
    let full = os(args::frames_args(
        &dir.join("in.mp4"),
        &dir,
        &args::FramePick {
            keyframes_only: false,
            ..p
        },
    )
    .unwrap());
    assert!(!full.iter().any(|x| x == "-skip_frame"));
    assert!(full.iter().any(|x| x.starts_with("fps=4,select=")));
    assert_eq!(
        args::frames_args(Path::new("in.mp4"), &dir, &p),
        Err(ArgsError::NotAbsolute)
    );
    let list = "frame:0    pts:0       pts_time:0\nlavfi.scene_score=0.000000\nframe:1    pts:51200   pts_time:4.04\nframe:2 pts:1 pts_time:nan\n";
    assert_eq!(args::parse_frame_list(list), vec![0, 4040]);
}

fn clip(w: u32, h: u32, framing: Framing) -> ShortRender {
    ShortRender {
        start_ms: 2_000,
        end_ms: 62_000,
        src_width: w,
        src_height: h,
        framing,
        encoder: Encoder::MediaFoundation,
        captions: false,
    }
}

/// SHO-05 (F9.1): output sizes are 9:16 or the source ratio, even, and
/// never larger than the source.
#[test]
fn short_output_sizes() {
    use Framing::*;
    let cases = [
        // 1080p landscape.
        (1920, 1080, Blur, (1080, 1920)),
        (1920, 1080, Center, (606, 1076)),
        (1920, 1080, Original, (1920, 1080)),
        // 4K: the original ratio is scaled down to 1920 on the long side.
        (3840, 2160, Original, (1920, 1080)),
        (3840, 2160, Center, (1080, 1920)),
        // A phone video already 9:16.
        (1080, 1920, Center, (1080, 1920)),
        (1080, 1920, Blur, (1080, 1920)),
        (2160, 3840, Original, (1080, 1920)),
        // Small and odd sizes stay small and become even.
        (640, 360, Blur, (640, 1136)),
        (641, 361, Center, (202, 358)),
    ];
    for (w, h, f, want) in cases {
        assert_eq!(short::output_size(&clip(w, h, f)), want, "{w}x{h} {f:?}");
    }
}

#[test]
fn short_filters_are_built_from_numbers_only() {
    let f = short::filter(&clip(1920, 1080, Framing::Center));
    assert_eq!(
        f,
        "[0:v:0]crop=w=606:h=1080:x=656:y=0,scale=w=606:h=1076,setsar=1[v]"
    );
    let left = short::filter(&clip(1920, 1080, Framing::Manual { pos_milli: 0 }));
    assert!(left.contains("x=0:y=0"), "{left}");
    let right = short::filter(&clip(1920, 1080, Framing::Manual { pos_milli: 1000 }));
    assert!(right.contains("x=1314:y=0"), "{right}");
    // A source taller than 9:16 moves the window up and down.
    let tall = short::filter(&clip(1080, 2400, Framing::Manual { pos_milli: 1000 }));
    assert!(tall.contains("crop=w=1080:h=1920:x=0:y=480"), "{tall}");
    let blur = short::filter(&clip(1920, 1080, Framing::Blur));
    assert!(blur.contains("gblur=sigma=12"), "{blur}");
    assert!(!blur.contains("boxblur"), "boxblur is GPL-only");
    assert!(blur.ends_with("setsar=1[v]"), "{blur}");
}

#[test]
fn short_args_cut_encode_and_stay_on_local_files() {
    let dir = std::env::temp_dir();
    let a = os(short::short_args(
        &dir.join("in.mp4"),
        &dir.join("out.mp4"),
        &clip(1920, 1080, Framing::Blur),
    )
    .unwrap());
    let at = |flag: &str| a[a.iter().position(|x| x == flag).unwrap() + 1].clone();
    assert_eq!(at("-ss"), "2.000");
    assert_eq!(at("-t"), "60.000");
    assert_eq!(at("-c:v"), "h264_mf");
    assert_eq!(at("-c:a"), "aac_mf");
    assert_eq!(at("-ar"), "48000");
    assert_eq!(at("-b:v"), "8000k");
    assert_eq!(at("-protocol_whitelist"), "file");
    assert_eq!(at("-format_whitelist"), args::FORMAT_WHITELIST);
    // -ss is an input option: it comes before -i.
    assert!(a.iter().position(|x| x == "-ss") < a.iter().position(|x| x == "-i"));
    assert!(a.last().unwrap().starts_with("file:"));
    assert!(a.ends_with(&[
        "-n".to_owned(),
        format!("file:{}", dir.join("out.mp4").display())
    ]));
    let o = os(short::short_args(
        &dir.join("in.mp4"),
        &dir.join("out.mp4"),
        &ShortRender {
            encoder: Encoder::OpenH264,
            ..clip(1920, 1080, Framing::Blur)
        },
    )
    .unwrap());
    assert!(o.contains(&"libopenh264".to_owned()));
    assert!(!o.iter().any(|x| x.contains("x264")));

    assert_eq!(
        short::short_args(
            Path::new("in.mp4"),
            &dir.join("o.mp4"),
            &clip(1920, 1080, Framing::Blur)
        ),
        Err(short::ShortError::NotAbsolute)
    );
    for (a, b) in [(0, 4_999), (0, 180_001), (-1, 10_000)] {
        let r = ShortRender {
            start_ms: a,
            end_ms: b,
            ..clip(1920, 1080, Framing::Blur)
        };
        assert_eq!(
            short::short_args(&dir.join("i.mp4"), &dir.join("o.mp4"), &r),
            Err(short::ShortError::BadRange)
        );
    }
    assert_eq!(
        short::short_args(
            &dir.join("i.mp4"),
            &dir.join("o.mp4"),
            &clip(0, 1080, Framing::Blur)
        ),
        Err(short::ShortError::BadSize)
    );
}

#[test]
fn short_progress_lines() {
    assert_eq!(short::parse_progress("out_time_us=1500000"), Some(1500));
    assert_eq!(short::parse_progress("out_time_us=N/A"), None);
    assert_eq!(short::parse_progress("out_time_us=-5"), None);
    assert_eq!(short::parse_progress("progress=end"), None);
    assert_eq!(short::check_range(0, 6_000, Some(5_990)), Ok(()));
    assert_eq!(
        short::check_range(0, 6_000, Some(5_000)),
        Err(short::ShortError::BadRange)
    );
}

/// SHO-08 (F9.3): caption text can't become ASS markup and keeps Turkish letters.
#[test]
fn caption_text_is_cleaned() {
    use vv_ffmpeg::ass;
    assert_eq!(
        ass::clean("  Merhaba\n{\\b1}dünya\\N  "),
        "Merhaba (/b1)dünya/N"
    );
    assert_eq!(ass::clean("İĞÜŞÖÇ ığüşöç\t\u{7}"), "İĞÜŞÖÇ ığüşöç");
    assert_eq!(ass::clean(" \n "), "");
}

/// AC-63 (F9.3): caption times are the transcript's, moved to clip time and
/// cut to the clip; long text is split at words with the time shared.
#[test]
fn caption_lines_follow_the_transcript() {
    use vv_ffmpeg::ass::{self, CaptionLine, Segment};
    let seg = |a, b, t: &str| Segment {
        start_ms: a,
        end_ms: b,
        text: t.into(),
    };
    let lines = ass::caption_lines(
        &[
            seg(500, 1_500, "önce"),
            seg(1_800, 4_000, "Birinci satır"),
            seg(4_000, 6_000, "ikinci"),
            seg(9_000, 12_000, "kesilen son satır"),
            seg(20_000, 21_000, "dışarıda"),
        ],
        1_000,
        10_000,
        1080,
        1920,
    );
    let line = |a, b, t: &str| CaptionLine {
        start_ms: a,
        end_ms: b,
        text: t.into(),
    };
    assert_eq!(
        lines,
        vec![
            line(0, 500, "önce"),
            line(800, 3_000, "Birinci satır"),
            line(3_000, 5_000, "ikinci"),
            line(8_000, 9_000, "kesilen son satır"),
        ]
    );

    // A long segment becomes pieces that fit two lines, in order, covering it.
    let long = "Bu çok uzun bir cümle ve bir kısa videonun ekranına tek seferde sığmaz, o yüzden parçalara bölünür";
    let parts = ass::caption_lines(&[seg(0, 10_000, long)], 0, 10_000, 1080, 1920);
    assert!(parts.len() >= 2, "{parts:?}");
    assert_eq!(parts.first().unwrap().start_ms, 0);
    assert_eq!(parts.last().unwrap().end_ms, 10_000);
    assert!(parts.windows(2).all(|w| w[0].end_ms == w[1].start_ms));
    assert_eq!(
        parts
            .iter()
            .map(|p| p.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        long
    );
    // A wide clip has room for more on a line.
    let wide = ass::caption_lines(&[seg(0, 10_000, long)], 0, 10_000, 1920, 1080);
    assert!(wide.len() < parts.len());
}

/// SHO-08 (F9.3): the ASS file names the bundled font, is sized for the
/// output, and the graph reads it by a fixed relative name.
#[test]
fn ass_file_and_caption_filter() {
    use vv_ffmpeg::ass::{self, CaptionLine, CaptionStyle};
    let l = [CaptionLine {
        start_ms: 1_234,
        end_ms: 3_725_996,
        text: "Şimdi {\\pos(0,0)}bak".into(),
    }];
    let a = ass::ass(&l, CaptionStyle::Box, 1080, 1920);
    assert!(a.contains("PlayResX: 1080\nPlayResY: 1920\n"));
    assert!(a.contains("Style: Default,Noto Sans,95,"));
    assert!(a.contains(",3,")); // BorderStyle 3: the box
    assert!(a.contains("Dialogue: 0,0:00:01.23,1:02:06.00,Default,,0,0,0,,Şimdi (/pos(0,0))bak\n"));
    assert!(ass::ass(&l, CaptionStyle::Yellow, 1920, 1080).contains("&H0000FFFF"));
    assert!(ass::FONT.len() > 100_000);

    let r = ShortRender {
        captions: true,
        ..clip(1920, 1080, Framing::Blur)
    };
    let g = short::filter(&r);
    assert!(
        g.ends_with("setsar=1,subtitles=filename=captions.ass:fontsdir=fonts[v]"),
        "{g}"
    );
    assert!(!short::filter(&clip(1920, 1080, Framing::Blur)).contains("subtitles"));
}

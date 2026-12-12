//! STATE.md F9.1, SPEC §7.8 (SHO-03, SHO-05…SHO-07, SHO-10), AC-61,
//! AC-62, AC-64 with the pinned FFmpeg: a clip of a local video is cut,
//! placed in a 9:16 (or the original) frame and encoded into the media
//! root's `shorts` folder; the source file is not touched; cancel and a
//! restart leave no half file and put the clip's status right; a changed
//! setting makes the file stale and a new render replaces it; a clip keeps
//! its file when its source is deleted.
//!
//! Off Windows the encoder is libopenh264 + FFmpeg's AAC (the same graph);
//! on Windows it is Media Foundation, the encoder a release uses (ADR-0040).

mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use vv_engine::shorts;
use vv_import::import::{import_paths, FileOutcome, ImportOptions};
use vv_persistence::jobs::{self, CancelReason, JobKind, JobStatus};
use vv_persistence::library::{repo, Clock};
use vv_persistence::shorts::{
    self as rows, Edit, Framing, NewShort, Origin, RenderConfig, ShortStatus,
};

/// 12 s, 960×540, with sound.
const SOURCE: &str = "tests/fixtures/ocr/slides.mp4";

struct Probe {
    width: u32,
    height: u32,
    duration_ms: i64,
    video: String,
    audio: Option<String>,
}

fn ffprobe(path: &Path) -> Probe {
    let media = media_tools().unwrap();
    let out = std::process::Command::new(&media.ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,width,height",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let streams = v["streams"].as_array().unwrap();
    let video = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
    let audio = streams.iter().find(|s| s["codec_type"] == "audio");
    let secs: f64 = v["format"]["duration"].as_str().unwrap().parse().unwrap();
    Probe {
        width: video["width"].as_u64().unwrap() as u32,
        height: video["height"].as_u64().unwrap() as u32,
        duration_ms: (secs * 1000.0).round() as i64,
        video: video["codec_name"].as_str().unwrap().to_owned(),
        audio: audio.map(|a| a["codec_name"].as_str().unwrap().to_owned()),
    }
}

fn sha(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}

struct Fixture {
    lib: Lib,
    item: String,
    asset: String,
    file: PathBuf,
}

fn fixture() -> Option<Fixture> {
    media_tools()?;
    let lib = library(Setup::fake());
    let media = lib.cx().tools().media.expect("media tools");
    let dir = lib.dir.path().join("Videos");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("talk.mp4");
    std::fs::copy(repo_root().join(SOURCE), &file).unwrap();
    let clock = lib.clock.clone();
    let r = lib.write(|c| {
        import_paths(
            c,
            clock.as_ref(),
            &media,
            std::slice::from_ref(&file),
            &ImportOptions::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
    });
    let item = match &r.files[0].outcome {
        FileOutcome::Imported { item_id, .. } => item_id.clone(),
        other => panic!("{other:?}"),
    };
    let asset = lib.write(|c| repo::assets_for_item(c, &item).unwrap()[0].id.clone());
    Some(Fixture {
        lib,
        item,
        asset,
        file,
    })
}

fn create(f: &Fixture, start: i64, end: i64, framing: Framing) -> String {
    let now = f.lib.clock.now_ms();
    let (item, asset) = (f.item.clone(), f.asset.clone());
    f.lib.write(|c| {
        rows::create(
            c,
            &NewShort {
                source_item_id: &item,
                source_asset_id: &asset,
                source_fingerprint: &format!("asset:{asset}"),
                duration_ms: Some(12_000),
                start_ms: start,
                end_ms: end,
                title: "Kadıköy vapuru",
                description: None,
                origin: Origin::Manual,
                proposal_id: None,
                config: RenderConfig {
                    version: 1,
                    framing,
                    position: None,
                    captions: None,
                },
            },
            now,
        )
        .unwrap()
        .id
    })
}

fn render(f: &Fixture, id: &str) -> String {
    let now = f.lib.clock.now_ms();
    let job = f.lib.write(|c| shorts::request(c, id, now).unwrap().id);
    assert_eq!(get(f, id).status, ShortStatus::Queued);
    f.lib.run();
    job
}

fn get(f: &Fixture, id: &str) -> rows::ShortClip {
    f.lib.write(|c| rows::get(c, id).unwrap().unwrap())
}

fn output(f: &Fixture, id: &str) -> PathBuf {
    let s = get(f, id);
    f.lib
        .write(|c| shorts::output_path(c, &s))
        .expect("clip file")
}

fn staging_is_clean(f: &Fixture) -> bool {
    std::fs::read_dir(&f.lib.cx().dirs.staging)
        .map(|d| {
            !d.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("short-"))
        })
        .unwrap_or(true)
}

/// AC-61: 2–8 s of a 960×540 video, 9:16 over a blurred background.
#[test]
fn a_vertical_clip_is_made_and_the_source_is_untouched() {
    let Some(f) = fixture() else { return };
    let before = sha(&f.file);
    let id = create(&f, 2_000, 8_000, Framing::Blur);
    assert_eq!(get(&f, &id).status, ShortStatus::Draft);
    let job = render(&f, &id);
    let j = f.lib.job(&job);
    assert_eq!(
        j.status,
        JobStatus::Succeeded,
        "{:?}",
        j.redacted_error_message
    );
    assert_eq!(j.progress.units_done, Some(6_000));
    let s = get(&f, &id);
    assert_eq!(s.status, ShortStatus::Ready);
    assert!(s.output_ref.as_deref().unwrap().starts_with("shorts/"));
    let file = output(&f, &id);
    let p = ffprobe(&file);
    // Not scaled up: 960 wide at most, 9:16, even sides.
    assert_eq!((p.width, p.height), (960, 1706));
    assert!((p.duration_ms - 6_000).abs() <= 100, "{}", p.duration_ms);
    assert_eq!(p.video, "h264");
    assert_eq!(p.audio.as_deref(), Some("aac"));
    assert_eq!(
        s.output_size_bytes,
        Some(std::fs::metadata(&file).unwrap().len() as i64)
    );
    // SHO-07 / INV-06: the source is the same file.
    assert_eq!(sha(&f.file), before);
    assert!(staging_is_clean(&f));
}

/// SHO-05: the middle of the picture, the user's position, and the source
/// ratio.
#[test]
fn center_manual_and_original_framing() {
    let Some(f) = fixture() else { return };
    let center = create(&f, 0, 5_000, Framing::Center);
    render(&f, &center);
    let p = ffprobe(&output(&f, &center));
    // The 9:16 window of a 540-high picture is 302×540 (even sides).
    assert_eq!((p.width, p.height), (302, 536));

    let manual = create(&f, 0, 5_000, Framing::Manual);
    let now = f.lib.clock.now_ms();
    f.lib.write(|c| {
        rows::edit(
            c,
            &manual,
            &Edit {
                config: Some(RenderConfig {
                    version: 1,
                    framing: Framing::Manual,
                    position: Some(0),
                    captions: None,
                }),
                ..Edit::default()
            },
            Some(12_000),
            now,
        )
        .unwrap()
    });
    render(&f, &manual);
    assert_eq!(get(&f, &manual).status, ShortStatus::Ready);

    let original = create(&f, 0, 5_000, Framing::Original);
    render(&f, &original);
    let p = ffprobe(&output(&f, &original));
    assert_eq!((p.width, p.height), (960, 540));
}

/// SHO-10: a changed range makes the file stale; a new render replaces it
/// under a new name and removes the old file. The title alone does not.
#[test]
fn a_changed_setting_makes_the_file_stale_and_a_new_render_replaces_it() {
    let Some(f) = fixture() else { return };
    let id = create(&f, 1_000, 7_000, Framing::Blur);
    render(&f, &id);
    let first = output(&f, &id);
    let now = f.lib.clock.now_ms();
    let s = f.lib.write(|c| {
        rows::edit(
            c,
            &id,
            &Edit {
                title: Some("Yeni başlık"),
                ..Edit::default()
            },
            Some(12_000),
            now,
        )
        .unwrap()
    });
    assert_eq!(s.status, ShortStatus::Ready);
    let s = f.lib.write(|c| {
        rows::edit(
            c,
            &id,
            &Edit {
                range: Some((3_000, 9_000)),
                ..Edit::default()
            },
            Some(12_000),
            now,
        )
        .unwrap()
    });
    assert_eq!(s.status, ShortStatus::Stale);
    // Still playable until it is made again.
    assert!(first.is_file());
    render(&f, &id);
    assert_eq!(get(&f, &id).status, ShortStatus::Ready);
    let second = output(&f, &id);
    assert_ne!(first, second);
    assert!(!first.exists(), "the replaced file is removed");
    // Back to the first range: the key is the first file's again.
    let s = f.lib.write(|c| {
        rows::edit(
            c,
            &id,
            &Edit {
                range: Some((1_000, 7_000)),
                ..Edit::default()
            },
            Some(12_000),
            now,
        )
        .unwrap()
    });
    assert_eq!(s.status, ShortStatus::Stale);
}

/// SHO-03: 5 s to 3 min, inside the video; edits are refused while a job
/// is open.
#[test]
fn ranges_outside_the_rules_are_refused() {
    let Some(f) = fixture() else { return };
    let now = f.lib.clock.now_ms();
    let (item, asset) = (f.item.clone(), f.asset.clone());
    for (a, b) in [(0, 4_999), (0, 180_001), (-1, 6_000), (8_000, 13_000)] {
        let r = f.lib.write(|c| {
            rows::create(
                c,
                &NewShort {
                    source_item_id: &item,
                    source_asset_id: &asset,
                    source_fingerprint: "x",
                    duration_ms: Some(12_000),
                    start_ms: a,
                    end_ms: b,
                    title: "t",
                    description: None,
                    origin: Origin::Manual,
                    proposal_id: None,
                    config: RenderConfig::default(),
                },
                now,
            )
        });
        assert_eq!(r.unwrap_err(), rows::ShortError::BadRange, "{a}–{b}");
    }
    let id = create(&f, 0, 6_000, Framing::Blur);
    f.lib.write(|c| shorts::request(c, &id, now).unwrap());
    let r = f.lib.write(|c| {
        rows::edit(
            c,
            &id,
            &Edit {
                title: Some("x"),
                ..Edit::default()
            },
            None,
            now,
        )
    });
    assert_eq!(r.unwrap_err(), rows::ShortError::Busy);
    assert_eq!(
        f.lib.write(|c| rows::delete(c, &id)).unwrap_err(),
        rows::ShortError::Busy
    );
}

/// AC-62: cancelled before it starts, the clip goes back to draft; a job
/// running when the app stopped is run again after the restart; nothing is
/// left in staging or the shorts folder.
#[test]
fn cancel_and_restart_leave_no_half_file() {
    let Some(f) = fixture() else { return };
    let id = create(&f, 0, 6_000, Framing::Blur);
    let now = f.lib.clock.now_ms();
    let job = f.lib.write(|c| {
        let job = shorts::request(c, &id, now).unwrap();
        // The same render once while it is open.
        assert!(shorts::request(c, &id, now).unwrap().existing);
        jobs::cancel(c, &job.id, CancelReason::User, now).unwrap();
        job.id
    });
    f.lib.run();
    assert_eq!(f.lib.job(&job).status, JobStatus::Canceled);
    let changed = f.lib.write(|c| shorts::settle_orphans(c, now));
    assert_eq!(changed, std::slice::from_ref(&id));
    let s = get(&f, &id);
    assert_eq!(s.status, ShortStatus::Draft);
    assert!(s.output_ref.is_none());

    // A run lost in a crash: the job was claimed, the app stopped.
    let job = f.lib.write(|c| shorts::request(c, &id, now).unwrap().id);
    let claimed = f.lib.write(|c| {
        jobs::claim(c, "old-process", &[JobKind::RenderShort], 1, false, now)
            .unwrap()
            .unwrap()
    });
    assert_eq!(claimed.job.id, job);
    f.lib.write(|c| {
        rows::set_busy(c, &id, ShortStatus::Rendering, now).unwrap();
        jobs::recover(c, now + 1).unwrap();
        shorts::settle_orphans(c, now + 1);
    });
    assert!(get(&f, &id).status.busy());
    f.lib.run();
    assert_eq!(f.lib.job(&job).status, JobStatus::Succeeded);
    assert_eq!(get(&f, &id).status, ShortStatus::Ready);
    assert!(staging_is_clean(&f));
    let dir = output(&f, &id).parent().unwrap().to_owned();
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
}

/// A failed run says why and leaves no file; the source going away fails
/// the next render, and the clip keeps the file it had (SHO-07, AC-64).
#[test]
fn a_clip_outlives_its_source() {
    let Some(f) = fixture() else { return };
    let id = create(&f, 0, 6_000, Framing::Center);
    render(&f, &id);
    let file = output(&f, &id);
    f.lib.write(|c| {
        c.execute("DELETE FROM library_item WHERE id = ?1", [&f.item])
            .unwrap();
    });
    let s = get(&f, &id);
    assert_eq!((s.source_item_id, s.source_asset_id), (None, None));
    assert_eq!(s.status, ShortStatus::Ready);
    assert!(file.is_file());
    let now = f.lib.clock.now_ms();
    assert!(f.lib.write(|c| shorts::request(c, &id, now)).is_err());
    // Deleting the clip gives its file's place; the caller removes it.
    let (root, rel) = f.lib.write(|c| rows::delete(c, &id)).unwrap().unwrap();
    f.lib.write(|c| shorts::remove_output(c, &root, &rel));
    assert!(!file.exists());
}

#[test]
fn ffmpeg_failures_are_classified() {
    assert_eq!(
        shorts::classify_failure("Unknown encoder 'h264_mf'").0,
        vv_domain::error::ErrorCode::CodecUnsupported
    );
    assert_eq!(
        shorts::classify_failure("could not find any MFT for the given media type").0,
        vv_domain::error::ErrorCode::CodecUnsupported
    );
    assert_eq!(
        shorts::classify_failure("No space left on device").0,
        vv_domain::error::ErrorCode::DiskFull
    );
    assert_eq!(
        shorts::classify_failure("Invalid data found when processing input").0,
        vv_domain::error::ErrorCode::MediaCorrupt
    );
}

/// A Turkish transcript of the fixture video; returns (transcript id, segment ids).
fn transcript(f: &Fixture, segs: &[(i64, i64, &str)]) -> (String, Vec<String>) {
    use vv_persistence::transcripts::{self as tr, NewSegment, Provenance, Status};
    let now = f.lib.clock.now_ms();
    let origin = tr::Origin {
        item_id: f.item.clone(),
        asset_id: Some(f.asset.clone()),
        language: "tr".into(),
        provenance: Provenance::Imported,
        provider: "import".into(),
        model_id: None,
        model_version: None,
        source_fingerprint: "test".into(),
        caption_kind: None,
    };
    let segs: Vec<NewSegment> = segs
        .iter()
        .map(|(a, b, t)| NewSegment::new(*a, *b, *t))
        .collect();
    f.lib.write(|c| {
        let tx = c.transaction().unwrap();
        let t = tr::save(&tx, &origin, Status::Ready, None, &segs, Some(12_000), now).unwrap();
        tx.commit().unwrap();
        let ids = tr::segments(c, &t.id)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        (t.id, ids)
    })
}

/// The caption band (lower middle of a 9:16 frame) at `at_ms` of the
/// clip, as small 8-bit gray pixels.
fn caption_band(file: &Path, at_ms: i64) -> Vec<u8> {
    let media = media_tools().unwrap();
    let out = std::process::Command::new(&media.ffmpeg)
        .args(["-v", "error", "-ss"])
        .arg(format!("{}.{:03}", at_ms / 1000, at_ms % 1000))
        .arg("-i")
        .arg(file)
        .args([
            "-frames:v",
            "1",
            // The band where the captions sit (22 % above the bottom).
            "-vf",
            "crop=iw*0.8:ih*0.12:iw*0.1:ih*0.66,scale=64:16,format=gray",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        !out.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// AC-63, SHO-08 (F9.3): captions from the transcript are burned in for
/// exactly their time (±0.5 s, NFR-10); a corrected line is used and the
/// transcript stays as it was; changing captions makes the file stale.
#[test]
fn captions_are_burned_in_at_their_time() {
    use vv_persistence::shorts::{CaptionConfig, CaptionStyle};
    let Some(f) = fixture() else {
        eprintln!("skipped: media tools missing (node scripts/fetch-tools.mjs)");
        return;
    };
    // Clip 2–8 s; one line from 4.0 to 6.0 s of the source = 2.0–4.0 s of the clip.
    let (tid, segs) = transcript(&f, &[(4_000, 6_000, "İstanbul'da şöyle güzel bir gün")]);
    let plain = create(&f, 2_000, 8_000, Framing::Blur);
    render(&f, &plain);
    let id = create(&f, 2_000, 8_000, Framing::Blur);
    let now = f.lib.clock.now_ms();
    let cfg = RenderConfig {
        captions: Some(CaptionConfig {
            transcript_id: tid.clone(),
            style: CaptionStyle::Box,
        }),
        ..RenderConfig::default()
    };
    let mut fix = rows::CaptionOverrides::new();
    fix.insert(segs[0].clone(), "  Ğüzel   bir gün, İzmir!  ".into());
    let edited = f.lib.write(|c| {
        rows::edit(
            c,
            &id,
            &Edit {
                config: Some(cfg.clone()),
                overrides: Some(fix.clone()),
                ..Edit::default()
            },
            Some(12_000),
            now,
        )
        .unwrap()
    });
    assert_eq!(edited.caption_overrides[&segs[0]], "Ğüzel bir gün, İzmir!");
    render(&f, &id);
    assert_eq!(get(&f, &id).status, ShortStatus::Ready);
    let (a, b) = (output(&f, &plain), output(&f, &id));
    assert!(ffprobe(&b).duration_ms.abs_diff(6_000) <= 100);
    // The dark box is there while the line is spoken, and only then.
    let diff = |ms| {
        let (x, y) = (caption_band(&a, ms), caption_band(&b, ms));
        x.iter()
            .zip(&y)
            .map(|(p, q)| f64::from(p.abs_diff(*q)))
            .sum::<f64>()
            / x.len() as f64
    };
    for ms in [500, 1_400, 4_600, 5_500] {
        assert!(
            diff(ms) < 4.0,
            "no caption expected at {ms} ms: {}",
            diff(ms)
        );
    }
    for ms in [2_100, 3_000, 3_900] {
        assert!(
            diff(ms) > 8.0,
            "a caption expected at {ms} ms: {}",
            diff(ms)
        );
    }
    // The transcript itself is not changed by the correction.
    let text = f.lib.write(|c| {
        vv_persistence::transcripts::segments(c, &tid).unwrap()[0]
            .text
            .clone()
    });
    assert_eq!(text, "İstanbul'da şöyle güzel bir gün");
    assert!(staging_is_clean(&f));

    // Another style is another file (SHO-10); a title is not.
    let now = f.lib.clock.now_ms();
    let s = f.lib.write(|c| {
        rows::edit(
            c,
            &id,
            &Edit {
                config: Some(RenderConfig {
                    captions: Some(CaptionConfig {
                        transcript_id: tid.clone(),
                        style: CaptionStyle::Yellow,
                    }),
                    ..RenderConfig::default()
                }),
                ..Edit::default()
            },
            Some(12_000),
            now,
        )
        .unwrap()
    });
    assert_eq!(s.status, ShortStatus::Stale);
    // A deleted transcript fails the render with a reason, not a clip without captions.
    f.lib
        .write(|c| vv_persistence::transcripts::delete(c, &tid).unwrap());
    let job = render(&f, &id);
    let s = get(&f, &id);
    assert_eq!(s.status, ShortStatus::Stale, "the old file stays");
    let last = f.lib.write(|c| jobs::get(c, &job).unwrap());
    assert_eq!(last.status, JobStatus::Failed);
    assert_eq!(last.error_code.as_deref(), Some("FILE_MISSING"));
}

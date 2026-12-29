use super::*;

use aede_dsp::PcmFormat;

use super::super::timeline::{MAX_PENDING, PlaybackTimeline, SourceOffset};

impl PlaybackLyrics {
    pub(in crate::commands::play) fn rows_at_start_for_test(
        &mut self,
        token: usize,
        label: &str,
    ) -> Vec<String> {
        self.updates(
            Some(Position {
                token,
                output_frames: 0,
                position_ms: 0,
                duration_ms: None,
                label,
                estimated: false,
                completed: false,
            }),
            100,
        )
    }
}

struct Display {
    lyrics: PlaybackLyrics,
    clock: PlaybackTimeline,
}

impl Display {
    fn enqueue(
        &mut self,
        token: usize,
        words: Option<Lyrics>,
        label: &str,
        format: PcmFormat,
        offset_ms: u64,
    ) -> io::Result<()> {
        self.clock.begin(
            token,
            format,
            SourceOffset::from_milliseconds(offset_ms),
            None,
            label,
        )?;
        self.lyrics.enqueue(token, words);
        Ok(())
    }

    fn submitted(&mut self, token: usize, count: usize, active_ms: u64) -> io::Result<()> {
        self.clock.submitted(token, count, active_ms)
    }

    fn completed(&mut self, token: usize) -> io::Result<()> {
        if !self.clock.completed(token)? {
            self.lyrics.discard(token);
        }
        Ok(())
    }

    fn has_capacity(&self) -> bool {
        self.clock.has_capacity()
    }

    fn reset_output(&mut self) {
        self.clock.reset_output();
        self.lyrics.reset_output();
    }

    fn updates(
        &mut self,
        consumed_frames: Option<u64>,
        active_ms: u64,
        columns: usize,
    ) -> Vec<String> {
        self.lyrics
            .updates(self.clock.position(consumed_frames, active_ms), columns)
    }
}

fn display() -> Display {
    Display {
        lyrics: PlaybackLyrics::new(),
        clock: PlaybackTimeline::new(),
    }
}

fn format() -> PcmFormat {
    PcmFormat::new(48_000, 2).unwrap()
}

fn words(text: &str) -> Option<Lyrics> {
    lyrics::from_tag("track.flac", text)
}

fn contains(rows: &[String], text: &str) -> bool {
    rows.iter().any(|row| row.contains(text))
}

#[test]
fn queued_next_track_waits_for_consumed_frames_and_preserves_seek_offset() {
    let mut display = display();
    display
        .enqueue(1, words("[00:00]first\n[00:01]later"), "first", format(), 0)
        .unwrap();
    display.submitted(1, 48_000 * 16 * 2, 0).unwrap();
    display.completed(1).unwrap();
    display
        .enqueue(
            2,
            words("[00:00]intro\n[00:10]seek verse"),
            "second",
            format(),
            10_000,
        )
        .unwrap();
    display.submitted(2, 48_000 * 16, 0).unwrap();
    display.completed(2).unwrap();
    let rows = display.updates(Some(0), 20_000, 80);
    assert!(contains(&rows, "first"));
    assert!(!contains(&rows, "second"));
    assert!(
        display.updates(Some(0), 20_100, 80).is_empty(),
        "pause does not advance a consumed-frame clock"
    );
    assert!(contains(
        &display.updates(Some(48_000), 20_200, 80),
        "later"
    ));
    let rows = display.updates(Some(96_000), 20_300, 80);
    assert!(contains(&rows, "second"));
    assert!(contains(&rows, "seek verse"));
    assert!(!contains(&rows, "intro"));
    assert!(display.updates(Some(144_000), 20_400, 80).is_empty());
    assert!(display.lyrics.visits.is_empty());
}

#[test]
fn repeated_file_has_a_new_lyric_occurrence_on_the_continuous_output_clock() {
    let mut display = display();
    for token in [1, 2] {
        display
            .enqueue(token, words("[00:00]opening"), "same file", format(), 0)
            .unwrap();
        display.submitted(token, 48_000 * 16, 0).unwrap();
        display.completed(token).unwrap();
    }
    assert!(contains(&display.updates(Some(0), 0, 80), "opening"));
    assert!(display.updates(Some(24_000), 500, 80).is_empty());
    assert!(contains(
        &display.updates(Some(48_000), 1_000, 80),
        "opening"
    ));
}

#[test]
fn manual_transport_discards_lookahead_and_restarts_the_timeline() {
    let mut display = display();
    display
        .enqueue(
            1,
            words("[00:00]old\n[00:10]old later"),
            "old file",
            format(),
            0,
        )
        .unwrap();
    display.submitted(1, 48_000 * 16 * 20, 0).unwrap();
    assert!(contains(
        &display.updates(Some(48_000 * 12), 12_000, 80),
        "old later"
    ));
    display.reset_output();
    display
        .enqueue(2, words("[00:00]new opening"), "new file", format(), 0)
        .unwrap();
    display.submitted(2, 48_000 * 16, 0).unwrap();
    let rows = display.updates(Some(0), 0, 80);
    assert!(contains(&rows, "new opening"));
    assert!(!contains(&rows, "old"));
    assert_eq!(display.lyrics.visits.len(), 1);
}

#[test]
fn ffplay_estimate_starts_at_first_submission_and_cannot_outrun_submitted_audio() {
    let mut display = display();
    display
        .enqueue(
            1,
            words("[00:00]start\n[00:01]buffered\n[00:03]not yet"),
            "file",
            format(),
            0,
        )
        .unwrap();
    assert!(display.updates(None, 5_000, 80).is_empty());
    display.submitted(1, 48_000 * 16 * 2, 5_000).unwrap();
    let rows = display.updates(None, 5_000, 100);
    assert!(contains(&rows, "Timing estimated"));
    assert!(contains(&rows, "start"));
    assert!(display.updates(None, 5_000, 100).is_empty());
    let rows = display.updates(None, 10_000, 100);
    assert!(contains(&rows, "buffered"));
    assert!(!contains(&rows, "not yet"));
    display.submitted(1, 48_000 * 16 * 2, 10_000).unwrap();
    assert!(display.updates(None, 10_000, 100).is_empty());
    assert!(display.updates(None, 10_999, 100).is_empty());
    assert!(contains(&display.updates(None, 11_000, 100), "not yet"));
}

#[test]
fn blank_cues_clear_the_current_words_and_plain_text_is_a_bounded_preview() {
    let mut display = display();
    display
        .enqueue(1, words("[00:00]verse\n[00:01]"), "file", format(), 0)
        .unwrap();
    display.submitted(1, 48_000 * 16 * 2, 0).unwrap();
    assert!(contains(&display.updates(Some(0), 0, 80), "verse"));
    assert!(contains(
        &display.updates(Some(48_000), 1_000, 80),
        "no active words"
    ));
    display.reset_output();
    display
        .enqueue(
            2,
            words("one\ntwo\nthree\nfour\nfive"),
            "plain",
            format(),
            0,
        )
        .unwrap();
    display.submitted(2, 48_000 * 16, 0).unwrap();
    let rows = display.updates(Some(0), 0, 80);
    assert!(contains(&rows, "Untimed lyrics"));
    assert!(contains(&rows, "four"));
    assert!(!contains(&rows, "five"));
    assert!(contains(&rows, "…"));
    assert!(display.updates(Some(1), 0, 80).is_empty());
}

#[test]
fn a_mixed_cue_displays_words_even_when_blank_lines_come_first() {
    let mut display = display();
    display
        .enqueue(
            1,
            words(concat!(
                "[00:00]\n[00:00]\n[00:00]\n[00:00]\n[00:00]Main words\n",
                "[00:01]\n[00:01]\n",
            )),
            "file",
            format(),
            0,
        )
        .unwrap();
    display.submitted(1, 48_000 * 16 * 2, 0).unwrap();
    let opening = display.updates(Some(0), 0, 80);
    assert!(contains(&opening, "Main words"), "{opening:?}");
    assert!(!contains(&opening, "no active words"), "{opening:?}");
    assert!(!contains(&opening, "…"), "{opening:?}");

    let cleared = display.updates(Some(48_000), 1_000, 80);
    assert_eq!(
        cleared
            .iter()
            .filter(|row| row.contains("no active words"))
            .count(),
        1,
        "{cleared:?}"
    );
}

#[test]
fn a_catalogued_file_discovers_new_adjacent_lyrics_without_using_them_for_a_member() {
    let folder =
        std::env::temp_dir().join(format!("aede_play_adjacent_lyrics_{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let folder = folder.canonicalize().unwrap();
    let audio = folder.join("track.wav");
    std::fs::write(&audio, "fixture").unwrap();
    let metadata = std::fs::metadata(&audio).unwrap();
    let modified = metadata
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    std::fs::write(lyrics::sidecar_of(&audio), "[00:01]adjacent words").unwrap();
    let current = |tag| lyrics::CurrentTrack {
        path: &audio,
        size: metadata.len(),
        mtime: modified.as_secs(),
        mtime_subseconds: modified.subsec_nanos(),
        tag,
        sidecar: None,
    };

    let mut display = PlaybackLyrics::new();
    for (token, tag, allow_local) in [
        (1, None, true),
        (2, None, false),
        (3, Some("[00:01]embedded words"), true),
    ] {
        display
            .begin(
                token,
                &audio,
                SourceChoice {
                    current: Some(current(tag)),
                    allow_local,
                },
            )
            .unwrap();
    }
    std::fs::remove_dir_all(folder).unwrap();

    assert_eq!(
        display.visits[0].words.as_ref().unwrap().text(),
        "adjacent words"
    );
    assert!(display.visits[1].words.is_none());
    assert_eq!(
        display.visits[2].words.as_ref().unwrap().text(),
        "embedded words"
    );
}

#[test]
fn lyric_and_label_controls_cannot_inject_terminal_commands_or_overflow_the_width() {
    let mut display = display();
    display.enqueue(1, words("[00:00]\u{1b}[2J malicious\n[00:00]translated\n[00:00]three\n[00:00]four\n[00:00]five"), "\u{1b}[31m bad\nlabel", format(), 0).unwrap();
    display.submitted(1, 48_000 * 16, 0).unwrap();
    let rows = display.updates(Some(0), 0, 20);
    assert!(rows.iter().all(|row| !row.contains(['\u{1b}', '\n', '\r'])));
    assert!(rows.iter().all(|row| row.chars().count() <= 20));
    assert!(contains(&rows, "translated"));
    assert!(!contains(&rows, "five"));
    assert!(contains(&rows, "…"));
    assert_eq!(cue_text("wide", 1).chars().last(), Some('…'));
}

#[test]
fn bounded_lookahead_keeps_empty_occurrences_from_starving_playback() {
    let mut display = display();
    for token in 0..MAX_PENDING {
        display.enqueue(token, None, "empty", format(), 0).unwrap();
        display.completed(token).unwrap();
    }
    assert!(!display.has_capacity());
    assert!(
        display
            .enqueue(MAX_PENDING, None, "overflow", format(), 0)
            .is_err()
    );
    assert!(display.updates(Some(0), 0, 80).is_empty());
    assert!(display.has_capacity());
    assert!(display.lyrics.visits.is_empty());
    display
        .enqueue(MAX_PENDING + 1, None, "no words", format(), 0)
        .unwrap();
    display.submitted(MAX_PENDING + 1, 8, 0).unwrap();
    assert!(display.updates(Some(0), 0, 80).is_empty());
    display.submitted(MAX_PENDING + 1, 8, 0).unwrap();
    assert!(contains(
        &display.updates(Some(0), 0, 80),
        "No local lyrics"
    ));
}

struct ImmediatelyConsumedOutput {
    bytes: Vec<u8>,
}

impl Write for ImmediatelyConsumedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl super::super::PlaybackOutput for ImmediatelyConsumedOutput {
    fn consumed_frames(&self) -> Option<u64> {
        Some(self.bytes.len() as u64 / 16)
    }

    fn pause(&self) -> super::super::Res {
        Ok(())
    }

    fn resume(&self) -> super::super::Res {
        Ok(())
    }
}

#[test]
fn flushing_delayed_src_releases_full_lyric_lookahead_without_losing_occurrences() {
    use aede_core::playback::session::{PcmSession, SessionBlock};
    use aede_dsp::ToneControls;

    use super::super::session::{Submitted, submit_block};
    use super::super::{PlaybackClock, PlaybackEnd, PlaybackOutput};

    fn submit(
        block: SessionBlock<'_>,
        output: &mut ImmediatelyConsumedOutput,
        clock: &mut PlaybackClock,
        completions: &mut Vec<usize>,
    ) {
        let result = submit_block(block, output, None, clock, |event| {
            if let Submitted::Complete { span, .. } = event
                && span.complete
            {
                completions.push(span.token);
            }
            Ok(())
        });
        assert_eq!(result.unwrap(), PlaybackEnd::Natural);
    }

    let input = PcmFormat::new(44_100, 2).unwrap();
    let mut session = PcmSession::new(input, 48_000, ToneControls::FLAT).unwrap();
    let output_format = session.output_format();
    let mut clock = PlaybackClock::new();
    clock.lyrics = Some(PlaybackLyrics::new());
    clock.timeline = Some(PlaybackTimeline::new());
    let mut output = ImmediatelyConsumedOutput { bytes: Vec::new() };
    let mut completions = Vec::new();
    for token in 1..=MAX_PENDING {
        clock
            .timeline
            .as_mut()
            .unwrap()
            .begin(token, output_format, SourceOffset::ZERO, None, "short")
            .unwrap();
        clock.lyrics.as_mut().unwrap().enqueue(token, None);
        session.begin_track(token, 0.0).unwrap();
        submit(
            session.push_source(&[0.125, -0.125]).unwrap(),
            &mut output,
            &mut clock,
            &mut completions,
        );
        submit(
            session.end_track().unwrap(),
            &mut output,
            &mut clock,
            &mut completions,
        );
    }
    assert!(
        output.bytes.is_empty(),
        "conversion still needs more source"
    );
    assert!(completions.is_empty(), "no source boundary has emerged yet");
    assert!(!clock.timeline.as_ref().unwrap().has_capacity());

    submit(
        session.finish().unwrap(),
        &mut output,
        &mut clock,
        &mut completions,
    );
    let consumed = output.consumed_frames().unwrap();
    let expected_first_group = (MAX_PENDING as u64 * 48_000).div_ceil(44_100);
    assert_eq!(consumed, expected_first_group);
    let position = clock.timeline.as_mut().unwrap().position(Some(consumed), 0);
    clock.lyrics.as_mut().unwrap().updates(position, 80);
    assert!(clock.timeline.as_ref().unwrap().has_capacity());
    assert!(clock.lyrics.as_ref().unwrap().visits.is_empty());

    let token = MAX_PENDING + 1;
    clock
        .timeline
        .as_mut()
        .unwrap()
        .begin(
            token,
            output_format,
            SourceOffset::ZERO,
            None,
            "after flush",
        )
        .unwrap();
    clock.lyrics.as_mut().unwrap().enqueue(token, None);
    let mut session = PcmSession::new(input, 48_000, ToneControls::FLAT).unwrap();
    session.begin_track(token, 0.0).unwrap();
    submit(
        session.push_source(&[0.125, -0.125]).unwrap(),
        &mut output,
        &mut clock,
        &mut completions,
    );
    submit(
        session.end_track().unwrap(),
        &mut output,
        &mut clock,
        &mut completions,
    );
    let empty_token = token + 1;
    clock
        .timeline
        .as_mut()
        .unwrap()
        .begin(
            empty_token,
            output_format,
            SourceOffset::ZERO,
            None,
            "empty after flush",
        )
        .unwrap();
    clock
        .lyrics
        .as_mut()
        .unwrap()
        .enqueue(empty_token, words("[00:00]unheard"));
    session.begin_track(empty_token, 0.0).unwrap();
    submit(
        session.end_track().unwrap(),
        &mut output,
        &mut clock,
        &mut completions,
    );
    submit(
        session.finish().unwrap(),
        &mut output,
        &mut clock,
        &mut completions,
    );
    let consumed = output.consumed_frames().unwrap();
    assert_eq!(consumed, expected_first_group + 48_000u64.div_ceil(44_100));
    assert_eq!(completions, (1..=empty_token).collect::<Vec<_>>());
    let position = clock.timeline.as_mut().unwrap().position(Some(consumed), 0);
    assert_eq!(position.unwrap().token, token);
    clock.lyrics.as_mut().unwrap().updates(position, 80);
    assert!(clock.lyrics.as_ref().unwrap().visits.is_empty());
    assert!(
        output
            .bytes
            .as_chunks::<8>()
            .0
            .iter()
            .all(|bytes| f64::from_le_bytes(*bytes).is_finite())
    );
}

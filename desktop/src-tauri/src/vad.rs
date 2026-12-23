//! Detect speech for silence trimming and estimated dictation time.
//!
//! whisper decodes in 30-second windows, so the saving is not proportional
//! to the silence removed — it only materialises when a whole window
//! disappears. On a typical 16-second dictation this changes nothing. It was
//! accepted with that understood: a small win is still a win, and the same
//! dependency is what future incremental transcription needs to cut audio on
//! a pause rather than mid-word.
//!
//! The failure mode to design against is clipping the first consonant, which
//! costs far more than the fraction of a second it saves. Three guards:
//!
//! - a generous margin around detected speech,
//! - no trimming at all when nothing was detected as speech (transcribing
//!   too much beats transcribing nothing),
//! - no trimming unless it removes enough to be worth the risk.

use std::ops::Range;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use serde_json::Value;

/// Config key: trim silence before transcription.
const CONFIG_ENABLED: &str = "trim_silence";

/// Frame size earshot requires: 256 samples = 16 ms at 16 kHz.
const FRAME: usize = 256;
/// Score above which a frame counts as speech. The crate's own guidance.
const SPEECH_THRESHOLD: f32 = 0.5;
/// Margin kept on each side of the detected speech. The plan calls for
/// 200–300 ms; the middle of that range is comfortably more than the attack
/// of a plosive.
const PADDING_MS: usize = 250;
/// Keep pauses up to one second as part of a spoken phrase.
const MAX_SHORT_PAUSE_SAMPLES: usize = 16_000;
/// Don't bother unless this much is removed. Shaving 200 ms off a
/// 16-second recording buys nothing measurable and still carries the risk
/// of having cut the wrong 200 ms.
const MIN_SAVING_SECONDS: f32 = 1.0;

const SAMPLE_RATE: usize = 16_000;

/// GigaAM's short-form path is intended for at most 25 seconds, and so are
/// most offline models' training utterances.
pub(crate) const FRAGMENT_SECONDS: usize = 25;

fn is_speech(score: f32) -> bool {
    score > SPEECH_THRESHOLD
}

/// Split a recording into fragments of at most `max_seconds`. Keep every
/// sample exactly once, preferring the middle of a pause near four fifths of
/// the limit.
pub(crate) fn recognition_segments_unless(
    samples: &[f32],
    max_seconds: usize,
    cached: Option<&SpeechFrames>,
    mut cancelled: impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    if cancelled() {
        return None;
    }
    if samples.len() <= max_seconds * SAMPLE_RATE {
        return Some(std::iter::once(0..samples.len()).collect());
    }
    let mut detector;
    let flags = match cached.and_then(|cache| cache.for_audio(samples)) {
        Some(flags) => flags,
        None => {
            detector = FragmentDetector::default();
            detector.extend(samples, &mut cancelled)?;
            &detector.frames
        }
    };
    find_segments(samples, flags, max_seconds, cancelled)
}

/// Wait beyond the cut to reduce wasted work when trailing silence is trimmed.
pub(crate) const MULTILINGUAL_GUARD: usize = 2 * SAMPLE_RATE;

// The energy tie-breaker at the right edge reads two more frames.
pub(crate) const FRAGMENT_WINDOW: usize = FRAGMENT_SECONDS * SAMPLE_RATE + 2 * FRAME;

fn frame_energy(frame: &[f32]) -> f64 {
    frame.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / FRAME as f64
}

pub(crate) struct FragmentDetector {
    detector: Box<earshot::Detector>,
    frames: Vec<bool>,
}

impl Default for FragmentDetector {
    fn default() -> Self {
        Self {
            detector: earshot::Detector::default_boxed(),
            frames: Vec::new(),
        }
    }
}

impl FragmentDetector {
    fn extend(&mut self, samples: &[f32], mut cancelled: impl FnMut() -> bool) -> Option<()> {
        let unseen = samples.get(self.frames.len() * FRAME..)?;
        self.frames.reserve(unseen.len() / FRAME);
        for frame in unseen.chunks_exact(FRAME) {
            if cancelled() {
                return None;
            }
            self.frames
                .push(is_speech(self.detector.predict_f32(frame)));
        }
        (!cancelled()).then_some(())
    }

    /// Each window begins at the previous frame-aligned cut. Keep the lookahead
    /// and the detector's recurrent state, without retaining any recorded audio.
    pub(crate) fn advance(
        &mut self,
        samples: &[f32],
        mut cancelled: impl FnMut() -> bool,
    ) -> Option<usize> {
        let window = samples.get(..FRAGMENT_WINDOW)?;
        self.extend(window, &mut cancelled)?;
        let end = find_segments(window, &self.frames, FRAGMENT_SECONDS, cancelled)?[0].end;
        self.frames.drain(..end / FRAME);
        Some(end)
    }
}

fn find_segments(
    samples: &[f32],
    frames: &[bool],
    max_seconds: usize,
    mut cancelled: impl FnMut() -> bool,
) -> Option<Vec<Range<usize>>> {
    let chunks = samples.as_chunks::<FRAME>().0;
    debug_assert_eq!(chunks.len(), frames.len());
    let ranges = split_ranges(samples.len(), frames, max_seconds, |index| {
        (!cancelled()).then(|| frame_energy(&chunks[index]))
    })?;
    (!cancelled()).then_some(ranges)
}

fn split_ranges(
    length: usize,
    frames: &[bool],
    max_seconds: usize,
    mut energy: impl FnMut(usize) -> Option<f64>,
) -> Option<Vec<Range<usize>>> {
    const MIN_PAUSE_FRAMES: usize = 16; // 256 ms, leaving room on both sides.
    let max_len = max_seconds * SAMPLE_RATE;
    let (min_len, target_len) = (max_len * 3 / 5, max_len * 4 / 5);
    let mut ranges = Vec::new();
    let mut start = 0;
    while length - start > max_len {
        let low = (start + min_len).div_ceil(FRAME);
        let high = ((start + max_len) / FRAME).min(frames.len());
        let target = (start + target_len) / FRAME;
        let mut pause_start = low;
        let mut best_pause = None;
        for (offset, speech) in frames[low..high]
            .iter()
            .copied()
            .chain(std::iter::once(true))
            .enumerate()
        {
            let i = low + offset;
            if speech {
                if i - pause_start >= MIN_PAUSE_FRAMES {
                    let midpoint = (pause_start + i) / 2;
                    if best_pause
                        .is_none_or(|best: usize| midpoint.abs_diff(target) < best.abs_diff(target))
                    {
                        best_pause = Some(midpoint);
                    }
                }
                pause_start = i + 1;
            }
        }
        // Continuous speech has no guaranteed word boundary. Choose a quiet
        // 80 ms neighbourhood instead of an arbitrary fixed-time cut; no
        // overlap means stitching cannot delete deliberate word repetitions.
        let cut_frame = if let Some(midpoint) = best_pause {
            midpoint
        } else {
            // Only a window with no pause needs its energies. Preserve the
            // original summation order for ties and the two-frame lookahead.
            let first = low.saturating_sub(2);
            let stop = (high + 2).min(frames.len());
            let mut energies = Vec::with_capacity(stop - first);
            for index in first..stop {
                energies.push(energy(index)?);
            }
            let cost = |i: usize| {
                energies[i.saturating_sub(2) - first..(i + 3).min(stop) - first]
                    .iter()
                    .sum::<f64>()
            };
            (low..high)
                .min_by(|&a, &b| {
                    cost(a)
                        .total_cmp(&cost(b))
                        .then_with(|| a.abs_diff(target).cmp(&b.abs_diff(target)))
                })
                .unwrap_or(target)
        };
        let end = cut_frame * FRAME;
        ranges.push(start..end);
        start = end;
    }
    ranges.push(start..length);
    Some(ranges)
}

pub fn enabled(config: &Value) -> bool {
    config
        .get(CONFIG_ENABLED)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Estimated active speech for dictation statistics.
#[derive(Debug)]
pub enum SpeechTiming {
    Ready(Option<f64>),
    /// Detector pass running beside inference. `resolve` waits for it if
    /// the pass is still running when recognition finishes.
    Running(std::thread::JoinHandle<Option<f64>>),
}

impl SpeechTiming {
    /// Collect the estimate once inference is done. By then a running pass
    /// has normally finished; a panicked one counts as no detection.
    pub fn resolve(self) -> Option<f64> {
        match self {
            Self::Ready(seconds) => seconds,
            Self::Running(handle) => handle.join().unwrap_or_else(|_| {
                log::warn!("speech analysis panicked");
                None
            }),
        }
    }

    fn start(audio: &Arc<Vec<f32>>, cancel_flag: Arc<AtomicBool>) -> Self {
        let samples = Arc::clone(audio);
        let running_flag = Arc::clone(&cancel_flag);
        std::thread::Builder::new()
            .name("speech-timing".into())
            .spawn(move || {
                analyze_speech_unless(&samples, || running_flag.load(Ordering::Acquire))
                    .ok()
                    .flatten()
                    .map(|analysis| analysis.active_seconds)
            })
            .map(Self::Running)
            .unwrap_or_else(|error| {
                log::warn!("speech analysis thread unavailable: {error}");
                Self::Ready(
                    analyze_speech_unless(audio, || cancel_flag.load(Ordering::Acquire))
                        .ok()
                        .flatten()
                        .map(|analysis| analysis.active_seconds),
                )
            })
    }
}

/// Decisions of the recurrent detector used during trimming. They are valid
/// only for the same recording with the same starting sample.
#[derive(Debug)]
pub struct SpeechFrames {
    audio: std::sync::Weak<Vec<f32>>,
    flags: Vec<bool>,
}

impl SpeechFrames {
    fn for_audio(&self, samples: &[f32]) -> Option<&[bool]> {
        let audio = self.audio.upgrade()?;
        std::ptr::eq(audio.as_slice(), samples).then_some(&self.flags)
    }
}

/// A dictation's audio ready for speech recognition.
pub struct PreparedDictation {
    pub audio: Arc<Vec<f32>>,
    /// Where `audio` starts in the recording: the silence trimmed off its front.
    pub offset: usize,
    pub timing: SpeechTiming,
    pub frames: Option<SpeechFrames>,
}

/// Analyze speech and optionally trim its outer bounds.
///
/// Without trimming nothing waits for the detector: timing runs on its own
/// thread while the engine transcribes.
/// Returns the original `Arc` untouched in every case where nothing is
/// trimmed, so the common path copies nothing.
///
/// Cancellation is checked between detector frames. `None` means cancelled;
/// no detected speech still preserves the full recording.
pub fn prepare_dictation_unless(
    config: Option<&Value>,
    audio: Arc<Vec<f32>>,
    cancel_flag: Arc<AtomicBool>,
) -> Option<PreparedDictation> {
    if cancel_flag.load(Ordering::Acquire) {
        return None;
    }
    if !config.is_some_and(enabled) {
        let timing = SpeechTiming::start(&audio, cancel_flag);
        return Some(PreparedDictation {
            audio,
            offset: 0,
            timing,
            frames: None,
        });
    }
    // One detector pass serves both metrics and trimming. Timing is independent
    // of the trim preference, and never removes internal pauses from STT audio.
    let mut flags = (audio.len() > FRAGMENT_SECONDS * SAMPLE_RATE)
        .then(|| Vec::with_capacity(audio.len() / FRAME));
    let analysis = analyze_with_frames(
        &audio,
        || cancel_flag.load(Ordering::Acquire),
        |speech| {
            if let Some(flags) = &mut flags {
                flags.push(speech);
            }
        },
    )
    .ok()?;
    let timing = SpeechTiming::Ready(analysis.as_ref().map(|value| value.active_seconds));
    let (audio, offset) = match trim_decision(audio.len(), analysis.map(|value| value.range)) {
        Some((range, removed)) => {
            log::info!(
                "trimmed {removed:.1}s of silence ({:.1}s → {:.1}s)",
                audio.len() as f32 / SAMPLE_RATE as f32,
                range.len() as f32 / SAMPLE_RATE as f32
            );
            let offset = range.start;
            (Arc::new(audio[range].to_vec()), offset)
        }
        None => (audio, 0),
    };
    // Trimming the tail leaves complete frames intact. A leading trim changes
    // the initial detector state, even when it happens to be frame-aligned.
    let frames = flags
        .filter(|_| offset == 0 && audio.len() > FRAGMENT_SECONDS * SAMPLE_RATE)
        .map(|mut flags| {
            flags.truncate(audio.len() / FRAME);
            SpeechFrames {
                audio: Arc::downgrade(&audio),
                flags,
            }
        });
    Some(PreparedDictation {
        audio,
        offset,
        timing,
        frames,
    })
}

/// The pure half of [`prepare_dictation_unless`]: decide whether to trim to
/// `range` and report how many seconds that saves. `None` when nothing was
/// detected or the saving is below [`MIN_SAVING_SECONDS`].
fn trim_decision(audio_len: usize, range: Option<Range<usize>>) -> Option<(Range<usize>, f32)> {
    let range = range?;
    let removed = (audio_len - range.len()) as f32 / SAMPLE_RATE as f32;
    (removed >= MIN_SAVING_SECONDS).then_some((range, removed))
}

/// Only count leading silence that would justify trimming even if there were
/// no trailing silence. The final pass checks the actual offset again.
pub(crate) fn leading_trim(
    samples: &[f32],
    require_stable: bool,
    cancelled: impl Fn() -> bool,
) -> Option<usize> {
    let mut detector = earshot::Detector::default_boxed();
    for (index, frame) in samples.chunks_exact(FRAME).enumerate() {
        if cancelled() {
            return None;
        }
        if is_speech(detector.predict_f32(frame)) {
            let start = speech_range_from_frames(samples.len(), index, index).start;
            let trim = trim_decision(samples.len(), Some(start..samples.len()));
            // The final offset can still change if trailing silence pushes a
            // small leading gap over the trimming threshold.
            if require_stable && start > 0 && trim.is_none() {
                return None;
            }
            return Some(trim.map_or(0, |(range, _)| range.start));
        }
    }
    None
}

/// Outer bounds for STT and duration of phrases with short pauses for statistics.
struct SpeechAnalysis {
    range: Range<usize>,
    active_seconds: f64,
}

#[derive(Debug)]
struct AnalysisCancelled;

fn analyze_speech_unless(
    samples: &[f32],
    cancelled: impl FnMut() -> bool,
) -> Result<Option<SpeechAnalysis>, AnalysisCancelled> {
    analyze_with_frames(samples, cancelled, |_| {})
}

fn analyze_with_frames(
    samples: &[f32],
    mut cancelled: impl FnMut() -> bool,
    mut record: impl FnMut(bool),
) -> Result<Option<SpeechAnalysis>, AnalysisCancelled> {
    let started = std::time::Instant::now();
    if cancelled() {
        return Err(AnalysisCancelled);
    }
    if samples.len() < FRAME {
        return Ok(None);
    }
    // The detector holds a large amount of state; `default_boxed` builds it
    // on the heap instead of blowing a few kilobytes of stack.
    let mut detector = earshot::Detector::default_boxed();

    let mut was_cancelled = false;
    let frames = samples
        .as_chunks::<FRAME>()
        .0
        .iter()
        .enumerate()
        .take_while(|_| {
            was_cancelled = cancelled();
            !was_cancelled
        })
        .filter_map(|(index, frame)| {
            let speech = is_speech(detector.predict_f32(frame));
            record(speech);
            speech.then_some(index)
        });
    let analysis = analyze_speech_frames(samples.len(), frames);
    if was_cancelled || cancelled() {
        return Err(AnalysisCancelled);
    }
    log::debug!(
        "speech analysis: audio_seconds={:.3} elapsed_ms={:.3}",
        samples.len() as f64 / SAMPLE_RATE as f64,
        started.elapsed().as_secs_f64() * 1000.0
    );
    Ok(analysis)
}

fn analyze_speech_frames(
    total_len: usize,
    mut frames: impl Iterator<Item = usize>,
) -> Option<SpeechAnalysis> {
    let first = frames.next()?;
    let mut last = first;
    let mut phrase_start = first;
    let mut active_samples = 0;
    for frame in frames {
        if (frame - last - 1) * FRAME > MAX_SHORT_PAUSE_SAMPLES {
            active_samples += speech_range_from_frames(total_len, phrase_start, last).len();
            phrase_start = frame;
        }
        last = frame;
    }
    active_samples += speech_range_from_frames(total_len, phrase_start, last).len();
    Some(SpeechAnalysis {
        range: speech_range_from_frames(total_len, first, last),
        active_seconds: active_samples as f64 / SAMPLE_RATE as f64,
    })
}

/// Turn the first/last speech frame indices into a padded, input-clamped
/// sample range.
fn speech_range_from_frames(total_len: usize, first: usize, last: usize) -> Range<usize> {
    let padding = PADDING_MS * SAMPLE_RATE / 1000;
    let start = (first * FRAME).saturating_sub(padding);
    let end = ((last + 1) * FRAME + padding).min(total_len);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn segment_ranges(length: usize, frames: &[(bool, f64)], limit: usize) -> Vec<Range<usize>> {
        let speech: Vec<_> = frames.iter().map(|frame| frame.0).collect();
        split_ranges(length, &speech, limit, |i| Some(frames[i].1)).unwrap()
    }

    fn recognition_segments(samples: &[f32], max_seconds: usize) -> Vec<Range<usize>> {
        recognition_segments_unless(samples, max_seconds, None, || false).unwrap()
    }

    fn analyze_speech(samples: &[f32]) -> Option<SpeechAnalysis> {
        analyze_speech_unless(samples, || false).unwrap()
    }

    fn prepare_dictation(config: Option<&Value>, audio: Arc<Vec<f32>>) -> PreparedDictation {
        prepare_dictation_unless(config, audio, Arc::new(AtomicBool::new(false))).unwrap()
    }

    #[test]
    fn only_long_unshifted_audio_can_reuse_speech_frames() {
        let config = json!({});
        let long = Arc::new(vec![0.0; FRAGMENT_SECONDS * SAMPLE_RATE + 37]);
        let prepared = prepare_dictation(Some(&config), Arc::clone(&long));
        let cached = prepared.frames.as_ref().unwrap();
        assert_eq!(cached.for_audio(&long).unwrap().len(), long.len() / FRAME);
        assert!(cached.for_audio(&long[1..]).is_none());
        assert!(cached.for_audio(&long.to_vec()).is_none());
        let segments = recognition_segments_unless(&long, FRAGMENT_SECONDS, Some(cached), || false);
        assert_eq!(
            segments.unwrap(),
            recognition_segments(&long, FRAGMENT_SECONDS)
        );
        let mut calls = 0;
        assert!(
            recognition_segments_unless(&long, FRAGMENT_SECONDS, Some(cached), || {
                calls += 1;
                calls == 2
            })
            .is_none()
        );
        assert_eq!(calls, 2);
        let short = Arc::new(silence(FRAGMENT_SECONDS as f32));
        assert!(prepare_dictation(Some(&config), short).frames.is_none());
        let untrimmed = prepare_dictation(Some(&json!({"trim_silence": false})), long);
        assert!(untrimmed.frames.is_none());
        untrimmed.timing.resolve();
    }

    #[test]
    fn short_leading_gap_can_still_be_trimmed_when_the_tail_is_unknown() {
        let mut audio = silence(0.8);
        audio.extend(tone(2.0));
        assert_eq!(leading_trim(&audio, false, || false), Some(0));
        assert_eq!(leading_trim(&audio, true, || false), None);
        let mut stable = silence(2.0);
        stable.extend(tone(2.0));
        let offset = leading_trim(&stable, true, || false).unwrap();
        assert!(offset > 0);
        assert_eq!(Some(offset), leading_trim(&stable, false, || false));
    }

    #[test]
    fn leading_silence_invalidates_the_detector_history() {
        let mut samples = silence(2.0);
        for _ in 0..15 {
            samples.extend(tone(1.0));
            samples.extend(silence(1.0));
        }
        let trimmed = prepare_dictation(Some(&json!({})), Arc::new(samples));
        assert!(trimmed.offset > 0);
        assert!(trimmed.audio.len() > FRAGMENT_SECONDS * SAMPLE_RATE);
        assert!(trimmed.frames.is_none());
    }

    #[test]
    fn speech_requires_a_score_strictly_above_half() {
        assert!(!is_speech(0.5_f32.next_down()));
        assert!(!is_speech(0.5));
        assert!(is_speech(0.5_f32.next_up()));
    }

    #[test]
    fn successive_windows_choose_the_same_cuts_as_the_complete_recording() {
        let mut audio = tone(88.0);
        for second in [19, 39, 61] {
            audio[second * SAMPLE_RATE..(second + 1) * SAMPLE_RATE].fill(0.0);
        }
        let final_ranges = recognition_segments(&audio, FRAGMENT_SECONDS);
        let mut detector = FragmentDetector::default();
        let mut start = 0;
        for range in &final_ranges[..final_ranges.len() - 1] {
            let window = &audio[start..start + FRAGMENT_WINDOW];
            assert_eq!(
                detector.advance(&window[..window.len() - 1], || false),
                None
            );
            let len = detector.advance(window, || false).unwrap();
            assert_eq!(start..start + len, *range);
            start += len;
        }
        assert!(start >= 3 * 15 * SAMPLE_RATE);
        assert_eq!(detector.advance(&audio[start..], || false), None);
    }

    #[test]
    fn fragment_frames_preserve_mean_square_energy_and_detect_speech() {
        let mut detector = FragmentDetector::default();
        let mut audio = vec![0.0; FRAME];
        audio.extend(tone(2.0));
        audio.extend([0.5; FRAME]);
        detector.extend(&audio, || false).unwrap();
        assert!(!detector.frames[0]);
        assert!(detector.frames.contains(&true));
        assert_eq!(frame_energy(&audio[..FRAME]), 0.0);
        assert_eq!(frame_energy(&audio[audio.len() - FRAME..]), 0.25);
    }

    #[test]
    fn energy_is_only_requested_within_uninterrupted_speech_and_can_be_cancelled() {
        let length = 300 * FRAME;
        let mut flags = vec![false; 300];
        let cuts = split_ranges(length, &flags, 4, |_| panic!("unexpected energy read")).unwrap();
        assert_eq!(cuts, [0..200 * FRAME, 200 * FRAME..length]);
        flags.fill(true);
        let mut visited = Vec::new();
        let aborted = split_ranges(length, &flags, 4, |i| {
            visited.push(i);
            (i < 152).then_some(0.0)
        });
        assert!(aborted.is_none());
        assert_eq!(visited, [148, 149, 150, 151, 152]);
    }

    #[test]
    fn longform_prefers_pauses_and_preserves_every_sample() {
        let length = 67 * SAMPLE_RATE + 123;
        let mut frames = vec![(true, 1.0); length / FRAME];
        for second in [18, 39, 59] {
            for frame in
                &mut frames[second * SAMPLE_RATE / FRAME..(second + 1) * SAMPLE_RATE / FRAME]
            {
                *frame = (false, 0.0);
            }
        }
        let ranges = segment_ranges(length, &frames, FRAGMENT_SECONDS);
        assert_eq!(ranges.len(), 4);
        assert_eq!(ranges.first().unwrap().start, 0);
        assert_eq!(ranges.last().unwrap().end, length);
        for pair in ranges.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
            assert!(!frames[pair[0].end / FRAME].0);
        }
        assert!(ranges.iter().all(|range| range.len() <= 25 * SAMPLE_RATE));
        assert_eq!(ranges.iter().map(Range::len).sum::<usize>(), length);
    }

    #[test]
    fn a_clip_at_the_limit_skips_detection_and_keeps_every_sample() {
        let samples = vec![0.0; 4 * SAMPLE_RATE];
        let mut checks = 0;
        let ranges = recognition_segments_unless(&samples, 4, None, || {
            checks += 1;
            checks > 1
        })
        .unwrap();
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0], 0..samples.len());
    }

    #[test]
    fn equally_close_pauses_prefer_the_first_and_ignore_short_gaps() {
        // Four seconds is 250 frames, with a preferred cut at frame 200.
        let mut frames = vec![(true, 1.0); 300];
        frames[160..176].fill((false, 0.0));
        frames[193..208].fill((false, 0.0));
        frames[224..240].fill((false, 0.0));
        let end = frames.len() * FRAME;
        assert_eq!(
            segment_ranges(end, &frames, 4),
            [0..168 * FRAME, 168 * FRAME..end]
        );
        frames[192] = (false, 0.0);
        assert_eq!(
            segment_ranges(end, &frames, 4),
            [0..200 * FRAME, 200 * FRAME..end]
        );
    }

    #[test]
    fn continuous_speech_uses_the_quietest_window_inside_the_allowed_interval() {
        // The tail after frame 150 fits the four-second limit exactly.
        let mut frames = vec![(true, 1.0); 400];
        frames[90..95].fill((true, 0.0));
        frames[148..153].fill((true, 0.1));
        let end = frames.len() * FRAME;
        assert_eq!(
            segment_ranges(end, &frames, 4),
            [0..150 * FRAME, 150 * FRAME..end]
        );
    }

    #[test]
    fn a_longer_limit_cuts_at_the_pause_nearest_four_fifths() {
        let length = 250 * SAMPLE_RATE;
        let mut frames = vec![(true, 1.0); length / FRAME];
        for second in [80, 95, 190] {
            for frame in
                &mut frames[second * SAMPLE_RATE / FRAME..(second + 1) * SAMPLE_RATE / FRAME]
            {
                *frame = (false, 0.0);
            }
        }
        let ranges = segment_ranges(length, &frames, 120);
        let cuts: Vec<usize> = ranges[..ranges.len() - 1]
            .iter()
            .map(|range| range.end / SAMPLE_RATE)
            .collect();
        assert_eq!(cuts, [95, 190]);
        assert_eq!(ranges.iter().map(Range::len).sum::<usize>(), length);
    }

    #[test]
    fn continuous_speech_and_silence_have_bounded_fragments_and_keep_the_tail() {
        for (limit, lengths) in [
            (FRAGMENT_SECONDS, [26, 51, 121, 600]),
            (120, [121, 239, 600, 3600]),
        ] {
            for speech in [true, false] {
                for seconds in lengths {
                    let length = seconds * SAMPLE_RATE + 17;
                    let frames = vec![(speech, 1.0); length / FRAME];
                    let ranges = segment_ranges(length, &frames, limit);
                    assert!(ranges
                        .iter()
                        .all(|r| !r.is_empty() && r.len() <= limit * SAMPLE_RATE));
                    assert!(ranges.len() > 1);
                    assert_eq!(ranges.iter().map(Range::len).sum::<usize>(), length);
                    assert_eq!(ranges.last().unwrap().end, length);
                }
            }
            for length in [0, 1, limit * SAMPLE_RATE] {
                let ranges = recognition_segments(&vec![0.0; length], limit);
                assert_eq!(ranges.len(), 1);
                assert_eq!(ranges[0], 0..length);
            }
        }
    }

    /// A tone loud enough to read as speech-ish energy. Not real speech —
    /// these tests are about the trimming arithmetic and the guards, not
    /// about the detector's accuracy.
    fn tone(seconds: f32) -> Vec<f32> {
        let count = (seconds * SAMPLE_RATE as f32) as usize;
        (0..count)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                0.4 * (2.0 * std::f32::consts::PI * 180.0 * t).sin()
                    + 0.2 * (2.0 * std::f32::consts::PI * 950.0 * t).sin()
            })
            .collect()
    }

    fn speech_range(samples: &[f32]) -> Option<Range<usize>> {
        analyze_speech(samples).map(|value| value.range)
    }

    fn trim_for_test(config: &Value, audio: Arc<Vec<f32>>) -> Arc<Vec<f32>> {
        prepare_dictation(Some(config), audio).audio
    }

    fn silence(seconds: f32) -> Vec<f32> {
        vec![0.0; (seconds * SAMPLE_RATE as f32) as usize]
    }

    #[test]
    fn enabled_by_default_and_switchable() {
        assert!(enabled(&json!({})));
        assert!(!enabled(&json!({ "trim_silence": false })));
    }

    #[test]
    fn cancelled_preparation_returns_no_audio_or_background_work() {
        for config in [None, Some(json!({})), Some(json!({"trim_silence": false}))] {
            let audio = Arc::new(tone(2.0));
            let flag = Arc::new(AtomicBool::new(true));
            assert!(prepare_dictation_unless(config.as_ref(), Arc::clone(&audio), flag).is_none());
            assert_eq!(Arc::strong_count(&audio), 1);
        }
    }

    #[test]
    fn only_a_complete_frame_starts_cancellable_detection() {
        for len in [FRAME - 1, FRAME] {
            let mut first = true;
            let result =
                analyze_speech_unless(&[0.0; FRAME][..len], || !std::mem::take(&mut first));
            assert_eq!(result.is_err(), len == FRAME);
        }
    }

    #[test]
    fn cancellation_during_detection_discards_partial_bounds_and_timing() {
        let audio = tone(3.0);
        let mut checks = 0;
        let result = analyze_speech_unless(&audio, || {
            checks += 1;
            checks == 12
        });
        assert!(result.is_err());
        assert_eq!(checks, 12, "detection stops at the first cancelled frame");
    }

    #[test]
    fn cancellation_during_longform_analysis_returns_no_partial_segments() {
        let audio = tone(26.0);
        let mut checks = 0;
        let ranges = recognition_segments_unless(&audio, FRAGMENT_SECONDS, None, || {
            checks += 1;
            checks == 12
        });
        assert!(ranges.is_none());
        assert_eq!(checks, 12);
        for length in [0, 1, SAMPLE_RATE] {
            assert!(
                recognition_segments_unless(&audio[..length], FRAGMENT_SECONDS, None, || true)
                    .is_none()
            );
        }
    }

    #[test]
    fn background_statistics_observe_the_same_cancellation_flag() {
        let audio = Arc::new(tone(2.0));
        let timing = SpeechTiming::start(&audio, Arc::new(AtomicBool::new(true)));
        assert_eq!(timing.resolve(), None);
        assert_eq!(Arc::strong_count(&audio), 1);
    }

    #[test]
    fn pure_silence_is_never_trimmed() {
        // Returning a range here would mean handing whisper an empty slice.
        // Better to let it decide there is nothing to transcribe.
        assert_eq!(speech_range(&silence(3.0)), None);
    }

    #[test]
    fn too_short_to_frame_is_left_alone() {
        assert_eq!(speech_range(&vec![0.5; 100]), None);
    }

    #[test]
    fn disabled_returns_the_same_allocation() {
        let audio = Arc::new(silence(2.0));
        let out = trim_for_test(&json!({ "trim_silence": false }), Arc::clone(&audio));
        assert!(Arc::ptr_eq(&audio, &out));
    }

    #[test]
    fn silence_only_recording_survives_intact() {
        let audio = Arc::new(silence(5.0));
        let out = trim_for_test(&json!({}), Arc::clone(&audio));
        assert!(
            Arc::ptr_eq(&audio, &out),
            "silence must not be trimmed away"
        );
    }

    #[test]
    fn early_trim_keeps_the_first_window_when_speech_starts_immediately() {
        let mut audio = tone(2.0);
        audio.resize(FRAGMENT_WINDOW, 0.0);
        let mut early = crate::sherpa::EarlyFragments::new("gigaam-v4".into());
        early.prepare(0, &audio, true, || false, |_| Ok("first".into()));
        let prepared = early.for_model("gigaam-v4");
        assert_eq!(prepared.len(), 1);
        assert_eq!(prepared[0].0.start, 0);
        assert_eq!(prepared[0].1, "first");
    }

    #[test]
    fn leading_silence_aligns_early_audio_with_the_final_trim() {
        let mut audio = silence(2.0);
        audio.extend(tone(28.0));
        let prepared = prepare_dictation(Some(&json!({})), Arc::new(audio.clone()));
        assert!(prepared.offset > 0);
        let mut early = crate::sherpa::EarlyFragments::new("gigaam-v4".into());
        early.prepare(
            0,
            &audio[..FRAGMENT_WINDOW],
            true,
            || false,
            |_| panic!("still waiting for the first complete window"),
        );
        let start = early.next_start("gigaam-v4").unwrap();
        assert_eq!(start, prepared.offset);
        assert!(!early.matches_offset(0));
        assert!(early.matches_offset(prepared.offset));
        let first = &recognition_segments(&prepared.audio, FRAGMENT_SECONDS)[0];
        early.prepare(
            start,
            &audio[start..start + FRAGMENT_WINDOW],
            true,
            || false,
            |samples| {
                assert_eq!(samples, &prepared.audio[first.clone()]);
                Ok("фраза".into())
            },
        );
        assert_eq!(early.for_model("gigaam-v4")[0].0, *first);
    }

    #[test]
    fn offset_locates_trimmed_audio_in_the_recording() {
        let mut audio = silence(2.0);
        audio.extend(tone(2.0));
        audio.extend(silence(2.0));
        let prepared = prepare_dictation(Some(&json!({})), Arc::new(audio.clone()));
        assert!(prepared.offset > 0, "leading silence was kept");
        let end = prepared.offset + prepared.audio.len();
        assert_eq!(&audio[prepared.offset..end], &prepared.audio[..]);
    }

    #[test]
    fn small_savings_are_not_worth_the_risk() {
        // 0.3 s of silence around 4 s of signal: under the threshold, so the
        // audio must come back byte-identical rather than nearly-identical.
        let mut audio = silence(0.15);
        audio.extend(tone(4.0));
        audio.extend(silence(0.15));
        let audio = Arc::new(audio);
        let out = trim_for_test(&json!({}), Arc::clone(&audio));
        assert!(Arc::ptr_eq(&audio, &out));
    }

    /// Run the detector against a real recording:
    /// `SOTTO_WAV=path/to.wav cargo test --lib vad::tests::on_real_speech -- --ignored --nocapture`
    ///
    /// The synthetic tones above exercise the arithmetic; only real speech
    /// says whether the detector fires at all. Any 16-bit mono 16 kHz WAV
    /// works — including the ones the debug mode writes.
    #[test]
    #[ignore = "needs SOTTO_WAV pointing at a 16 kHz mono recording"]
    fn on_real_speech() {
        let path = std::env::var("SOTTO_WAV").expect("set SOTTO_WAV");
        let samples = read_wav_16k_mono(&path);
        let seconds = samples.len() as f32 / SAMPLE_RATE as f32;
        let range = speech_range(&samples).expect("no speech detected in a real recording");
        println!(
            "{seconds:.2}s → keep {:.2}s..{:.2}s ({:.2}s, removed {:.2}s)",
            range.start as f32 / SAMPLE_RATE as f32,
            range.end as f32 / SAMPLE_RATE as f32,
            range.len() as f32 / SAMPLE_RATE as f32,
            (samples.len() - range.len()) as f32 / SAMPLE_RATE as f32,
        );
        assert!(range.len() > samples.len() / 4, "kept implausibly little");

        // Same recording with silence bolted on: the trim has to find it and
        // give the padding back. This is the case the feature exists for,
        // and a real recording is the only place it can be checked.
        let mut padded = silence(3.0);
        padded.extend_from_slice(&samples);
        padded.extend(silence(3.0));
        let trimmed = trim_for_test(&json!({}), Arc::new(padded.clone()));
        let removed = (padded.len() - trimmed.len()) as f32 / SAMPLE_RATE as f32;
        println!(
            "padded {:.2}s → {:.2}s (removed {removed:.2}s)",
            padded.len() as f32 / SAMPLE_RATE as f32,
            trimmed.len() as f32 / SAMPLE_RATE as f32
        );
        assert!(
            removed > 4.0,
            "6s of added silence, only {removed:.2}s removed"
        );
        assert!(
            trimmed.len() as f32 / SAMPLE_RATE as f32 >= seconds,
            "cut into the speech"
        );

        let baseline = analyze_speech(&samples).unwrap().active_seconds;
        let mut spaced = samples.clone();
        spaced.extend(silence(4.0));
        spaced.extend_from_slice(&samples);
        let spaced_timing = analyze_speech(&spaced).unwrap().active_seconds;
        println!(
            "speech timing: original {baseline:.2}s, repeated with 4s pause {spaced_timing:.2}s"
        );
        assert!(
            (spaced_timing - baseline * 2.0).abs() < 1.0,
            "long internal pause must not count as speech"
        );
    }

    /// Minimal WAV reader for the test above: walk the chunks, take `data`.
    fn read_wav_16k_mono(path: &str) -> Vec<f32> {
        let bytes = std::fs::read(path).expect("read wav");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let mut offset = 12;
        while offset + 8 <= bytes.len() {
            let id = &bytes[offset..offset + 4];
            let size =
                u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
            let body = offset + 8;
            if id == b"data" {
                return bytes[body..(body + size).min(bytes.len())]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| i16::from_le_bytes(*p) as f32 / 32768.0)
                    .collect();
            }
            offset = body + size + (size & 1);
        }
        panic!("no data chunk in {path}");
    }

    #[test]
    fn padding_is_kept_around_the_speech() {
        // The margin is what stops the first consonant being cut, so verify
        // it is actually applied rather than just that something was cut.
        let lead = 4.0;
        let mut audio = silence(lead);
        audio.extend(tone(2.0));
        audio.extend(silence(4.0));

        let Some(range) = speech_range(&audio) else {
            // The synthetic tone did not read as speech; nothing to assert
            // about padding, and `prepare_dictation` would leave audio intact.
            return;
        };
        let padding = PADDING_MS * SAMPLE_RATE / 1000;
        let speech_start = (lead * SAMPLE_RATE as f32) as usize;
        assert!(
            range.start + padding >= speech_start.min(range.start + padding),
            "trim must not start after the speech does"
        );
        assert!(range.start < speech_start, "no margin before the speech");
        assert!(range.end > speech_start, "trimmed away the speech itself");
        assert!(range.end <= audio.len());
    }

    // ------------------------------------------------------------------
    // Pure padding/threshold arithmetic — tested without the detector.
    // ------------------------------------------------------------------

    #[test]
    fn speech_range_arithmetic_pads_and_clamps() {
        // PADDING_MS(250) * 16000 / 1000 = 4000 samples.
        // A single frame [0,0]: start clamps to 0, end = 1*256 + 4000.
        assert_eq!(speech_range_from_frames(16_000, 0, 0), 0..4256);
        // Frames 20..20: start = 5120 - 4000, end = 21*256 + 4000.
        assert_eq!(speech_range_from_frames(16_000, 20, 20), 1120..9376);
        // The end clamps to the input length.
        assert_eq!(speech_range_from_frames(3_000, 10, 10), 0..3000);
    }

    #[test]
    fn trim_decision_respects_saving_threshold() {
        // Found nothing → never trim.
        assert_eq!(trim_decision(32_000, None), None);
        // 30000 of 32000 samples = 1.875 s ≥ 1 s → trim.
        assert_eq!(
            trim_decision(32_000, Some(1000..3000)),
            Some((1000..3000, 1.875))
        );
        // 14000 of 16000 = 0.875 s < 1 s → do not trim.
        assert_eq!(trim_decision(16_000, Some(1000..3000)), None);
        // Exactly 1.0 s saved — the tolerance boundary: trim.
        assert_eq!(
            trim_decision(17_000, Some(1000..2000)),
            Some((1000..2000, 1.0))
        );
    }

    /// The detector recognises a synthetic tone as speech — so `speech_range`
    /// must return a range rather than `None`. Catches replacing the whole
    /// function with `None` and mutations of the threshold / frame check.
    #[test]
    fn synthetic_speech_is_detected() {
        assert!(speech_range(&tone(2.0)).is_some());
    }

    #[test]
    fn timing_keeps_short_pauses_and_excludes_long_ones_with_margins() {
        // 1.024 s speech, 0.992 s pause, 1.024 s speech: one phrase.
        let short = analyze_speech_frames(48_640, (0..64).chain(126..190)).unwrap();
        assert_eq!(short.active_seconds, 3.04);
        // 1.024 s speech, 3.008 s pause, 1.024 s speech: two phrases,
        // retaining 250 ms on each side of the internal pause.
        let long = analyze_speech_frames(80_896, (0..64).chain(252..316)).unwrap();
        assert_eq!(long.range, 0..80_896);
        assert_eq!(long.active_seconds, 2.548);
    }

    #[test]
    fn timing_preserves_boundary_speech_and_requires_detection() {
        assert!(analyze_speech_frames(16_000, std::iter::empty()).is_none());
        let full = analyze_speech_frames(16_000, 0..62).unwrap();
        assert_eq!(full.active_seconds, 1.0);
        let single = analyze_speech_frames(16_000, std::iter::once(30)).unwrap();
        assert_eq!(single.active_seconds, 0.516);
        assert!(analyze_speech(&silence(3.0)).is_none());
    }

    #[test]
    fn timing_does_not_cut_internal_audio_or_depend_on_trim_preference() {
        let mut samples = tone(2.0);
        samples.extend(silence(3.0));
        samples.extend(tone(2.0));
        let audio = Arc::new(samples);
        let untrimmed =
            prepare_dictation(Some(&json!({"trim_silence": false})), Arc::clone(&audio));
        assert!(Arc::ptr_eq(&audio, &untrimmed.audio));
        assert_eq!(untrimmed.offset, 0);
        let timing = untrimmed.timing;
        assert!(matches!(timing, SpeechTiming::Running(_)));
        let timing = timing.resolve().expect("synthetic speech detected");
        assert!(
            timing > 2.0 && timing < 6.0,
            "unexpected active duration: {timing}"
        );
        let trimmed = prepare_dictation(Some(&json!({})), Arc::clone(&audio));
        assert!(matches!(trimmed.timing, SpeechTiming::Ready(Some(value)) if value == timing));
        assert!(trimmed.audio.len() as f64 / SAMPLE_RATE as f64 >= timing + 1.0);
    }

    #[test]
    fn unavailable_config_times_speech_beside_inference_and_file_timing_stays_absent() {
        let audio = Arc::new(tone(2.0));
        let prepared = prepare_dictation(None, Arc::clone(&audio));
        assert!(Arc::ptr_eq(&prepared.audio, &audio));
        assert!(matches!(prepared.timing, SpeechTiming::Running(_)));
        assert!(prepared.timing.resolve().is_some());
        assert_eq!(SpeechTiming::Ready(None).resolve(), None);
    }

    #[test]
    #[ignore = "manual VAD latency measurement; run optimized with --release --nocapture"]
    fn analysis_latency() {
        for seconds in [60, 600] {
            for (name, audio) in [
                ("silence", silence(seconds as f32)),
                ("tone", tone(seconds as f32)),
            ] {
                let mut timings = Vec::new();
                for _ in 0..5 {
                    let started = std::time::Instant::now();
                    std::hint::black_box(analyze_speech(std::hint::black_box(&audio)));
                    timings.push(started.elapsed());
                }
                timings.sort();
                println!(
                    "VAD {name} {seconds}s: median {:.3}ms",
                    timings[2].as_secs_f64() * 1000.0
                );
            }
        }
    }
}

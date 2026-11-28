use super::RATE;
use std::collections::VecDeque;

const TARGET_AUDIO: usize = RATE * 8;
pub(super) const MAX_AUDIO: usize = RATE * 12;
const ENDPOINT_SILENCE: usize = RATE * 6 / 5;

#[derive(Default)]
pub(super) struct Blocks {
    audio: VecDeque<f32>,
    received: usize,
    previous_end: usize,
    start: Option<usize>,
    speech_end: Option<usize>,
    ready: VecDeque<Vec<f32>>,
}

impl Blocks {
    pub fn accept(&mut self, samples: &[f32], speaking: bool, ended: Option<usize>) {
        self.audio.extend(samples);
        self.received += samples.len();
        if self.audio.len() > RATE * 24 {
            self.audio.drain(..self.audio.len() - RATE * 24);
        }
        if speaking && self.start.is_none() {
            self.start = Some(
                self.received
                    .saturating_sub(RATE / 2)
                    .max(self.previous_end),
            );
        }
        let Some(start) = self.start else { return };
        if !speaking && ended.is_some_and(|end| end <= start) {
            // A forced cut may already contain the silence preceding this late
            // VAD event. Do not keep that silence as a new unfinished block.
            self.start = None;
            self.speech_end = None;
            return;
        }
        if speaking {
            // A VAD endpoint is provisional until the speaker has had time to
            // breathe and resume. Resumed speech keeps the same audio context.
            self.speech_end = None;
        } else if let Some(end) = ended.filter(|end| *end > start) {
            self.speech_end = Some(end);
        }
        if let Some(end) = self.speech_end {
            if self.received.saturating_sub(end) >= ENDPOINT_SILENCE {
                self.emit(
                    (end + RATE / 5).min(self.received).min(start + MAX_AUDIO),
                    false,
                );
                return;
            }
        }
        if speaking && self.received - start >= MAX_AUDIO {
            // Eight seconds is a target, not an unconditional cut at a breath.
            // Only the hard limit may force a cut without a confirmed endpoint.
            let base = self.received - self.audio.len();
            let search = start + TARGET_AUDIO;
            let tail: Vec<_> = self
                .audio
                .iter()
                .skip(search - base)
                .take(MAX_AUDIO - TARGET_AUDIO)
                .copied()
                .collect();
            let frame = RATE / 50;
            let quiet = tail
                .chunks_exact(frame)
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let energy = |values: &[f32]| values.iter().map(|x| x * x).sum::<f32>();
                    energy(a).total_cmp(&energy(b))
                })
                .map_or(tail.len(), |(index, _)| (index + 1) * frame);
            let cut = search + quiet;
            self.emit(cut, true);
        }
    }

    fn emit(&mut self, end: usize, continuing: bool) {
        let start = self.start.unwrap();
        let base = self.received - self.audio.len();
        self.ready.push_back(
            self.audio
                .iter()
                .skip(start - base)
                .take(end - start)
                .copied()
                .collect(),
        );
        self.previous_end = end;
        self.start = continuing.then_some(end);
        self.speech_end = None;
    }

    pub fn partial(&self) -> Option<Vec<f32>> {
        let start = self.start?;
        if self.received - start < RATE {
            return None;
        }
        let base = self.received - self.audio.len();
        Some(self.audio.iter().skip(start - base).copied().collect())
    }

    pub fn pop(&mut self) -> Option<Vec<f32>> {
        self.ready.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const FRAME: usize = 512;

    fn feed(blocks: &mut Blocks, seconds: f32, speaking: bool, ended: Option<usize>) {
        for index in 0..(seconds * RATE as f32 / FRAME as f32).ceil() as usize {
            blocks.accept(
                &vec![0.1; FRAME],
                speaking,
                if index == 0 { ended } else { None },
            );
        }
    }

    #[test]
    fn short_phrases_merge_in_audio_and_isolated_answers_eventually_finish() {
        let mut blocks = Blocks::default();
        feed(&mut blocks, 0.7, true, None);
        let first_end = blocks.received;
        feed(&mut blocks, 0.4, false, Some(first_end));
        assert!(blocks.pop().is_none());
        feed(&mut blocks, 1.5, true, None);
        let second_end = blocks.received;
        feed(&mut blocks, 1.3, false, Some(second_end));
        let merged = blocks.pop().unwrap();
        assert!(merged.len() >= RATE * 5 / 2);
        assert!(blocks.partial().is_none());
        feed(&mut blocks, 0.5, true, None);
        let end = blocks.received;
        feed(&mut blocks, 1.3, false, Some(end));
        assert!(blocks.pop().is_some());
        assert!(blocks.pop().is_none());
    }

    #[test]
    fn continuous_audio_is_bounded_and_conserved_across_quiet_cuts() {
        let mut blocks = Blocks::default();
        let mut output = Vec::new();
        let mut input = Vec::new();
        for index in 0..(RATE * 23 / FRAME) {
            let frame: Vec<_> = (0..FRAME)
                .map(|i| ((index * FRAME + i) % 997) as f32 / 997.0)
                .collect();
            input.extend_from_slice(&frame);
            blocks.accept(&frame, true, None);
            while let Some(part) = blocks.pop() {
                assert!(part.len() <= MAX_AUDIO);
                output.extend(part);
            }
            assert!(blocks.partial().is_none_or(|part| part.len() < MAX_AUDIO));
        }
        output.extend(blocks.partial().unwrap());
        assert_eq!(
            output, input,
            "cuts must neither duplicate nor drop samples"
        );
    }

    #[test]
    fn partial_and_final_use_the_same_audio_origin() {
        let mut blocks = Blocks::default();
        feed(&mut blocks, 3.0, true, None);
        let partial = blocks.partial().unwrap();
        let end = blocks.received;
        feed(&mut blocks, 1.3, false, Some(end));
        let final_audio = blocks.pop().unwrap();
        assert!(final_audio.starts_with(&partial));
    }

    #[test]
    fn breath_after_long_phrase_keeps_context_even_past_the_soft_limit() {
        let mut blocks = Blocks::default();
        feed(&mut blocks, 7.4, true, None);
        let before_breath = blocks.partial().unwrap();
        let end = blocks.received;
        feed(&mut blocks, 0.95, false, Some(end));
        assert!(
            blocks.pop().is_none(),
            "a breath must not finalize a long phrase"
        );
        feed(&mut blocks, 1.0, true, None);
        assert!(
            blocks.pop().is_none(),
            "resuming cancels the candidate endpoint"
        );
        assert!(blocks.partial().unwrap().starts_with(&before_breath));
        let end = blocks.received;
        feed(&mut blocks, 1.3, false, Some(end));
        let final_audio = blocks.pop().unwrap();
        assert!(final_audio.starts_with(&before_breath));
        assert!(blocks.pop().is_none());
        assert!(blocks.partial().is_none());
    }

    #[test]
    fn pending_endpoint_at_hard_limit_finishes_without_a_silent_tail_block() {
        let mut blocks = Blocks::default();
        feed(&mut blocks, 11.7, true, None);
        let end = blocks.received;
        feed(&mut blocks, 0.7, false, Some(end));
        assert!(blocks.pop().is_none());
        feed(&mut blocks, 0.6, false, None);
        assert!(blocks.pop().unwrap().len() <= MAX_AUDIO);
        feed(&mut blocks, 15.0, false, None);
        assert!(blocks.pop().is_none());
        assert!(blocks.partial().is_none());
    }

    #[test]
    fn continuous_cut_prefers_quiet_audio_and_reset_discards_pending_work() {
        let mut blocks = Blocks::default();
        for index in 0..375 {
            let position = index * FRAME;
            let quiet = (RATE * 21 / 2..RATE * 21 / 2 + FRAME).contains(&position);
            blocks.accept(&[if quiet { 0.0 } else { 0.5 }; FRAME], true, None);
        }
        let block = blocks.pop().unwrap();
        assert!((RATE * 21 / 2..RATE * 21 / 2 + FRAME * 2).contains(&block.len()));
        blocks = Blocks::default();
        assert!(blocks.partial().is_none());
        assert!(blocks.pop().is_none());
    }
}

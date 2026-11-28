use super::{now_ms, recognition::Decoded, Row, State, MAX_ROWS};

#[derive(Default)]
pub(super) struct Assembler {
    last_final: Option<u64>,
    next_row: u64,
}

impl Assembler {
    pub fn clear(&mut self) {
        self.last_final = None;
    }

    pub fn apply(
        &mut self,
        state: &mut State,
        decoded: Decoded,
        epoch: u64,
        current_id: u64,
    ) -> Vec<u64> {
        if decoded.epoch != epoch || self.last_final.is_some_and(|id| decoded.id <= id) {
            return Vec::new();
        }
        if !decoded.final_result && decoded.id != current_id {
            return Vec::new();
        }
        let text = decoded.text.trim();
        if !decoded.final_result {
            state.partial = (!text.is_empty()).then(|| Row {
                id: decoded.id,
                text: text.into(),
                ..Row::default()
            });
            state.updated_ms = now_ms();
            return Vec::new();
        }
        // Completion belongs to an immutable audio block, never to ASR punctuation.
        self.last_final = Some(decoded.id);
        if state
            .partial
            .as_ref()
            .is_some_and(|row| row.id == decoded.id)
        {
            state.partial = None;
        }
        state.updated_ms = now_ms();
        if !text.chars().any(char::is_alphanumeric) {
            return Vec::new();
        }
        if state.rows.len() == MAX_ROWS {
            state.rows.remove(0);
        }
        let id = self.next_row;
        self.next_row += 1;
        state.rows.push(Row {
            id,
            text: text.into(),
            ..Row::default()
        });
        vec![id]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: u64, text: &str, final_result: bool) -> Decoded {
        Decoded {
            epoch: 0,
            id,
            final_result,
            text: text.into(),
        }
    }

    #[test]
    fn punctuation_revisions_cannot_create_or_skip_audio_blocks() {
        let mut assembler = Assembler::default();
        let mut state = State::default();
        for text in ["105 loves bread. 34", "105 loves bread. 34 kns a pair."] {
            assert!(assembler
                .apply(&mut state, event(0, text, false), 0, 0)
                .is_empty());
        }
        let text = "105 loves bread, 34 kns a pair. 96 V8.";
        assert_eq!(assembler.apply(&mut state, event(0, text, true), 0, 1), [0]);
        assert_eq!(state.rows[0].text, text);
        assert!(state.partial.is_none());
    }

    #[test]
    fn three_languages_can_revise_the_whole_draft_until_audio_completion() {
        for (draft, revised) in [
            (
                "あさくさですね。600円",
                "浅草ですね、600円ぐらいです。時間は？",
            ),
            ("嗯。今天", "嗯，今天下午，或者明天。可以吗？"),
            (
                "Dr. Smith. Paid",
                "Dr. Smith paid $3.50 in the U.S. yesterday.",
            ),
        ] {
            let mut assembler = Assembler::default();
            let mut state = State::default();
            for text in [draft, draft, revised] {
                assert!(assembler
                    .apply(&mut state, event(0, text, false), 0, 0)
                    .is_empty());
                assert_eq!(state.partial.as_ref().unwrap().text, text);
            }
            assert_eq!(
                assembler.apply(&mut state, event(0, revised, true), 0, 1),
                [0]
            );
            assert_eq!(state.rows[0].text, revised);
            assert!(assembler
                .apply(&mut state, event(0, revised, true), 0, 1)
                .is_empty());
        }
    }

    #[test]
    fn late_final_preserves_newer_partial_and_empty_revision_clears_old_partial() {
        let mut assembler = Assembler::default();
        let mut state = State::default();
        assembler.apply(&mut state, event(1, "next", false), 0, 1);
        assert_eq!(
            assembler.apply(&mut state, event(0, "previous", true), 0, 1),
            [0]
        );
        assert_eq!(state.partial.as_ref().unwrap().text, "next");
        assembler.apply(&mut state, event(1, "", false), 0, 1);
        assert!(state.partial.is_none());
        assert!(assembler
            .apply(&mut state, event(1, "...", true), 0, 2)
            .is_empty());
        assembler.clear();
        let mut fresh = event(2, "new", true);
        fresh.epoch = 1;
        assert_eq!(assembler.apply(&mut state, fresh, 1, 3), [1]);
    }
}

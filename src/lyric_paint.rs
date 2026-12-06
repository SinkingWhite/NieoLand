//! Shared syllable highlighting for Home and the compact capsule.
use crate::music_lyrics::LyricsLine;
use egui::{Color32, Galley, Painter, Pos2, Rect};
use std::sync::Arc;

pub(crate) fn paint(
    painter: &Painter,
    position: Pos2,
    galley: Arc<Galley>,
    timed: Option<(&LyricsLine, f32)>,
    color: Color32,
    highlight: Color32,
) {
    let timed = timed.filter(|(line, _)| !line.words.is_empty());
    painter.galley_with_override_text_color(
        position,
        galley.clone(),
        if timed.is_some() {
            color.gamma_multiply(0.5)
        } else {
            color
        },
    );
    let Some((line, seconds)) = timed else { return };
    let [row] = galley.rows.as_slice() else {
        return;
    };
    let mut character = 0usize;
    let mut spans: Vec<(f32, f32)> = Vec::new();
    for word in &line.words {
        let start = character;
        character += word.text.chars().count();
        let progress = word.progress(seconds);
        if progress <= 0.0 || start == character {
            continue;
        }
        let (Some(first), Some(last)) = (row.glyphs.get(start), row.glyphs.get(character - 1))
        else {
            continue;
        };
        let left = first.pos.x;
        let right = egui::lerp(left..=last.pos.x + last.advance_width, progress);
        if let Some(span) = spans.last_mut().filter(|span| left <= span.1 + 0.5) {
            span.1 = span.1.max(right);
        } else {
            spans.push((left, right));
        }
    }
    for (left, right) in spans {
        let clip = Rect::from_min_max(
            egui::pos2(position.x + left, painter.clip_rect().top()),
            egui::pos2(position.x + right, painter.clip_rect().bottom()),
        );
        painter
            .with_clip_rect(painter.clip_rect().intersect(clip))
            .galley_with_override_text_color(position, galley.clone(), highlight);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music_lyrics::LyricsWord;

    #[test]
    fn highlighting_uses_glyph_widths_and_track_time_across_word_gaps_and_seeks() {
        let ctx = egui::Context::default();
        let line = LyricsLine {
            t: 10.0,
            text: "你 a".into(),
            words: vec![
                LyricsWord {
                    t: 10.0,
                    duration: 1.0,
                    text: "你".into(),
                },
                LyricsWord {
                    t: 12.0,
                    duration: 1.0,
                    text: " a".into(),
                },
            ],
        };
        let draw = |seconds| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 80.0))),
                    ..Default::default()
                },
                |ctx| {
                    let painter = ctx.layer_painter(egui::LayerId::background());
                    let galley = painter.layout_no_wrap(
                        line.text.clone(),
                        egui::FontId::proportional(16.0),
                        Color32::WHITE,
                    );
                    paint(
                        &painter,
                        egui::pos2(10.0, 10.0),
                        galley,
                        Some((&line, seconds)),
                        Color32::WHITE,
                        Color32::GREEN,
                    );
                },
            )
            .shapes
            .into_iter()
            .filter(|shape| matches!(shape.shape, egui::Shape::Text(_)))
            .collect::<Vec<_>>()
        };
        assert_eq!(draw(9.0).len(), 1);
        let half = draw(10.5);
        let gap = draw(11.5);
        let later = draw(12.5);
        assert_eq!(half.len(), 2);
        assert_eq!(gap.len(), 2);
        assert_eq!(later.len(), 2);
        assert!((half[1].clip_rect.width() * 2.0 - gap[1].clip_rect.width()).abs() < 0.1);
        assert!(later[1].clip_rect.width() > gap[1].clip_rect.width());
        assert_eq!(draw(10.5)[1].clip_rect, half[1].clip_rect);
    }
}

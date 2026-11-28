use super::{label, menu};
use crate::theme::Palette;
use egui::{text_edit::TextEditOutput, Ui};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Collection {
    pub term: String,
    pub original: String,
    pub translated: String,
    pub language: String,
}

pub(super) struct Context<'a> {
    pub original: &'a str,
    pub translated: &'a str,
    pub language: &'a str,
}

impl Context<'_> {
    pub fn collect(&self, text: &str, range: std::ops::Range<usize>) -> Option<Collection> {
        let term = selected_text(text, range);
        let term = term.trim();
        if term.is_empty() || term.chars().count() > 120 {
            return None;
        }
        Some(Collection {
            term: term.into(),
            original: self.original.into(),
            translated: self.translated.into(),
            language: self.language.into(),
        })
    }
}

fn selected_text(text: &str, range: std::ops::Range<usize>) -> String {
    text.chars()
        .skip(range.start)
        .take(range.end.saturating_sub(range.start))
        .collect()
}

pub(super) struct TextSelection {
    pub focused: bool,
    pub current: Option<Collection>,
    pub requested: Option<Collection>,
}

pub(super) fn from_output(
    output: &TextEditOutput,
    text: &str,
    context: Context<'_>,
    p: Palette,
    enabled: bool,
) -> TextSelection {
    let current = output
        .cursor_range
        .and_then(|range| context.collect(text, range.as_sorted_char_range()));
    let raw_selection: String = output.cursor_range.map_or_else(String::new, |range| {
        selected_text(text, range.as_sorted_char_range())
    });
    let mut requested = None;
    output.response.context_menu(|ui| {
        menu::style(ui, p);
        menu::animate(ui);
        ui.add_enabled_ui(enabled && current.is_some(), |ui| {
            if menu::item(ui, "collect-selection", "划词查询", false, p) {
                requested = current.clone();
                ui.close_menu();
            }
        });
        if menu::item(ui, "copy-selection", "复制", false, p) {
            ui.ctx().copy_text(if raw_selection.is_empty() {
                text.to_owned()
            } else {
                raw_selection.clone()
            });
            ui.close_menu();
        }
    });
    TextSelection {
        focused: output.response.has_focus(),
        current,
        requested,
    }
}

pub(super) fn readonly(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    text: &str,
    context: Context<'_>,
    p: Palette,
    size: f32,
    enabled: bool,
) -> TextSelection {
    let mut value = text;
    let output = egui::TextEdit::multiline(&mut value)
        .id_salt(id)
        .desired_width(ui.available_width())
        .desired_rows(1)
        .font(egui::FontId::proportional(size))
        .text_color(p.text)
        .frame(false)
        .margin(0)
        .show(ui);
    from_output(&output, text, context, p, enabled)
}

pub(super) fn hint(ui: &mut Ui, p: Palette) {
    ui.label(label(
        "选中单词或短语后，点击「划词查询」或右键查词（最多 120 字符）。",
        11.0,
        p.subtle,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_selection_freezes_language_and_both_sides_of_context() {
        let source = "今天は good morning。";
        let context = Context {
            original: source,
            translated: "早上好",
            language: "ja",
        };
        let item = context.collect(source, 4..16).unwrap();
        assert_eq!(item.term, "good morning");
        assert_eq!(item.original, source);
        assert_eq!(item.translated, "早上好");
        assert_eq!(item.language, "ja");
        assert!(context.collect(source, 0..0).is_none());
        assert!(context.collect(&"字".repeat(121), 0..121).is_none());
        assert!(context.collect(source, 100..101).is_none());
    }
}

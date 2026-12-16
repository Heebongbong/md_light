//! 텍스트 편집 화면: 줄 번호, 찾기·바꾸기(Ctrl+F), 줄 이동(Ctrl+G).

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use eframe::egui;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Color32, FontId, Key};

use crate::config::TextLayout;
use crate::document::Document;
use crate::text_match;

const CURRENT_MATCH: Color32 = Color32::from_rgba_premultiplied(140, 84, 0, 140);
const OTHER_MATCH: Color32 = Color32::from_rgba_premultiplied(70, 58, 0, 70);

/// 탭마다 따로 두는 편집기 상태.
#[derive(Default)]
pub struct TextView {
    /// 상태줄에 보여줄 커서 위치 (줄, 열). 1부터 센다. 편집 화면을 한 번도 안 봤으면 None.
    pub cursor: Option<(usize, usize)>,
    /// 다음에 편집기를 그릴 때 선택하고 보이게 스크롤할 곳.
    pub jump: Option<Jump>,
}

/// 편집기에서 선택할 범위(글자 단위).
pub struct Jump {
    pub start: usize,
    pub end: usize,
    /// 키보드 입력을 편집기로 옮길지. 찾기 입력란에 계속 입력해야 할 때는 false.
    pub focus: bool,
}

pub struct FindBar {
    query: String,
    replacement: String,
    /// 지금 선택한 일치 항목의 순번.
    current: usize,
    focus_requested: bool,
}

impl FindBar {
    pub fn new() -> Self {
        FindBar { query: String::new(), replacement: String::new(), current: 0, focus_requested: true }
    }

    /// 이미 열려 있을 때 Ctrl+F를 다시 누르면 입력란으로 포커스를 옮긴다.
    pub fn focus(&mut self) {
        self.focus_requested = true;
    }
}

pub struct GotoLine {
    input: String,
    focus_requested: bool,
}

impl GotoLine {
    pub fn new() -> Self {
        GotoLine { input: String::new(), focus_requested: true }
    }
}

enum FindCommand {
    Select(usize),
    Next,
    Previous,
    Replace,
    ReplaceAll,
    Close,
}

/// 파일 편집기(TextEdit)의 id. 포커스 영역을 옮길 때 편집기에 포커스를 주는 데도 쓴다.
pub fn editor_id(path: &Path) -> egui::Id {
    egui::Id::new(("text_editor", path))
}

/// 찾기·줄 이동 막대와 편집기를 그린다. 내용이 바뀌었으면 true.
pub fn show(
    ui: &mut egui::Ui,
    document: &mut Document,
    view: &mut TextView,
    layout: TextLayout,
    find: &mut Option<FindBar>,
    goto_line: &mut Option<GotoLine>,
) -> bool {
    let mut changed = false;
    if let Some(bar) = goto_line
        && !show_goto_bar(ui, bar, &document.text, view)
    {
        *goto_line = None;
    }
    if let Some(bar) = find {
        let (keep_open, find_changed) = show_find_bar(ui, bar, document, view);
        changed |= find_changed;
        if !keep_open {
            *find = None;
        }
    }

    let id = editor_id(&document.path);
    if let Some(jump) = &view.jump {
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(jump.start), CCursor::new(jump.end))));
        state.store(ui.ctx(), id);
        if jump.focus {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }

    let highlight = find.as_ref().map(|bar| (bar.query.as_str(), bar.current));
    let line_count = document.text.bytes().filter(|&b| b == b'\n').count() + 1;
    // 탭마다 스크롤 위치를 따로 기억하도록 파일 경로로 구분한다.
    egui::ScrollArea::vertical().id_salt(&document.path).auto_shrink(false).show(ui, |ui| {
        ui.horizontal_top(|ui| {
            let font = FontId::monospace(layout.font_size);
            let digit_width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
            let gutter_width = digit_width * line_count.to_string().len().max(2) as f32 + 12.0;
            let (gutter, _) = ui.allocate_exact_size(egui::vec2(gutter_width, 0.0), egui::Sense::hover());

            let mut layouter = editor_layouter(layout, highlight);
            let output = egui::TextEdit::multiline(&mut document.text)
                .id(id)
                .code_editor()
                .layouter(&mut layouter)
                .interactive(!document.read_only)
                .desired_width(f32::INFINITY)
                .show(ui);
            changed |= output.response.changed();
            paint_line_numbers(ui, &output, gutter.right() - 6.0, font);

            if let Some(range) = output.cursor_range {
                view.cursor = Some(line_and_column(&document.text, range.primary.index.0));
            }
            if let Some(jump) = view.jump.take() {
                let rect = output.galley.pos_from_cursor(CCursor::new(jump.start));
                ui.scroll_to_rect(rect.translate(output.galley_pos.to_vec2()), Some(egui::Align::Center));
            }
        });
    });
    changed
}

/// 줄 번호 막대. 계속 열어 둘지 반환한다.
fn show_goto_bar(ui: &mut egui::Ui, bar: &mut GotoLine, text: &str, view: &mut TextView) -> bool {
    let line_count = text.split('\n').count();
    let mut keep_open = true;
    ui.horizontal(|ui| {
        ui.label("줄 이동");
        let input = ui.add(
            egui::TextEdit::singleline(&mut bar.input).hint_text(format!("1~{line_count}")).desired_width(100.0),
        );
        if bar.focus_requested {
            input.request_focus();
            bar.focus_requested = false;
        }
        if input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Ok(line) = bar.input.trim().parse::<usize>() {
                let start = text_match::line_start_char(text, line.clamp(1, line_count));
                view.jump = Some(Jump { start, end: start, focus: true });
                keep_open = false;
            } else {
                input.request_focus();
            }
        }
        if ui.small_button("✕").on_hover_text("닫기 (Esc)").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            keep_open = false;
        }
    });
    ui.separator();
    keep_open
}

/// 찾기·바꾸기 막대. (계속 열어 둘지, 내용을 바꿨는지)를 반환한다.
fn show_find_bar(ui: &mut egui::Ui, bar: &mut FindBar, document: &mut Document, view: &mut TextView) -> (bool, bool) {
    let matches = text_match::find_all(&document.text, &bar.query);
    bar.current = bar.current.min(matches.len().saturating_sub(1));
    let mut command = None;
    ui.horizontal(|ui| {
        let query = ui.add(egui::TextEdit::singleline(&mut bar.query).hint_text("찾기").desired_width(200.0));
        if bar.focus_requested {
            query.request_focus();
            bar.focus_requested = false;
        }
        if query.changed() {
            command = Some(FindCommand::Select(0));
        }
        if query.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let backwards = ui.input(|i| i.modifiers.shift);
            command = Some(if backwards { FindCommand::Previous } else { FindCommand::Next });
            query.request_focus();
        }
        if !bar.query.is_empty() {
            ui.label(match matches.len() {
                0 => "결과 없음".to_owned(),
                count => format!("{}/{count}", bar.current + 1),
            });
        }
        if ui.small_button("↑").on_hover_text("이전 (Shift+Enter)").clicked() {
            command = Some(FindCommand::Previous);
        }
        if ui.small_button("↓").on_hover_text("다음 (Enter)").clicked() {
            command = Some(FindCommand::Next);
        }
        ui.separator();
        ui.add(egui::TextEdit::singleline(&mut bar.replacement).hint_text("바꿀 내용").desired_width(160.0));
        let can_replace = !matches.is_empty() && !document.read_only;
        if ui.add_enabled(can_replace, egui::Button::new("바꾸기")).clicked() {
            command = Some(FindCommand::Replace);
        }
        if ui.add_enabled(can_replace, egui::Button::new("모두 바꾸기")).clicked() {
            command = Some(FindCommand::ReplaceAll);
        }
        if ui.small_button("✕").on_hover_text("닫기 (Esc)").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            command = Some(FindCommand::Close);
        }
    });
    ui.separator();

    let mut changed = false;
    let selected = match command {
        None => None,
        Some(FindCommand::Close) => return (false, false),
        Some(FindCommand::Select(index)) => Some(index),
        Some(FindCommand::Next) => Some(if bar.current + 1 < matches.len() { bar.current + 1 } else { 0 }),
        Some(FindCommand::Previous) => Some(bar.current.checked_sub(1).unwrap_or(matches.len().saturating_sub(1))),
        Some(FindCommand::Replace) => {
            let range = matches[bar.current].clone();
            document.text.replace_range(range.clone(), &bar.replacement);
            changed = true;
            // 바꾼 글자 뒤에서 다음 일치 항목을 고른다. 없으면 처음으로 돌아간다.
            let resume_at = range.start + bar.replacement.len();
            let remaining = text_match::find_all(&document.text, &bar.query);
            Some(remaining.iter().position(|m| m.start >= resume_at).unwrap_or(0))
        }
        Some(FindCommand::ReplaceAll) => {
            for range in matches.iter().rev() {
                document.text.replace_range(range.clone(), &bar.replacement);
            }
            changed = true;
            None
        }
    };
    if let Some(index) = selected {
        let matches = if changed { text_match::find_all(&document.text, &bar.query) } else { matches };
        if let Some(range) = matches.get(index) {
            bar.current = index;
            view.jump = Some(char_jump(&document.text, range, false));
        }
    }
    (true, changed)
}

fn char_jump(text: &str, range: &Range<usize>, focus: bool) -> Jump {
    let start = text_match::char_index(text, range.start);
    Jump { start, end: start + text[range.clone()].chars().count(), focus }
}

/// 설정한 글자 크기·줄 간격·자간을 적용하고, 찾기 중이면 일치하는 곳에 배경색을 칠한다.
fn editor_layouter<'a>(
    layout: TextLayout,
    find: Option<(&'a str, usize)>,
) -> impl FnMut(&egui::Ui, &dyn egui::TextBuffer, f32) -> Arc<egui::Galley> + 'a {
    move |ui, text, wrap_width| {
        let text = text.as_str();
        let format = TextFormat {
            font_id: FontId::monospace(layout.font_size),
            extra_letter_spacing: layout.letter_spacing,
            line_height: Some(layout.line_height()),
            color: ui.visuals().text_color(),
            ..Default::default()
        };
        let mut job = LayoutJob::default();
        let mut plain_from = 0;
        // 편집 중에는 이 프레임에서 글이 바뀌었을 수 있으므로 넘겨받은 글에서 다시 찾는다.
        if let Some((query, current)) = find {
            for (index, range) in text_match::find_all(text, query).into_iter().enumerate() {
                job.append(&text[plain_from..range.start], 0.0, format.clone());
                let background = if index == current { CURRENT_MATCH } else { OTHER_MATCH };
                job.append(&text[range.clone()], 0.0, TextFormat { background, ..format.clone() });
                plain_from = range.end;
            }
        }
        job.append(&text[plain_from..], 0.0, format);
        job.wrap.max_width = wrap_width;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }
}

/// 편집기 왼쪽에 줄 번호를 그린다. 자동 줄바꿈으로 이어진 행에는 번호를 붙이지 않는다.
fn paint_line_numbers(ui: &egui::Ui, output: &egui::text_edit::TextEditOutput, right: f32, font: FontId) {
    let clip = ui.clip_rect();
    let color = ui.visuals().weak_text_color();
    let mut line = 1;
    let mut starts_line = true;
    for row in &output.galley.rows {
        let rect = row.rect().translate(output.galley_pos.to_vec2());
        if rect.top() > clip.bottom() {
            break;
        }
        if starts_line {
            if rect.bottom() >= clip.top() {
                let pos = egui::pos2(right, rect.top());
                ui.painter().text(pos, egui::Align2::RIGHT_TOP, line.to_string(), font.clone(), color);
            }
            line += 1;
        }
        starts_line = row.ends_with_newline;
    }
}

/// 글자 위치(char 단위)를 1부터 세는 (줄, 열)로 바꾼다.
fn line_and_column(text: &str, char_index: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for ch in text.chars().take(char_index) {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

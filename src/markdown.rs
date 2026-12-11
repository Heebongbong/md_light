//! md 보기 화면.
//!
//! pulldown-cmark로 해석한 결과를 블록 목록으로 바꿔 두고 egui로 직접 그린다.
//! 문단 하나를 LayoutJob 하나로 그려야 글자 크기·줄 간격·자간을 설정대로 적용할 수 있어서
//! 외부 렌더러를 쓰지 않는다. 이미지는 그리지 않고 대체 텍스트만 보여준다.

use std::mem::take;

use eframe::egui;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, FontId, Layout, Stroke};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::config::TextLayout;

/// 제목 수준(1~6)별 글자 크기 배율.
const HEADING_SCALE: [f32; 6] = [1.8, 1.5, 1.25, 1.1, 1.0, 1.0];

pub enum Block {
    Paragraph(Vec<Span>),
    /// 제목 수준(1~6)과 내용.
    Heading(usize, Vec<Span>),
    Code(String),
    Quote(Vec<Block>),
    /// start가 있으면 번호 목록이다.
    List { start: Option<u64>, items: Vec<ListItem> },
    /// 행 → 칸 → 글자 조각. 첫 행이 머리글이다.
    Table(Vec<Vec<Vec<Span>>>),
    Rule,
}

pub struct ListItem {
    /// 체크박스 항목이면 체크 여부.
    checked: Option<bool>,
    blocks: Vec<Block>,
}

/// 같은 모양으로 그릴 글자 조각.
pub struct Span {
    text: String,
    style: SpanStyle,
}

#[derive(Clone, Default)]
struct SpanStyle {
    strong: bool,
    emphasis: bool,
    strikethrough: bool,
    code: bool,
    link: Option<String>,
}

pub fn parse(text: &str) -> Vec<Block> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut builder = Builder::default();
    for event in Parser::new_ext(text, options) {
        builder.event(event);
    }
    builder.flush_paragraph();
    builder.blocks
}

/// 아직 닫히지 않은 블록. 닫히면 Block이 되어 바깥 블록에 들어간다.
enum Open {
    Quote(Vec<Block>),
    List { start: Option<u64>, items: Vec<ListItem> },
    Item(ListItem),
    Table(Vec<Vec<Vec<Span>>>),
}

#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    open: Vec<Open>,
    /// 아직 블록에 넣지 않은 글자 조각(문단·제목·표 칸의 내용).
    spans: Vec<Span>,
    style: SpanStyle,
    /// 코드 블록 안이면 지금까지 읽은 내용.
    code: Option<String>,
}

impl Builder {
    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) | Event::Html(text) => match &mut self.code {
                Some(code) => code.push_str(&text),
                None => self.push_span(&text, self.style.clone()),
            },
            Event::InlineHtml(text) => self.push_span(&text, self.style.clone()),
            Event::Code(text) => self.push_span(&text, SpanStyle { code: true, ..self.style.clone() }),
            Event::SoftBreak => self.push_span(" ", self.style.clone()),
            Event::HardBreak => self.push_span("\n", self.style.clone()),
            Event::Rule => {
                self.flush_paragraph();
                self.push_block(Block::Rule);
            }
            Event::TaskListMarker(checked) => {
                if let Some(Open::Item(item)) = self.open.last_mut() {
                    item.checked = Some(checked);
                }
            }
            // 각주·수식 등은 해석 옵션을 켜지 않아 나오지 않는다.
            _ => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Emphasis => self.style.emphasis = true,
            Tag::Strong => self.style.strong = true,
            Tag::Strikethrough => self.style.strikethrough = true,
            Tag::Link { dest_url, .. } => self.style.link = Some(dest_url.into_string()),
            // 빈 줄 없이 이어진 목록 항목은 문단 없이 글자가 바로 오므로, 새 블록이 시작되면 모인 글자를 문단으로 넣는다.
            Tag::Paragraph | Tag::Heading { .. } => self.flush_paragraph(),
            Tag::CodeBlock(_) | Tag::HtmlBlock => {
                self.flush_paragraph();
                self.code = Some(String::new());
            }
            Tag::BlockQuote(_) => {
                self.flush_paragraph();
                self.open.push(Open::Quote(Vec::new()));
            }
            Tag::List(start) => {
                self.flush_paragraph();
                self.open.push(Open::List { start, items: Vec::new() });
            }
            Tag::Item => self.open.push(Open::Item(ListItem { checked: None, blocks: Vec::new() })),
            Tag::Table(_) => {
                self.flush_paragraph();
                self.open.push(Open::Table(Vec::new()));
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(Open::Table(rows)) = self.open.last_mut() {
                    rows.push(Vec::new());
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis => self.style.emphasis = false,
            TagEnd::Strong => self.style.strong = false,
            TagEnd::Strikethrough => self.style.strikethrough = false,
            TagEnd::Link => self.style.link = None,
            TagEnd::Paragraph => self.flush_paragraph(),
            TagEnd::Heading(level) => {
                let spans = take(&mut self.spans);
                self.push_block(Block::Heading(level as usize, spans));
            }
            TagEnd::CodeBlock | TagEnd::HtmlBlock => {
                if let Some(code) = self.code.take() {
                    self.push_block(Block::Code(code.trim_end_matches('\n').to_owned()));
                }
            }
            TagEnd::TableCell => {
                let cell = take(&mut self.spans);
                if let Some(Open::Table(rows)) = self.open.last_mut()
                    && let Some(row) = rows.last_mut()
                {
                    row.push(cell);
                }
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::Table => {
                self.flush_paragraph();
                self.close();
            }
            _ => {}
        }
    }

    /// 가장 안쪽의 열린 블록을 닫아 바깥 블록에 넣는다.
    fn close(&mut self) {
        let Some(open) = self.open.pop() else { return };
        match open {
            Open::Quote(blocks) => self.push_block(Block::Quote(blocks)),
            Open::List { start, items } => self.push_block(Block::List { start, items }),
            Open::Item(item) => {
                if let Some(Open::List { items, .. }) = self.open.last_mut() {
                    items.push(item);
                }
            }
            Open::Table(rows) => self.push_block(Block::Table(rows)),
        }
    }

    fn push_block(&mut self, block: Block) {
        match self.open.last_mut() {
            Some(Open::Quote(blocks)) | Some(Open::Item(ListItem { blocks, .. })) => blocks.push(block),
            // 목록 바로 안에는 항목만, 표 바로 안에는 칸만 온다.
            Some(Open::List { .. } | Open::Table(_)) => {}
            None => self.blocks.push(block),
        }
    }

    fn push_span(&mut self, text: &str, style: SpanStyle) {
        self.spans.push(Span { text: text.to_owned(), style });
    }

    fn flush_paragraph(&mut self) {
        if !self.spans.is_empty() {
            let spans = take(&mut self.spans);
            self.push_block(Block::Paragraph(spans));
        }
    }
}

pub fn show(ui: &mut egui::Ui, blocks: &[Block], layout: TextLayout) {
    let visuals = ui.visuals();
    let mut renderer = Renderer {
        layout,
        text_color: visuals.text_color(),
        strong_color: visuals.strong_text_color(),
        weak_color: visuals.weak_text_color(),
        link_color: visuals.hyperlink_color,
        code_background: visuals.code_bg_color,
        next_id: 0,
    };
    renderer.blocks(ui, blocks);
}

struct Renderer {
    layout: TextLayout,
    text_color: Color32,
    strong_color: Color32,
    weak_color: Color32,
    link_color: Color32,
    code_background: Color32,
    /// 코드 블록·표마다 가로 스크롤 영역 id가 겹치지 않게 붙이는 번호.
    next_id: usize,
}

impl Renderer {
    fn blocks(&mut self, ui: &mut egui::Ui, blocks: &[Block]) {
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                ui.add_space(self.layout.font_size * 0.75);
            }
            self.block(ui, block);
        }
    }

    fn block(&mut self, ui: &mut egui::Ui, block: &Block) {
        let size = self.layout.font_size;
        match block {
            Block::Paragraph(spans) => self.text(ui, spans, size, false, true),
            Block::Heading(level, spans) => {
                ui.add_space(size * 0.5);
                let scale = HEADING_SCALE[level.clamp(&1, &6) - 1];
                self.text(ui, spans, size * scale, true, true);
                if *level <= 2 {
                    ui.separator();
                }
            }
            Block::Code(code) => self.code_block(ui, code),
            Block::Quote(blocks) => self.quote(ui, blocks),
            Block::List { start, items } => self.list(ui, *start, items),
            Block::Table(rows) => self.table(ui, rows),
            Block::Rule => {
                ui.separator();
            }
        }
    }

    /// 글자 조각들을 LayoutJob 하나로 그린다. 링크를 누르면 브라우저로 연다.
    fn text(&self, ui: &mut egui::Ui, spans: &[Span], size: f32, strong: bool, wrap: bool) {
        let mut job = LayoutJob::default();
        job.wrap.max_width = if wrap { ui.available_width() } else { f32::INFINITY };
        let mut links = Vec::new();
        for span in spans {
            let start = job.text.len();
            job.append(&span.text, 0.0, self.format(&span.style, size, strong));
            if let Some(url) = &span.style.link {
                links.push((start..job.text.len(), url));
            }
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let response = ui.add(egui::Label::new(galley.clone()));

        let Some(pointer) = response.hover_pos().filter(|_| !links.is_empty()) else { return };
        let char_index = galley.cursor_from_pos(pointer - response.rect.min).index.0;
        let Some((byte_index, _)) = galley.text().char_indices().nth(char_index) else { return };
        if let Some((_, url)) = links.iter().find(|(range, _)| range.contains(&byte_index)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if response.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(*url));
            }
        }
    }

    fn format(&self, style: &SpanStyle, size: f32, strong: bool) -> TextFormat {
        let color = if style.link.is_some() {
            self.link_color
        } else if style.strong || strong {
            self.strong_color
        } else {
            self.text_color
        };
        let stroke_if = |on: bool| if on { Stroke::new(1.0, color) } else { Stroke::NONE };
        let mut format = TextFormat {
            font_id: FontId::proportional(size),
            extra_letter_spacing: self.layout.letter_spacing,
            line_height: Some(size * self.layout.line_spacing),
            color,
            italics: style.emphasis,
            underline: stroke_if(style.link.is_some()),
            strikethrough: stroke_if(style.strikethrough),
            ..Default::default()
        };
        if style.code {
            // 배경은 줄 높이만큼 칠해지므로, 인라인 코드는 줄 높이를 늘리지 않고 줄 위쪽에 붙인다.
            format.font_id = FontId::monospace(size);
            format.background = self.code_background;
            format.line_height = None;
            format.valign = Align::TOP;
        }
        format
    }

    fn code_block(&mut self, ui: &mut egui::Ui, code: &str) {
        let format = TextFormat {
            font_id: FontId::monospace(self.layout.font_size),
            extra_letter_spacing: self.layout.letter_spacing,
            line_height: Some(self.layout.line_height()),
            color: self.text_color,
            ..Default::default()
        };
        let job = LayoutJob::single_section(code.to_owned(), format);
        let id = self.next_id();
        egui::Frame::new()
            .fill(self.code_background)
            .corner_radius(4)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
                    ui.add(egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend));
                });
            });
    }

    /// 왼쪽에 세로 막대를 긋고 안쪽 블록을 들여 쓴다.
    fn quote(&mut self, ui: &mut egui::Ui, blocks: &[Block]) {
        let response = ui
            .horizontal_top(|ui| {
                ui.add_space(10.0);
                ui.vertical(|ui| self.blocks(ui, blocks));
            })
            .response;
        let x = response.rect.left() + 2.0;
        ui.painter().vline(x, response.rect.y_range(), Stroke::new(3.0, self.weak_color));
    }

    fn list(&mut self, ui: &mut egui::Ui, start: Option<u64>, items: &[ListItem]) {
        let size = self.layout.font_size;
        for (index, item) in items.iter().enumerate() {
            if index > 0 {
                ui.add_space(size * 0.3);
            }
            let marker = match (item.checked, start) {
                (Some(true), _) => "☑".to_owned(),
                (Some(false), _) => "☐".to_owned(),
                (None, Some(first)) => format!("{}.", first + index as u64),
                (None, None) => "•".to_owned(),
            };
            let marker = [Span { text: marker, style: SpanStyle::default() }];
            ui.horizontal_top(|ui| {
                let marker_width = size * 1.5;
                ui.allocate_ui_with_layout(egui::vec2(marker_width, 0.0), Layout::top_down(Align::Max), |ui| {
                    ui.set_min_width(marker_width);
                    self.text(ui, &marker, size, false, false);
                });
                ui.vertical(|ui| self.blocks(ui, &item.blocks));
            });
        }
    }

    /// 칸 내용은 줄바꿈하지 않고, 표가 넓으면 가로로 스크롤한다.
    fn table(&mut self, ui: &mut egui::Ui, rows: &[Vec<Vec<Span>>]) {
        let size = self.layout.font_size;
        let id = self.next_id();
        egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
            egui::Grid::new(id).striped(true).spacing(egui::vec2(size, size * 0.3)).show(ui, |ui| {
                for (index, row) in rows.iter().enumerate() {
                    for cell in row {
                        self.text(ui, cell, size, index == 0, false);
                    }
                    ui.end_row();
                }
            });
        });
    }

    fn next_id(&mut self) -> egui::Id {
        self.next_id += 1;
        egui::Id::new(("markdown", self.next_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_blocks() {
        let blocks = parse("# 제목\n\n- 하나 **굵게**\n- [x] 둘\n  - 안쪽\n\n> 인용\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\ncode\n```\n");
        assert!(matches!(&blocks[0], Block::Heading(1, _)));
        let Block::List { start: None, items } = &blocks[1] else { panic!("목록이 아님") };
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].checked, Some(true));
        assert!(matches!(&items[1].blocks[..], [Block::Paragraph(_), Block::List { .. }]));
        assert!(matches!(&blocks[2], Block::Quote(inner) if inner.len() == 1));
        assert!(matches!(&blocks[3], Block::Table(rows) if rows.len() == 2 && rows[1].len() == 2));
        assert!(matches!(&blocks[4], Block::Code(code) if code == "code"));
    }
}

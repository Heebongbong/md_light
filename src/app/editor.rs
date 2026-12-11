//! 우측 편집 영역: 탭 바와 탭 내용(파일 또는 터미널).

use eframe::egui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use egui_term::{BackendCommand, TerminalBackend, TerminalView};
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

use super::ViewerApp;
use crate::document::Document;
use crate::terminal::Shell;

pub struct Tab {
    /// 터미널 탭이면 Terminals에서도 같은 id를 쓴다.
    pub id: u64,
    pub kind: TabKind,
}

pub enum TabKind {
    Document {
        document: Document,
        /// md 파일을 원문 편집 모드로 보고 있는지. md가 아닌 파일은 항상 편집 모드다.
        editing_markdown: bool,
        /// 상태줄에 보여줄 커서 위치 (줄, 열). 1부터 센다. 편집 화면을 한 번도 안 봤으면 None.
        cursor: Option<(usize, usize)>,
    },
    Terminal { title: String },
}

impl Tab {
    pub fn document(&self) -> Option<&Document> {
        match &self.kind {
            TabKind::Document { document, .. } => Some(document),
            TabKind::Terminal { .. } => None,
        }
    }

    pub fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.kind {
            TabKind::Document { document, .. } => Some(document),
            TabKind::Terminal { .. } => None,
        }
    }

    fn title(&self) -> String {
        match &self.kind {
            TabKind::Document { document, .. } => {
                let name = document.path.file_name().unwrap_or_default().to_string_lossy();
                if document.dirty { format!("● {name}") } else { name.into_owned() }
            }
            TabKind::Terminal { title } => format!("▶ {title}"),
        }
    }
}

/// 탭 우클릭 메뉴의 닫기 범위.
#[derive(Clone, Copy)]
enum CloseScope {
    This,
    Others,
    Left,
    Right,
    All,
}

impl CloseScope {
    const MENU: [(CloseScope, &'static str); 5] = [
        (CloseScope::This, "닫기"),
        (CloseScope::Others, "이외 탭 닫기"),
        (CloseScope::Left, "왼쪽 탭 닫기"),
        (CloseScope::Right, "오른쪽 탭 닫기"),
        (CloseScope::All, "모두 닫기"),
    ];
}

/// 탭 바를 그리는 동안에는 self.tabs를 빌리고 있으므로, 클릭 결과를 모아 두었다가 나중에 처리한다.
enum TabAction {
    Activate(u64),
    Close(CloseScope, usize),
    OpenTerminal(Shell),
}

pub fn save_document(document: &mut Document) -> Result<(), String> {
    if document.read_only || !document.dirty {
        return Ok(());
    }
    document.save().map_err(|e| format!("저장 실패: {e}"))
}

/// 저장하지 않은 변경이 있으면 저장할지 물어본다. 닫아도 되면 true.
pub fn confirm_close_document(document: &mut Document) -> bool {
    if !document.dirty {
        return true;
    }
    let answer = MessageDialog::new()
        .set_level(MessageLevel::Warning)
        .set_title("md_light")
        .set_description(format!("{}\n\n변경 내용을 저장할까요?", document.path.display()))
        .set_buttons(MessageButtons::YesNoCancel)
        .show();
    match answer {
        MessageDialogResult::Yes => save_document(document).is_ok(),
        MessageDialogResult::No => true,
        _ => false,
    }
}

impl ViewerApp {
    pub(super) fn show_editor(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin::symmetric(14, 10));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            self.show_tab_bar(ui);
            let Some(index) = self.tabs.iter().position(|tab| Some(tab.id) == self.active_tab) else {
                ui.centered_and_justified(|ui| ui.weak("탐색기에서 파일을 열거나 + 로 터미널을 여세요"));
                return;
            };
            let tab = &mut self.tabs[index];
            match &mut tab.kind {
                TabKind::Document { document, editing_markdown, cursor } => {
                    show_document(ui, document, editing_markdown, cursor, &mut self.markdown_cache);
                }
                TabKind::Terminal { .. } => {
                    if let Some(backend) = self.terminals.get_mut(tab.id) {
                        show_terminal(ui, backend);
                    }
                }
            }
        });
    }

    fn show_tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        egui::ScrollArea::horizontal().id_salt("tab_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                for (index, tab) in self.tabs.iter().enumerate() {
                    let selected = Some(tab.id) == self.active_tab;
                    let response = ui.selectable_label(selected, tab.title());
                    if response.clicked() {
                        action = Some(TabAction::Activate(tab.id));
                    }
                    response.context_menu(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                        for (scope, label) in CloseScope::MENU {
                            if ui.button(label).clicked() {
                                action = Some(TabAction::Close(scope, index));
                                ui.close();
                            }
                        }
                    });
                    if ui.small_button("✕").on_hover_text("닫기").clicked() {
                        action = Some(TabAction::Close(CloseScope::This, index));
                    }
                    ui.separator();
                }
                ui.menu_button("+", |ui| {
                    for shell in Shell::ALL {
                        if ui.button(shell.label()).clicked() {
                            action = Some(TabAction::OpenTerminal(shell));
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("터미널 열기");
            });
        });
        ui.separator();

        match action {
            Some(TabAction::Activate(id)) => self.active_tab = Some(id),
            Some(TabAction::Close(scope, index)) => self.close_tabs(scope, index),
            Some(TabAction::OpenTerminal(shell)) => self.open_terminal(shell, &ui.ctx().clone()),
            None => {}
        }
    }

    fn close_tabs(&mut self, scope: CloseScope, index: usize) {
        let ids: Vec<u64> = self.tabs.iter().map(|tab| tab.id).collect();
        let targets: Vec<u64> = match scope {
            CloseScope::This => vec![ids[index]],
            CloseScope::Others => ids.iter().copied().filter(|&id| id != ids[index]).collect(),
            CloseScope::Left => ids[..index].to_vec(),
            CloseScope::Right => ids[index + 1..].to_vec(),
            CloseScope::All => ids,
        };
        for id in targets {
            let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { continue };
            match &mut tab.kind {
                // 저장 여부에서 "취소"를 누르면 남은 탭은 닫지 않는다.
                TabKind::Document { document, .. } => {
                    if !confirm_close_document(document) {
                        return;
                    }
                }
                TabKind::Terminal { .. } => self.terminals.kill(id),
            }
            self.remove_tab(id);
        }
    }

    /// 탭을 목록에서 뺀다. 보고 있던 탭이면 같은 자리의 이웃 탭을 보여준다.
    pub(super) fn remove_tab(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else { return };
        self.tabs.remove(index);
        if self.active_tab == Some(id) {
            self.active_tab = self.tabs.get(index.min(self.tabs.len().saturating_sub(1))).map(|tab| tab.id);
        }
    }
}

fn show_document(
    ui: &mut egui::Ui,
    document: &mut Document,
    editing_markdown: &mut bool,
    cursor: &mut Option<(usize, usize)>,
    cache: &mut CommonMarkCache,
) {
    if document.is_markdown {
        ui.horizontal(|ui| {
            ui.selectable_value(editing_markdown, false, "보기");
            ui.selectable_value(editing_markdown, true, "편집");
            ui.weak("Ctrl+E 전환 · Ctrl+S 저장");
        });
        ui.separator();
    }
    // 탭마다 스크롤 위치를 따로 기억하도록 파일 경로로 구분한다.
    egui::ScrollArea::vertical().id_salt(&document.path).auto_shrink(false).show(ui, |ui| {
        if document.is_markdown && !*editing_markdown {
            CommonMarkViewer::new().show(ui, cache, &document.text);
        } else {
            let editor = egui::TextEdit::multiline(&mut document.text)
                .code_editor()
                .interactive(!document.read_only)
                .desired_width(f32::INFINITY);
            let output = editor.show(ui);
            if output.response.changed() {
                document.dirty = true;
            }
            if let Some(range) = output.cursor_range {
                *cursor = Some(line_and_column(&document.text, range.primary.index.0));
            }
        }
    });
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

fn show_terminal(ui: &mut egui::Ui, backend: &mut TerminalBackend) {
    let view = TerminalView::new(ui, backend).set_focus(true).set_size(ui.available_size());
    let response = ui.add(view);
    if response.has_focus() {
        handle_ime(ui, backend, response.rect);
    }
}

/// egui_term은 IME(한글 등 조합 입력)를 처리하지 않아서 여기서 보완한다.
/// - IME 위치를 egui에 알려야 eframe가 창의 IME를 켠다(조합 후보 창도 커서 옆에 뜬다).
/// - 조합이 끝난 글자(Commit)를 셸에 쓰고, 조합 중인 글자(Preedit)는 커서 위치에 덧그린다.
fn handle_ime(ui: &mut egui::Ui, backend: &mut TerminalBackend, terminal_rect: egui::Rect) {
    // egui_term 기본 글꼴과 같은 크기로 글자 칸 크기를 잰다.
    let font = egui::FontId::monospace(14.0);
    let cell = ui.fonts_mut(|f| egui::vec2(f.glyph_width(&font, 'm'), f.row_height(&font)));
    let cursor = backend.last_content().grid.cursor.point;
    let cursor_pos = terminal_rect.min + egui::vec2(cursor.column.0 as f32 * cell.x, cursor.line.0 as f32 * cell.y);
    let cursor_rect = egui::Rect::from_min_size(cursor_pos, cell);
    ui.output_mut(|o| o.ime = Some(egui::output::IMEOutput { rect: terminal_rect, cursor_rect, should_interrupt_composition: false }));

    let mut committed = String::new();
    let mut preedit = None;
    ui.input(|i| {
        for event in &i.events {
            match event {
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => committed.push_str(text),
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => preedit = Some(text.clone()),
                _ => {}
            }
        }
    });
    if !committed.is_empty() {
        backend.process_command(BackendCommand::Write(committed.into_bytes()));
    }

    // Preedit 이벤트는 조합 상태가 바뀔 때만 오므로 다음 프레임까지 기억해 둔다.
    let preedit_id = egui::Id::new("terminal_ime_preedit");
    if let Some(text) = preedit {
        ui.data_mut(|d| d.insert_temp(preedit_id, text));
    }
    let preedit: String = ui.data(|d| d.get_temp(preedit_id)).unwrap_or_default();
    if !preedit.is_empty() {
        let painter = ui.painter();
        let galley = painter.layout_no_wrap(preedit, font, egui::Color32::BLACK);
        let rect = egui::Rect::from_min_size(cursor_pos, galley.size());
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(255, 230, 120));
        painter.galley(cursor_pos, galley, egui::Color32::BLACK);
    }
}

//! 우측 편집 영역: 탭 바와 탭 내용(파일 또는 터미널).

use eframe::egui;
use egui_term::{BackendCommand, TerminalBackend, TerminalView};

use super::ViewerApp;
use super::confirm::AfterClose;
use super::git_view::{self, GitView};
use super::text_editor::{self, FindBar, GotoLine, TextView};
use crate::config::{Config, TextLayout};
use crate::document::Document;
use crate::file_ops;
use crate::markdown::{self, Block};
use std::path::{Path, PathBuf};
use crate::terminal::Shell;

pub struct Tab {
    /// 터미널 탭이면 Terminals에서도 같은 id를 쓴다.
    pub id: u64,
    pub kind: TabKind,
    /// 고정한 탭은 탭 바 앞쪽에 모이고, 다른 폴더로 바꿔도 닫히지 않는다.
    pub pinned: bool,
    /// 사용자가 붙인 탭 이름. 탭 구분용이며 실제 파일 이름은 바꾸지 않는다.
    pub label: Option<String>,
}

/// 탭 바에서 이름을 고치고 있는 탭.
pub struct TabRename {
    id: u64,
    text: String,
    /// 입력란이 처음 뜰 때 한 번만 포커스를 준다. 그 뒤 포커스를 잃으면 이름 변경을 끝낸다.
    focus_given: bool,
}

pub enum TabKind {
    Document {
        document: Document,
        /// md 파일을 원문 편집 모드로 보고 있는지. md가 아닌 파일은 항상 편집 모드다.
        editing_markdown: bool,
        view: TextView,
        /// md 보기 화면용 해석 결과. 처음 볼 때 만들고, 내용을 고치면 버린다.
        markdown_blocks: Option<Vec<Block>>,
    },
    Terminal {
        title: String,
        /// 터미널을 연 폴더. 고정한 채 다른 폴더로 가면 탭 이름에 이 폴더 이름을 붙인다.
        folder: Option<PathBuf>,
    },
    /// 설정 화면. 하나만 연다.
    Settings,
    /// 커밋 그래프. 하나만 연다.
    GitLog(GitView),
}

impl Tab {
    pub fn document(&self) -> Option<&Document> {
        match &self.kind {
            TabKind::Document { document, .. } => Some(document),
            TabKind::Terminal { .. } | TabKind::Settings | TabKind::GitLog(_) => None,
        }
    }

    pub fn document_mut(&mut self) -> Option<&mut Document> {
        match &mut self.kind {
            TabKind::Document { document, .. } => Some(document),
            TabKind::Terminal { .. } | TabKind::Settings | TabKind::GitLog(_) => None,
        }
    }

    /// 라벨을 붙이지 않았을 때의 이름.
    fn default_name(&self) -> String {
        match &self.kind {
            TabKind::Document { document, .. } => document.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            TabKind::Terminal { title, .. } => title.clone(),
            TabKind::Settings => "설정".to_owned(),
            TabKind::GitLog(_) => "Git".to_owned(),
        }
    }

    fn title(&self, current_folder: Option<&Path>) -> String {
        let name = self.label.clone().unwrap_or_else(|| self.default_name());
        let title = match &self.kind {
            TabKind::Document { document, .. } => {
                if document.dirty { format!("● {name}") } else { name }
            }
            TabKind::Terminal { folder, .. } => match folder {
                // 다른 폴더에서 연 터미널은 그 폴더의 환경변수로 돌고 있으므로 어디서 왔는지 보여준다.
                Some(folder) if current_folder != Some(folder.as_path()) => {
                    format!("▶ {name} · {}", folder.file_name().unwrap_or_default().to_string_lossy())
                }
                _ => format!("▶ {name}"),
            },
            TabKind::Settings => format!("⚙ {name}"),
            TabKind::GitLog(_) => format!("{GIT_ICON} {name}"),
        };
        if self.pinned { format!("📌 {title}") } else { title }
    }

    /// 탭에 마우스를 올리면 보여줄 설명. 파일 탭은 실제 경로를 보여준다.
    fn hover_text(&self) -> Option<String> {
        match &self.kind {
            TabKind::Document { document, .. } => Some(document.path.display().to_string()),
            TabKind::Terminal { title, .. } => self.label.as_ref().map(|_| title.clone()),
            TabKind::Settings | TabKind::GitLog(_) => None,
        }
    }
}

/// 좌측 아이콘 바와 탭 이름에 쓰는 Git 아이콘.
pub const GIT_ICON: &str = "🔀";

/// md 보기/편집 전환 옆 (?)에 마우스를 올리면 보여주는 단축키 안내.
const SHORTCUT_HELP: &str =
    "Ctrl+E  보기 ↔ 편집 전환\nCtrl+S  저장\nCtrl+F  찾기·바꾸기\nCtrl+G  줄 이동\nCtrl+휠  글자 크기\nAlt+←/→  이전·다음 탭";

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
    TogglePin(usize),
    StartRename(u64),
    /// Windows 탐색기에서 그 파일을 선택해 보여준다.
    Reveal(PathBuf),
    FinishRename,
    CancelRename,
    OpenTerminal(Shell),
}

pub fn save_document(document: &mut Document) -> Result<(), String> {
    if document.read_only || !document.dirty {
        return Ok(());
    }
    document.save().map_err(|e| format!("저장 실패: {e}"))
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
                TabKind::Document { document, editing_markdown, view, markdown_blocks } => {
                    let bars = (&mut self.find, &mut self.goto_line);
                    show_document(ui, document, editing_markdown, view, markdown_blocks, &self.config, bars);
                }
                TabKind::Terminal { .. } => {
                    if let Some(backend) = self.terminals.get_mut(tab.id) {
                        show_terminal(ui, backend);
                    }
                }
                TabKind::Settings => {
                    egui::ScrollArea::vertical().id_salt("settings").auto_shrink(false).show(ui, |ui| {
                        // 넓은 창에서도 한눈에 읽히도록 폭을 제한한다.
                        ui.set_max_width(640.0);
                        self.show_settings(ui);
                    });
                }
                TabKind::GitLog(view) => git_view::show_git_view(ui, view),
            }
            self.zoom_with_ctrl_wheel(ui);
        });
    }

    /// Ctrl+휠로 지금 보고 있는 화면(텍스트 편집기, md 편집기, md 보기)의 글자 크기를 1씩 바꾼다.
    fn zoom_with_ctrl_wheel(&mut self, ui: &egui::Ui) {
        // egui는 Ctrl+휠을 스크롤 대신 확대 비율(zoom_delta)로 넘겨준다.
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom == 1.0 || !ui.ui_contains_pointer() {
            return;
        }
        let Some(TabKind::Document { document, editing_markdown, .. }) = self.active_tab_ref().map(|tab| &tab.kind)
        else {
            return;
        };
        let layout = match (document.is_markdown, *editing_markdown) {
            (false, _) => &mut self.config.text_editor,
            (true, true) => &mut self.config.markdown_editor,
            (true, false) => &mut self.config.markdown_viewer,
        };
        let step = if zoom > 1.0 { 1.0 } else { -1.0 };
        let range = TextLayout::FONT_SIZE_RANGE;
        layout.font_size = (layout.font_size + step).clamp(*range.start(), *range.end());
        self.save_config();
    }

    fn show_tab_bar(&mut self, ui: &mut egui::Ui) {
        let mut action = None;
        // 터미널 열기 버튼은 탭이 많아도 보이도록 스크롤 영역 밖 오른쪽에 둔다.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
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

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                // 떠 있는 스크롤바는 탭 글자를 가리므로, 탭 아래에 자리를 따로 차지하게 한다.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                let output = egui::ScrollArea::horizontal().id_salt("tab_bar").show(ui, |ui| {
                    ui.horizontal(|ui| self.show_tabs(ui, &mut action)).response.rect
                });
                scroll_horizontally_with_wheel(ui, output);
            });
        });
        ui.separator();

        match action {
            Some(TabAction::Activate(id)) => self.active_tab = Some(id),
            Some(TabAction::Close(scope, index)) => self.close_tabs(scope, index, &ui.ctx().clone()),
            Some(TabAction::TogglePin(index)) => self.toggle_pin(index),
            Some(TabAction::StartRename(id)) => self.start_tab_rename(id),
            Some(TabAction::Reveal(path)) => {
                if let Err(e) = file_ops::reveal_in_explorer(&path) {
                    self.status = Some(e);
                }
            }
            Some(TabAction::FinishRename) => self.finish_tab_rename(),
            Some(TabAction::CancelRename) => self.renaming_tab = None,
            Some(TabAction::OpenTerminal(shell)) => self.open_terminal(shell, &ui.ctx().clone()),
            None => {}
        }
    }

    fn show_tabs(&mut self, ui: &mut egui::Ui, action: &mut Option<TabAction>) {
        let mut scrolled_to = self.tab_bar_scrolled_to;
        // self.current_folder()는 self 전체를 빌리므로, 아래에서 renaming_tab을 고칠 수 있게 tree만 빌린다.
        let current_folder = self.tree.as_ref().map(|tree| tree.path());
        for (index, tab) in self.tabs.iter().enumerate() {
            let selected = Some(tab.id) == self.active_tab;
            if let Some(rename) = self.renaming_tab.as_mut().filter(|rename| rename.id == tab.id) {
                // Enter나 다른 곳 클릭으로 확정, Esc로 취소.
                let input = ui.add(egui::TextEdit::singleline(&mut rename.text).desired_width(140.0));
                if !rename.focus_given {
                    input.request_focus();
                    rename.focus_given = true;
                } else if !input.has_focus() {
                    let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
                    *action = Some(if cancelled { TabAction::CancelRename } else { TabAction::FinishRename });
                }
                ui.separator();
                continue;
            }
            let mut response = ui.selectable_label(selected, tab.title(current_folder));
            if let Some(hover) = tab.hover_text() {
                response = response.on_hover_text(hover);
            }
            if response.clicked() {
                *action = Some(TabAction::Activate(tab.id));
            }
            if response.double_clicked() {
                *action = Some(TabAction::StartRename(tab.id));
            }
            // 선택한 탭이 바뀌면(새로 연 탭 포함) 그 탭이 보이게 한 번 스크롤한다.
            if selected && scrolled_to != Some(tab.id) {
                response.scroll_to_me(None);
                scrolled_to = Some(tab.id);
            }
            response.context_menu(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                if ui.button(if tab.pinned { "고정 해제" } else { "고정" }).clicked() {
                    *action = Some(TabAction::TogglePin(index));
                    ui.close();
                }
                if ui.button("탭 이름 바꾸기").clicked() {
                    *action = Some(TabAction::StartRename(tab.id));
                    ui.close();
                }
                // 파일 탭에만 있다. 터미널·설정 탭은 보여줄 파일이 없다.
                if let Some(document) = tab.document()
                    && ui.button("파일 탐색기로 열기").clicked()
                {
                    *action = Some(TabAction::Reveal(document.path.clone()));
                    ui.close();
                }
                ui.separator();
                for (scope, label) in CloseScope::MENU {
                    if ui.button(label).clicked() {
                        *action = Some(TabAction::Close(scope, index));
                        ui.close();
                    }
                }
            });
            if ui.small_button("✕").on_hover_text("닫기").clicked() {
                *action = Some(TabAction::Close(CloseScope::This, index));
            }
            ui.separator();
        }
        self.tab_bar_scrolled_to = scrolled_to;
    }

    fn close_tabs(&mut self, scope: CloseScope, index: usize, ctx: &egui::Context) {
        let tabs: Vec<(u64, bool)> = self.tabs.iter().map(|tab| (tab.id, tab.pinned)).collect();
        // 여러 탭을 한꺼번에 닫을 때 고정한 탭은 남긴다. 고정 탭도 하나씩은 닫을 수 있다.
        let unpinned = |range: &[(u64, bool)]| range.iter().filter(|(_, pinned)| !pinned).map(|&(id, _)| id).collect();
        let targets: Vec<u64> = match scope {
            CloseScope::This => vec![tabs[index].0],
            CloseScope::Others => {
                tabs.iter().filter(|&&(id, pinned)| id != tabs[index].0 && !pinned).map(|&(id, _)| id).collect()
            }
            CloseScope::Left => unpinned(&tabs[..index]),
            CloseScope::Right => unpinned(&tabs[index + 1..]),
            CloseScope::All => unpinned(&tabs),
        };
        self.close_tabs_in_order(targets, AfterClose::Nothing, ctx);
    }

    fn start_tab_rename(&mut self, id: u64) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else { return };
        let text = tab.label.clone().unwrap_or_else(|| tab.default_name());
        self.renaming_tab = Some(TabRename { id, text, focus_given: false });
    }

    /// 비우거나 원래 이름과 같게 확정하면 라벨을 지운다.
    fn finish_tab_rename(&mut self) {
        let Some(rename) = self.renaming_tab.take() else { return };
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == rename.id) else { return };
        let text = rename.text.trim();
        tab.label = (!text.is_empty() && text != tab.default_name()).then(|| text.to_owned());
    }

    /// 고정하면 고정 묶음의 맨 끝으로, 고정을 풀면 고정 묶음 바로 뒤(일반 탭의 맨 앞)로 옮긴다.
    fn toggle_pin(&mut self, index: usize) {
        let mut tab = self.tabs.remove(index);
        tab.pinned = !tab.pinned;
        let pinned_count = self.tabs.iter().filter(|tab| tab.pinned).count();
        self.tabs.insert(pinned_count, tab);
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

/// 원 안에 ? 를 그린 작은 도움말 아이콘. 마우스를 올리면 밝아진다.
pub(super) fn help_icon(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    let color = if response.hovered() { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
    let painter = ui.painter();
    painter.circle_stroke(rect.center(), 7.0, egui::Stroke::new(1.2, color));
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, "?", egui::FontId::proportional(11.0), color);
    response
}

/// 가로 스크롤 영역은 휠(세로)을 받지 않으므로, 마우스가 탭 줄 위에 있으면 세로 휠을 가로 이동으로 바꾼다.
/// output.inner는 탭 줄의 영역이다. 스크롤 영역(inner_rect)은 아래 편집 영역까지 덮을 수 있어 높이는 탭 줄로 제한한다.
fn scroll_horizontally_with_wheel(ui: &egui::Ui, output: egui::scroll_area::ScrollAreaOutput<egui::Rect>) {
    let tab_row = egui::Rect::from_x_y_ranges(output.inner_rect.x_range(), output.inner.y_range());
    if !ui.rect_contains_pointer(tab_row) {
        return;
    }
    let wheel = ui.input(|i| i.smooth_scroll_delta.y);
    if wheel == 0.0 {
        return;
    }
    let mut state = output.state;
    let max_offset = (output.content_size.x - output.inner_rect.width()).max(0.0);
    state.offset.x = (state.offset.x - wheel).clamp(0.0, max_offset);
    state.store(ui.ctx(), output.id);
    ui.ctx().request_repaint();
}

fn show_document(
    ui: &mut egui::Ui,
    document: &mut Document,
    editing_markdown: &mut bool,
    view: &mut TextView,
    markdown_blocks: &mut Option<Vec<Block>>,
    config: &Config,
    (find, goto_line): (&mut Option<FindBar>, &mut Option<GotoLine>),
) {
    if document.is_markdown {
        ui.horizontal(|ui| {
            ui.selectable_value(editing_markdown, false, "보기");
            ui.selectable_value(editing_markdown, true, "편집");
            help_icon(ui).on_hover_text(SHORTCUT_HELP);
        });
        ui.separator();
    }
    if document.is_markdown && !*editing_markdown {
        let blocks = markdown_blocks.get_or_insert_with(|| markdown::parse(&document.text));
        // 탭마다 스크롤 위치를 따로 기억하도록 파일 경로로 구분한다.
        egui::ScrollArea::vertical().id_salt(&document.path).auto_shrink(false).show(ui, |ui| {
            markdown::show(ui, blocks, config.markdown_viewer);
        });
        return;
    }
    let layout = if document.is_markdown { config.markdown_editor } else { config.text_editor };
    if text_editor::show(ui, document, view, layout, find, goto_line) {
        document.dirty = true;
        *markdown_blocks = None;
    }
}

fn show_terminal(ui: &mut egui::Ui, backend: &mut TerminalBackend) {
    // 터미널은 매 프레임 키보드 포커스를 가져가므로, 다른 입력란(탭·프로젝트 이름 바꾸기, 검색 등)이
    // 포커스를 갖고 있으면 빼앗지 않는다. 터미널 위젯 id는 그려야 알 수 있어서 지난 프레임 값을 쓴다.
    let widget_id_key = egui::Id::new(("terminal_widget_id", backend.id()));
    let terminal_widget = ui.data(|d| d.get_temp::<egui::Id>(widget_id_key));
    let other_has_focus = ui.memory(|m| m.focused()).is_some_and(|focused| Some(focused) != terminal_widget);
    // 다른 입력란이 Enter 등으로 이번 프레임에 포커스를 놓았다면, 그 키가 셸에도 들어가지 않도록
    // 터미널은 다음 프레임에 포커스를 가져간다.
    let other_had_focus_key = egui::Id::new(("terminal_other_had_focus", backend.id()));
    let other_had_focus = ui.data(|d| d.get_temp::<bool>(other_had_focus_key)).unwrap_or(false);
    ui.data_mut(|d| d.insert_temp(other_had_focus_key, other_has_focus));
    if other_had_focus && !other_has_focus {
        ui.ctx().request_repaint();
    }
    let take_focus = !other_has_focus && !other_had_focus;
    let view = TerminalView::new(ui, backend).set_focus(take_focus).set_size(ui.available_size());
    let response = ui.add(view);
    ui.data_mut(|d| d.insert_temp(widget_id_key, response.id));
    // egui는 방향키·Tab으로 포커스를 옆 위젯으로 옮기므로, 터미널에서는 이 키들을 셸이 받도록 묶어 둔다.
    let all_keys = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
    ui.memory_mut(|m| m.set_focus_lock_filter(response.id, all_keys));
    let ime_state_key = egui::Id::new(("terminal_ime", backend.id()));
    if response.has_focus() {
        handle_ime(ui, backend, response.rect, ime_state_key);
    } else {
        // 포커스를 다시 얻을 때 예전 조합 상태가 남아 있지 않게 비운다.
        ui.data_mut(|d| d.remove::<ImeState>(ime_state_key));
    }
}

/// 터미널 하나의 IME 조합 상태. Preedit 이벤트는 조합 상태가 바뀔 때만 오므로 프레임 사이에 기억해 둔다.
#[derive(Clone, Default)]
struct ImeState {
    /// 조합 중인 글자. 커서 위치에 덧그린다.
    preedit: String,
    /// 이 터미널에서 조합을 시작했는지. 다른 입력란(탭 이름 바꾸기 등)에서 조합하던 글자는
    /// 그 입력란이 포커스를 놓은 뒤에 확정(Commit)이 도착해 터미널에 중복으로 들어가므로, 터미널이 시작한 조합만 받는다.
    composing: bool,
}

/// egui_term은 IME(한글 등 조합 입력)를 처리하지 않아서 여기서 보완한다.
/// - IME 위치를 egui에 알려야 eframe가 창의 IME를 켠다(조합 후보 창도 커서 옆에 뜬다).
/// - 조합이 끝난 글자(Commit)를 셸에 쓰고, 조합 중인 글자(Preedit)는 커서 위치에 덧그린다.
fn handle_ime(ui: &mut egui::Ui, backend: &mut TerminalBackend, terminal_rect: egui::Rect, state_key: egui::Id) {
    // egui_term 기본 글꼴과 같은 크기로 글자 칸 크기를 잰다.
    let font = egui::FontId::monospace(14.0);
    let cell = ui.fonts_mut(|f| egui::vec2(f.glyph_width(&font, 'm'), f.row_height(&font)));
    let cursor = backend.last_content().grid.cursor.point;
    let cursor_pos = terminal_rect.min + egui::vec2(cursor.column.0 as f32 * cell.x, cursor.line.0 as f32 * cell.y);
    let cursor_rect = egui::Rect::from_min_size(cursor_pos, cell);
    ui.output_mut(|o| o.ime = Some(egui::output::IMEOutput { rect: terminal_rect, cursor_rect, should_interrupt_composition: false }));

    let mut state: ImeState = ui.data(|d| d.get_temp(state_key)).unwrap_or_default();
    let mut committed = String::new();
    ui.input(|i| {
        for event in &i.events {
            match event {
                egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                    // 확정 직전에 빈 Preedit가 오므로, 빈 값으로는 조합 시작 여부를 지우지 않는다.
                    state.composing |= !text.is_empty();
                    state.preedit = text.clone();
                }
                egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                    if state.composing {
                        committed.push_str(text);
                    }
                    state.composing = false;
                    state.preedit.clear();
                }
                _ => {}
            }
        }
    });
    if !committed.is_empty() {
        backend.process_command(BackendCommand::Write(committed.into_bytes()));
    }

    if !state.preedit.is_empty() {
        let painter = ui.painter();
        let galley = painter.layout_no_wrap(state.preedit.clone(), font, egui::Color32::BLACK);
        let rect = egui::Rect::from_min_size(cursor_pos, galley.size());
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(255, 230, 120));
        painter.galley(cursor_pos, galley, egui::Color32::BLACK);
    }
    ui.data_mut(|d| d.insert_temp(state_key, state));
}

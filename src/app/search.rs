//! 사이드 패널의 검색: 탐색기에 연 폴더 아래의 파일 이름과 내용을 찾는다.
//! 큰 폴더에서도 화면이 멈추지 않도록 별도 스레드에서 찾고, 찾은 파일을 하나씩 받아 보여준다.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

use eframe::egui;

use super::ViewerApp;
use super::focus::{FocusArea, OpenKey, list_navigation, pressed_open_key, set_collapsing_open, side_list_has_keyboard};
use crate::document::Document;
use crate::text_match;

/// 검색하지 않는 폴더. 내용이 많고 사람이 읽을 파일이 아니다.
const SKIPPED_DIRS: [&str; 2] = [".git", "node_modules"];
const MAX_FILES: usize = 1000;
const MAX_LINES_PER_FILE: usize = 100;
const MAX_PREVIEW_CHARS: usize = 200;

#[derive(Default)]
pub struct SearchPanel {
    input: String,
    /// 결과를 찾은 폴더. 결과 경로를 이 폴더 기준으로 짧게 보여준다.
    root: PathBuf,
    results: Vec<FileHit>,
    /// 검색 중이면 결과를 받는 쪽. 검색이 끝나면 None.
    receiver: Option<Receiver<FileHit>>,
    /// 고른 결과(클릭이나 키보드).
    selected: Option<SearchEntry>,
    /// 키보드로 선택을 옮겼으니 다음에 그릴 때 선택한 결과가 보이게 스크롤한다.
    scroll_to_selected: bool,
    /// 다음에 그릴 때 입력란에 포커스를 준다.
    focus_input_requested: bool,
    /// Tab을 눌렀다. 다음에 그릴 때 입력란과 결과 목록 사이에서 포커스를 옮긴다.
    toggle_focus_requested: bool,
}

/// 검색 입력란의 id. 입력란에 포커스가 있는지 알아낼 때 쓴다.
const INPUT_ID: &str = "search_input";

/// 결과 목록의 한 줄: results[file] 파일 자체(line이 None) 또는 그 파일의 lines[line].
/// 결과는 뒤에 덧붙기만 하고 새로 검색하면 비우므로 순서 번호로 가리켜도 된다.
#[derive(Clone, Copy, PartialEq)]
struct SearchEntry {
    file: usize,
    line: Option<usize>,
}

/// 화면에 보이는 결과 한 줄. 키보드 이동에 쓴다.
struct SearchRow {
    entry: SearchEntry,
    /// 이 줄이 속한 파일 머리글의 펼침 상태 id와 펼쳐져 있는지.
    header_id: egui::Id,
    open: bool,
}

struct FileHit {
    path: PathBuf,
    lines: Vec<LineHit>,
}

struct LineHit {
    /// 1부터 세는 줄 번호.
    line: usize,
    /// 줄 안에서 처음 일치한 범위(글자 단위).
    start: usize,
    end: usize,
    preview: String,
}

impl SearchPanel {
    pub(super) fn focus_input(&mut self) {
        self.focus_input_requested = true;
    }

    pub(super) fn toggle_focus(&mut self) {
        self.toggle_focus_requested = true;
    }

    fn start(&mut self, root: PathBuf) {
        self.results.clear();
        self.selected = None;
        // 이전 검색의 receiver를 버리면 그 스레드는 다음 결과를 보내려다 멈춘다.
        self.receiver = None;
        self.root = root.clone();
        let query = self.input.trim().to_owned();
        if query.is_empty() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        std::thread::spawn(move || {
            let mut remaining = MAX_FILES;
            search_dir(&root, &query, &sender, &mut remaining);
        });
    }

    /// 입력과 결과를 비우고, 검색 중이면 멈춘다.
    fn clear(&mut self) {
        self.input.clear();
        self.results.clear();
        self.selected = None;
        self.receiver = None;
    }

    /// 스레드가 보낸 결과를 받는다. 아직 검색 중이면 true.
    fn poll(&mut self) -> bool {
        let Some(receiver) = &self.receiver else { return false };
        loop {
            match receiver.try_recv() {
                Ok(hit) => self.results.push(hit),
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => {
                    self.receiver = None;
                    return false;
                }
            }
        }
    }
}

/// 다 찾았거나 결과를 더 받지 않으면(검색 취소, 최대 개수) false를 반환해 멈춘다.
fn search_dir(dir: &Path, query: &str, sender: &Sender<FileHit>, remaining: &mut usize) -> bool {
    let Ok(entries) = fs::read_dir(dir) else { return true };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name().to_string_lossy().to_lowercase());
    for entry in entries {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            let skipped = SKIPPED_DIRS.iter().any(|name| entry.file_name() == *name);
            if !skipped && !search_dir(&path, query, sender, remaining) {
                return false;
            }
            continue;
        }
        if let Some(hit) = search_file(path, query) {
            if sender.send(hit).is_err() {
                return false;
            }
            *remaining -= 1;
            if *remaining == 0 {
                return false;
            }
        }
    }
    true
}

/// 파일 이름이나 내용이 일치하면 결과를 만든다. 너무 큰 파일·바이너리는 이름만 본다.
fn search_file(path: PathBuf, query: &str) -> Option<FileHit> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name_matches = !text_match::find_all(&name, query).is_empty();
    let lines = Document::open(&path).map(|document| matching_lines(&document.text, query)).unwrap_or_default();
    (name_matches || !lines.is_empty()).then_some(FileHit { path, lines })
}

fn matching_lines(text: &str, query: &str) -> Vec<LineHit> {
    text.split('\n')
        .enumerate()
        .filter_map(|(index, line)| {
            let range = text_match::find_all(line, query).into_iter().next()?;
            let start = text_match::char_index(line, range.start);
            Some(LineHit {
                line: index + 1,
                start,
                end: start + line[range].chars().count(),
                preview: line.trim().chars().take(MAX_PREVIEW_CHARS).collect(),
            })
        })
        .take(MAX_LINES_PER_FILE)
        .collect()
}

impl ViewerApp {
    pub(super) fn show_search(&mut self, ui: &mut egui::Ui) {
        let Some(root) = self.tree.as_ref().map(|tree| tree.path().to_path_buf()) else {
            ui.weak("탐색기에서 폴더를 먼저 여세요.");
            return;
        };
        // 버튼을 먼저 오른쪽에 놓고, 입력란이 남은 폭을 채운다.
        let mut cleared = false;
        let row_size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        let input_id = egui::Id::new(INPUT_ID);
        let mut to_results = false;
        if std::mem::take(&mut self.search.toggle_focus_requested) {
            if ui.memory(|m| m.has_focus(input_id)) {
                ui.memory_mut(|m| m.stop_text_input());
                to_results = true;
            } else {
                self.search.focus_input_requested = true;
            }
        }
        let submitted = ui
            .allocate_ui_with_layout(row_size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cleared = ui.button("지우기").clicked();
                let button = ui.button("검색");
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.search.input)
                        .id(input_id)
                        .hint_text("파일 이름 또는 내용")
                        .desired_width(f32::INFINITY),
                );
                if std::mem::take(&mut self.search.focus_input_requested) {
                    input.request_focus();
                }
                // 입력란에서 ↓를 누르면 결과 목록으로 내려간다(Tab과 같다).
                if input.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                    input.surrender_focus();
                    to_results = true;
                }
                button.clicked() || (input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            })
            .inner;
        if cleared {
            self.search.clear();
        } else if submitted {
            self.search.start(root);
        }

        let searching = self.search.poll();
        if searching {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        let count = self.search.results.len();
        ui.weak(match (searching, count) {
            (true, _) => format!("검색 중… {count}개 파일"),
            (false, MAX_FILES) => format!("{count}개 파일 (최대 개수까지만 보여줍니다)"),
            (false, _) => format!("{count}개 파일"),
        });
        ui.separator();

        let mut clicked = None;
        let mut rows = Vec::new();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // 긴 경로·줄 내용은 패널 폭에서 "…"로 자르고, 마우스를 올리면 전체를 보여준다.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for (file, hit) in self.search.results.iter().enumerate() {
                show_file_hit(ui, file, hit, &self.search, &mut clicked, &mut rows);
            }
        });
        self.search.scroll_to_selected = false;
        if let Some(entry) = clicked {
            self.search.selected = Some(entry);
            // 줄을 누르면 그 줄을 바로 고치도록 편집기로 가고, 파일을 누르면 탐색기처럼 열기만 한다.
            self.open_search_entry(entry, entry.line.is_some(), ui.ctx());
        }
        // 결과 목록으로 오면 전에 고른 결과를, 없으면 첫 결과를 고른다.
        if to_results {
            let previous = self.search.selected.filter(|entry| rows.iter().any(|row| row.entry == *entry));
            if let Some(entry) = previous.or(rows.first().map(|row| row.entry)) {
                self.select_search_row(entry, ui.ctx());
            }
        }
        self.handle_search_keys(ui.ctx(), &rows);
    }

    /// 사이드 패널에 포커스가 있을 때 결과 목록 키보드 조작.
    /// ↑↓ 이동, → 펼치기, ← 접기·파일로, Enter 열고 편집 영역으로, Space 열기. Tab은 입력란으로(filter_raw_input).
    fn handle_search_keys(&mut self, ctx: &egui::Context, rows: &[SearchRow]) {
        if !side_list_has_keyboard(self, ctx) {
            return;
        }
        let current = self.search.selected.and_then(|entry| rows.iter().position(|row| row.entry == entry));
        // 고른 결과가 없을 때 Enter는 입력란으로 간다.
        if current.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            self.search.focus_input();
            ctx.request_repaint();
            return;
        }
        let mut select = list_navigation(ctx, current, rows.len());
        if let Some(index) = current {
            let row = &rows[index];
            let pressed = |key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
            let is_header = row.entry.line.is_none();
            if is_header && pressed(egui::Key::ArrowRight) {
                if row.open {
                    select = Some((index + 1).min(rows.len() - 1));
                } else {
                    set_collapsing_open(ctx, row.header_id, true);
                }
            }
            if pressed(egui::Key::ArrowLeft) {
                if is_header {
                    set_collapsing_open(ctx, row.header_id, false);
                } else if let Some(header) = rows[..index].iter().rposition(|r| r.entry.line.is_none()) {
                    select = Some(header);
                }
            }
            if let Some(key) = pressed_open_key(ctx) {
                self.open_search_entry(row.entry, key == OpenKey::Enter, ctx);
            }
        }
        if let Some(index) = select {
            self.select_search_row(rows[index].entry, ctx);
        }
    }

    fn select_search_row(&mut self, entry: SearchEntry, ctx: &egui::Context) {
        self.search.selected = Some(entry);
        self.search.scroll_to_selected = true;
        ctx.request_repaint();
    }

    /// 파일 결과는 파일을 열고, 줄 결과는 그 줄로 간다. focus_editor면 편집 영역으로 포커스를 옮긴다.
    fn open_search_entry(&mut self, entry: SearchEntry, focus_editor: bool, ctx: &egui::Context) {
        let Some(hit) = self.search.results.get(entry.file) else { return };
        let path = hit.path.clone();
        match entry.line.and_then(|line| hit.lines.get(line)) {
            Some(line) => {
                let (line, start, end) = (line.line, line.start, line.end);
                self.open_file_at(&path, line, start, end, focus_editor);
            }
            None => {
                self.open_file(&path);
                if focus_editor {
                    self.move_focus_to(FocusArea::Editor, ctx);
                }
            }
        }
    }
}

/// 파일 한 줄(누르면 파일 열기) 아래에 일치한 줄들(누르면 그 줄로 이동)을 접을 수 있게 보여준다.
/// 누른 항목은 clicked에, 화면에 보이는 줄은 rows에 차례로 넣는다.
fn show_file_hit(
    ui: &mut egui::Ui,
    file: usize,
    hit: &FileHit,
    search: &SearchPanel,
    clicked: &mut Option<SearchEntry>,
    rows: &mut Vec<SearchRow>,
) {
    let relative = hit.path.strip_prefix(&search.root).unwrap_or(&hit.path).display().to_string();
    let header_id = ui.make_persistent_id(&hit.path);
    let state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), header_id, true);
    let open = state.is_open();
    let mut entry_label = |ui: &mut egui::Ui, entry: SearchEntry, text: egui::RichText, hover: &str| {
        let selected = search.selected == Some(entry);
        let response = ui.selectable_label(selected, text).on_hover_text(hover);
        if selected && search.scroll_to_selected {
            response.scroll_to_me(None);
        }
        if response.clicked() {
            *clicked = Some(entry);
        }
        rows.push(SearchRow { entry, header_id, open });
    };
    state
        .show_header(ui, |ui| {
            let label = format!("{relative}  ({})", hit.lines.len());
            entry_label(ui, SearchEntry { file, line: None }, label.into(), &relative);
        })
        .body(|ui| {
            for (index, line) in hit.lines.iter().enumerate() {
                let text = egui::RichText::new(format!("{}: {}", line.line, line.preview)).small();
                entry_label(ui, SearchEntry { file, line: Some(index) }, text, &line.preview);
            }
        });
}

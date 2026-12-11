//! 사이드 패널의 검색: 탐색기에 연 폴더 아래의 파일 이름과 내용을 찾는다.
//! 큰 폴더에서도 화면이 멈추지 않도록 별도 스레드에서 찾고, 찾은 파일을 하나씩 받아 보여준다.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

use eframe::egui;

use super::ViewerApp;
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
    fn start(&mut self, root: PathBuf) {
        self.results.clear();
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

/// 결과 목록을 그리는 동안 생긴 클릭. 다 그린 뒤 처리한다.
enum SearchAction {
    OpenFile(PathBuf),
    OpenLine { path: PathBuf, line: usize, start: usize, end: usize },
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
        let submitted = ui
            .allocate_ui_with_layout(row_size, egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cleared = ui.button("지우기").clicked();
                let button = ui.button("검색");
                let input = ui.add(
                    egui::TextEdit::singleline(&mut self.search.input)
                        .hint_text("파일 이름 또는 내용")
                        .desired_width(f32::INFINITY),
                );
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

        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // 긴 경로·줄 내용은 패널 폭에서 "…"로 자르고, 마우스를 올리면 전체를 보여준다.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for hit in &self.search.results {
                show_file_hit(ui, hit, &self.search.root, &mut action);
            }
        });
        match action {
            Some(SearchAction::OpenFile(path)) => self.open_file(&path),
            Some(SearchAction::OpenLine { path, line, start, end }) => self.open_file_at(&path, line, start, end),
            None => {}
        }
    }
}

/// 파일 한 줄(누르면 파일 열기) 아래에 일치한 줄들(누르면 그 줄로 이동)을 접을 수 있게 보여준다.
fn show_file_hit(ui: &mut egui::Ui, hit: &FileHit, root: &Path, action: &mut Option<SearchAction>) {
    let relative = hit.path.strip_prefix(root).unwrap_or(&hit.path).display().to_string();
    let id = ui.make_persistent_id(&hit.path);
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            let label = format!("{relative}  ({})", hit.lines.len());
            if ui.selectable_label(false, label).on_hover_text(&relative).clicked() {
                *action = Some(SearchAction::OpenFile(hit.path.clone()));
            }
        })
        .body(|ui| {
            for line in &hit.lines {
                let text = egui::RichText::new(format!("{}: {}", line.line, line.preview)).small();
                if ui.selectable_label(false, text).on_hover_text(&line.preview).clicked() {
                    *action = Some(SearchAction::OpenLine {
                        path: hit.path.clone(),
                        line: line.line,
                        start: line.start,
                        end: line.end,
                    });
                }
            }
        });
}

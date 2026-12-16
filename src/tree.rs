//! 좌측 파일 탐색기 트리. 폴더는 펼칠 때 처음 한 번만 읽는다(지연 로딩).

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::git_status::GitStatus;

/// 이름 오른쪽에 git 상태 글자(M·A·U)를 놓을 자리.
const BADGE_WIDTH: f32 = 16.0;

pub struct Node {
    path: PathBuf,
    name: String,
    is_dir: bool,
    /// 아직 펼친 적 없는 폴더는 None.
    children: Option<Vec<Node>>,
}

impl Node {
    pub fn root(path: &Path) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Node { path: path.to_path_buf(), name, is_dir: true, children: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 트리를 그리고, 사용자가 클릭하거나 우클릭 메뉴에서 고른 동작과 화면에 보이는 행 목록(키보드 이동용)을 반환한다.
    pub fn show(&mut self, ui: &mut egui::Ui, options: &ShowOptions) -> TreeOutput {
        let mut output = TreeOutput { action: None, rows: Vec::new() };
        self.show_inner(ui, options, 0, &mut output);
        output
    }

    fn show_inner(&mut self, ui: &mut egui::Ui, options: &ShowOptions, depth: usize, output: &mut TreeOutput) {
        let is_root = depth == 0;
        let is_selected = options.selected == Some(self.path.as_path());
        let status = options.git.get(&self.path);
        let color = status.map(|status| status.color(ui.visuals().dark_mode));
        let badge = status.and_then(|status| status.badge(self.is_dir));
        let right = ui.max_rect().right();
        let mut text = egui::RichText::new(if self.is_dir { format!("📁 {}", self.name) } else { self.name.clone() });
        if let Some(color) = color {
            text = text.color(color);
        }
        let response = if self.is_dir {
            // egui의 CollapsingHeader는 제목을 자르지 않으므로, 펼침 버튼과 이름을 직접 그려 긴 이름을 "…"로 자른다.
            // id는 예전 CollapsingHeader와 같게 만들어 펼쳐 둔 상태를 그대로 쓴다.
            let id = ui.make_persistent_id(&self.path);
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
            let header = ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - BADGE_WIDTH);
                ui.horizontal(|ui| {
                    state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                    name_label(ui, is_selected, text, &self.name)
                })
            })
            .inner;
            let label = header.inner;
            if label.clicked() {
                state.toggle(ui);
                output.action = Some(TreeAction::Select(self.path.clone()));
            }
            output.rows.push(TreeRow {
                path: self.path.clone(),
                depth,
                folder: Some(FolderRow { open: state.is_open(), state_id: id }),
            });
            let (path, children) = (&self.path, &mut self.children);
            state.show_body_indented(&header.response, ui, |ui| {
                for child in children.get_or_insert_with(|| read_children(path)) {
                    child.show_inner(ui, options, depth + 1, output);
                }
            });
            label
        } else {
            let response = ui
                .scope(|ui| {
                    ui.set_max_width(ui.available_width() - BADGE_WIDTH);
                    name_label(ui, is_selected, text, &self.name)
                })
                .inner;
            if response.clicked() {
                output.action = Some(TreeAction::Open(self.path.clone()));
            }
            output.rows.push(TreeRow { path: self.path.clone(), depth, folder: None });
            response
        };
        if is_selected && options.scroll_to_selected {
            response.scroll_to_me(None);
        }
        // 우클릭한 항목도 선택한다(Windows 탐색기와 같은 동작). 메뉴에서 고른 동작이 있으면 그쪽이 이긴다.
        if response.secondary_clicked() {
            output.action = Some(TreeAction::Select(self.path.clone()));
        }
        if let (Some(badge), Some(color)) = (badge, color) {
            let position = egui::pos2(right - BADGE_WIDTH / 2.0, response.rect.center().y);
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            ui.painter().text(position, egui::Align2::CENTER_CENTER, badge, font, color);
        }
        response.context_menu(|ui| {
            if let Some(chosen) = self.context_menu(ui, options.can_paste, is_root) {
                output.action = Some(chosen);
                ui.close();
            }
        });
    }

    /// 루트 폴더는 이름 변경·잘라내기·복사·삭제를 할 수 없다.
    fn context_menu(&self, ui: &mut egui::Ui, can_paste: bool, is_root: bool) -> Option<TreeAction> {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let path = || self.path.clone();
        let mut chosen = None;
        if !self.is_dir && ui.button("파일 열기").on_hover_text("기본 프로그램으로 엽니다").clicked() {
            chosen = Some(TreeAction::OpenWithDefaultApp(path()));
        }
        if !is_root && ui.button("이름 변경").clicked() {
            chosen = Some(TreeAction::Rename(path()));
        }
        if ui.button("파일 탐색기로 열기").clicked() {
            chosen = Some(TreeAction::Reveal(path()));
        }
        ui.separator();
        if !is_root && ui.button("잘라내기").clicked() {
            chosen = Some(TreeAction::Cut(path()));
        }
        if !is_root && ui.button("복사").clicked() {
            chosen = Some(TreeAction::Copy(path()));
        }
        if ui.add_enabled(can_paste, egui::Button::new("붙여넣기")).clicked() {
            // 파일에서 붙여넣으면 그 파일이 있는 폴더에 넣는다.
            let dir = if self.is_dir { path() } else { self.path.parent().map_or_else(path, Path::to_path_buf) };
            chosen = Some(TreeAction::Paste(dir));
        }
        if !is_root {
            ui.separator();
            if ui.button("삭제").clicked() {
                chosen = Some(TreeAction::Delete(path()));
            }
        }
        chosen
    }
}

/// 트리를 그릴 때 필요한 앱 상태.
pub struct ShowOptions<'a> {
    pub selected: Option<&'a Path>,
    /// 잘라내기·복사해 둔 항목이 있는지.
    pub can_paste: bool,
    /// 이름 색을 정하는 git 상태.
    pub git: &'a GitStatus,
    /// 키보드로 선택을 옮겼으니 선택한 항목이 보이게 스크롤한다.
    pub scroll_to_selected: bool,
}

pub struct TreeOutput {
    pub action: Option<TreeAction>,
    /// 화면에 보이는 행(펼친 폴더 안까지)을 위에서부터 차례로.
    pub rows: Vec<TreeRow>,
}

pub struct TreeRow {
    pub path: PathBuf,
    /// 루트가 0.
    pub depth: usize,
    /// 폴더면 Some.
    pub folder: Option<FolderRow>,
}

pub struct FolderRow {
    pub open: bool,
    /// 펼침 상태(CollapsingState)를 저장한 id. 키보드로 펼치고 접을 때 쓴다.
    pub state_id: egui::Id,
}

pub enum TreeAction {
    /// 선택만 한다(폴더 클릭, 우클릭).
    Select(PathBuf),
    /// 편집기 탭으로 연다(트리에서 클릭).
    Open(PathBuf),
    /// Windows에 연결된 기본 프로그램으로 연다(우클릭 메뉴).
    OpenWithDefaultApp(PathBuf),
    Rename(PathBuf),
    Reveal(PathBuf),
    Cut(PathBuf),
    Copy(PathBuf),
    /// 붙여넣을 폴더.
    Paste(PathBuf),
    Delete(PathBuf),
}

/// 선택 표시가 되는 이름. "…"로 잘렸으면 마우스를 올릴 때 전체 이름을 보여준다
/// (Label과 달리 selectable_label은 잘려도 전체 이름을 보여주지 않는다).
fn name_label(ui: &mut egui::Ui, is_selected: bool, text: egui::RichText, name: &str) -> egui::Response {
    let response = ui.selectable_label(is_selected, text.clone());
    let font = egui::TextStyle::Button.resolve(ui.style());
    let full_width = ui.painter().layout_no_wrap(text.text().to_owned(), font, egui::Color32::PLACEHOLDER).size().x;
    let text_width = response.rect.width() - 2.0 * ui.spacing().button_padding.x;
    if full_width > text_width + 0.5 { response.on_hover_text(name) } else { response }
}

/// 폴더 먼저, 그다음 파일을 이름순으로 정렬해 반환한다.
fn read_children(dir: &Path) -> Vec<Node> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut nodes: Vec<Node> = entries
        .flatten()
        .map(|entry| Node {
            path: entry.path(),
            name: entry.file_name().to_string_lossy().into_owned(),
            is_dir: entry.file_type().is_ok_and(|t| t.is_dir()),
            children: None,
        })
        .collect();
    nodes.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    nodes
}

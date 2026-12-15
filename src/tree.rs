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

    /// 트리를 그리고, 사용자가 클릭하거나 우클릭 메뉴에서 고른 동작을 반환한다.
    /// can_paste는 잘라내기·복사해 둔 항목이 있는지다. git 상태에 따라 이름에 색을 넣는다.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        selected: Option<&Path>,
        can_paste: bool,
        git: &GitStatus,
    ) -> Option<TreeAction> {
        let mut action = None;
        self.show_inner(ui, selected, can_paste, git, true, &mut action);
        action
    }

    fn show_inner(
        &mut self,
        ui: &mut egui::Ui,
        selected: Option<&Path>,
        can_paste: bool,
        git: &GitStatus,
        is_root: bool,
        action: &mut Option<TreeAction>,
    ) {
        let status = git.get(&self.path);
        let color = status.map(|status| status.color(ui.visuals().dark_mode));
        let badge = status.and_then(|status| status.badge(self.is_dir));
        let right = ui.max_rect().right();
        let response = if self.is_dir {
            // egui의 CollapsingHeader는 제목을 자르지 않으므로, 펼침 버튼과 이름을 직접 그려 긴 이름을 "…"로 자른다.
            // id는 예전 CollapsingHeader와 같게 만들어 펼쳐 둔 상태를 그대로 쓴다.
            let id = ui.make_persistent_id(&self.path);
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
            let header = ui.scope(|ui| {
                ui.set_max_width(ui.available_width() - BADGE_WIDTH);
                ui.horizontal(|ui| {
                    state.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
                    let mut text = egui::RichText::new(format!("📁 {}", self.name));
                    if let Some(color) = color {
                        text = text.color(color);
                    }
                    ui.add(egui::Label::new(text).sense(egui::Sense::click()).selectable(false))
                })
            })
            .inner;
            let label = header.inner;
            if label.clicked() {
                state.toggle(ui);
            }
            let (path, children) = (&self.path, &mut self.children);
            state.show_body_indented(&header.response, ui, |ui| {
                for child in children.get_or_insert_with(|| read_children(path)) {
                    child.show_inner(ui, selected, can_paste, git, false, action);
                }
            });
            label
        } else {
            let is_selected = selected == Some(self.path.as_path());
            let mut text = egui::RichText::new(&self.name);
            if let Some(color) = color {
                text = text.color(color);
            }
            let response = ui
                .scope(|ui| {
                    ui.set_max_width(ui.available_width() - BADGE_WIDTH);
                    ui.selectable_label(is_selected, text)
                })
                .inner;
            if response.clicked() {
                *action = Some(TreeAction::Open(self.path.clone()));
            }
            response
        };
        if let (Some(badge), Some(color)) = (badge, color) {
            let position = egui::pos2(right - BADGE_WIDTH / 2.0, response.rect.center().y);
            let font = egui::TextStyle::Monospace.resolve(ui.style());
            ui.painter().text(position, egui::Align2::CENTER_CENTER, badge, font, color);
        }
        response.context_menu(|ui| {
            if let Some(chosen) = self.context_menu(ui, can_paste, is_root) {
                *action = Some(chosen);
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

pub enum TreeAction {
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

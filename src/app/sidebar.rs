//! 좌측 아이콘 바와, 아이콘에 따라 바뀌는 사이드 패널(탐색기 / 프로젝트 / 설정).

use eframe::egui;

use super::ViewerApp;
use crate::config::Project;

#[derive(Clone, Copy, PartialEq)]
pub enum SidebarView {
    Explorer,
    Projects,
    Settings,
}

impl SidebarView {
    fn icon(self) -> &'static str {
        match self {
            SidebarView::Explorer => "🗀",
            SidebarView::Projects => "★",
            SidebarView::Settings => "⚙",
        }
    }

    fn label(self) -> &'static str {
        match self {
            SidebarView::Explorer => "탐색기",
            SidebarView::Projects => "프로젝트",
            SidebarView::Settings => "설정",
        }
    }
}

/// 이름 변경 중인 프로젝트.
pub struct ProjectRename {
    index: usize,
    name: String,
    /// 입력창이 처음 뜰 때 한 번만 포커스를 준다. 그 뒤 포커스를 잃으면 이름 변경을 끝낸다.
    focus_given: bool,
}

/// 프로젝트 목록을 그리는 동안 생긴 클릭 결과. 목록을 다 그린 뒤 처리한다.
enum ProjectAction {
    Open(usize),
    StartRename(usize),
    FinishRename,
    CancelRename,
    Delete(usize),
}

impl ViewerApp {
    pub(super) fn show_activity_bar(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(6, 10));
        egui::Panel::left("activity_bar").resizable(false).exact_size(48.0).frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            let mut icon_button = |ui: &mut egui::Ui, view: SidebarView| {
                let text = egui::RichText::new(view.icon()).size(22.0);
                let response = ui.selectable_label(self.sidebar_view == view, text).on_hover_text(view.label());
                if response.clicked() {
                    self.sidebar_view = view;
                }
            };
            ui.vertical_centered(|ui| {
                icon_button(ui, SidebarView::Explorer);
                icon_button(ui, SidebarView::Projects);
            });
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                icon_button(ui, SidebarView::Settings);
            });
        });
    }

    pub(super) fn show_side_panel(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(12, 10));
        egui::Panel::left("side_panel").resizable(true).default_size(260.0).frame(frame).show(ui, |ui| {
            ui.strong(self.sidebar_view.label());
            ui.separator();
            match self.sidebar_view {
                SidebarView::Explorer => self.show_explorer(ui),
                SidebarView::Projects => self.show_projects(ui),
                SidebarView::Settings => self.show_settings(ui),
            }
        });
    }

    fn show_explorer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("폴더 열기").clicked() {
                self.open_folder_dialog();
            }
            if let Some(root) = self.tree.as_ref().map(|tree| tree.path().to_path_buf()) {
                if ui.button("새로고침").clicked() {
                    self.open_folder(&root);
                }
            }
        });
        ui.separator();

        let selected = self.active_tab_ref().and_then(|tab| tab.document()).map(|d| d.path.clone());
        let mut clicked = None;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            if let Some(tree) = self.tree.as_mut() {
                clicked = tree.show(ui, selected.as_deref());
            }
        });
        if let Some(path) = clicked {
            self.open_file(&path);
        }
    }

    fn show_projects(&mut self, ui: &mut egui::Ui) {
        let current_folder = self.tree.as_ref().map(|tree| tree.path().to_path_buf());
        let save_button = ui.add_enabled(current_folder.is_some(), egui::Button::new("현재 폴더 저장"));
        if save_button.on_disabled_hover_text("탐색기에서 폴더를 먼저 여세요").clicked() {
            if let Some(path) = current_folder.clone() {
                self.save_project(path);
            }
        }
        ui.separator();

        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (index, project) in self.config.projects.iter().enumerate() {
                if let Some(rename) = self.renaming_project.as_mut().filter(|r| r.index == index) {
                    // Enter나 다른 곳 클릭으로 확정, Esc로 취소.
                    let response = ui.text_edit_singleline(&mut rename.name);
                    if !rename.focus_given {
                        response.request_focus();
                        rename.focus_given = true;
                    } else if !response.has_focus() {
                        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        action = Some(if cancelled { ProjectAction::CancelRename } else { ProjectAction::FinishRename });
                    }
                    continue;
                }
                let is_current = current_folder.as_deref() == Some(project.path.as_path());
                let response = ui
                    .selectable_label(is_current, &project.name)
                    .on_hover_text(project.path.display().to_string());
                if response.clicked() {
                    action = Some(ProjectAction::Open(index));
                }
                response.context_menu(|ui| {
                    if ui.button("이름 변경").clicked() {
                        action = Some(ProjectAction::StartRename(index));
                        ui.close();
                    }
                    if ui.button("목록에서 삭제").clicked() {
                        action = Some(ProjectAction::Delete(index));
                        ui.close();
                    }
                });
            }
        });
        if self.config.projects.is_empty() {
            ui.weak("저장된 프로젝트가 없습니다.\n탐색기에서 폴더를 연 뒤 저장하세요.");
        } else {
            ui.weak("우클릭: 이름 변경 / 삭제");
        }

        match action {
            Some(ProjectAction::Open(index)) => {
                let path = self.config.projects[index].path.clone();
                if path.is_dir() {
                    self.open_folder(&path);
                    self.sidebar_view = SidebarView::Explorer;
                } else {
                    self.status = Some(format!("폴더가 없습니다: {}", path.display()));
                }
            }
            Some(ProjectAction::StartRename(index)) => {
                let name = self.config.projects[index].name.clone();
                self.renaming_project = Some(ProjectRename { index, name, focus_given: false });
            }
            Some(ProjectAction::FinishRename) => {
                if let Some(rename) = self.renaming_project.take() {
                    let name = rename.name.trim();
                    if !name.is_empty() {
                        self.config.projects[rename.index].name = name.to_owned();
                        self.save_config();
                    }
                }
            }
            Some(ProjectAction::CancelRename) => self.renaming_project = None,
            Some(ProjectAction::Delete(index)) => {
                self.config.projects.remove(index);
                self.renaming_project = None;
                self.save_config();
            }
            None => {}
        }
    }

    fn save_project(&mut self, path: std::path::PathBuf) {
        if self.config.projects.iter().any(|project| project.path == path) {
            self.status = Some("이미 저장된 폴더입니다".to_owned());
            return;
        }
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        self.config.projects.push(Project { name, path });
        self.save_config();
    }

    fn show_settings(&mut self, ui: &mut egui::Ui) {
        if ui.checkbox(&mut self.config.dark_mode, "다크 모드").changed() {
            self.apply_theme(ui.ctx());
            self.save_config();
        }
        ui.add_space(12.0);

        ui.label("폴더 열기 기본 위치");
        match &self.config.default_folder {
            Some(folder) => ui.monospace(folder.display().to_string()),
            None => ui.weak("(지정 안 함)"),
        };
        ui.horizontal(|ui| {
            if ui.button("변경").clicked() {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.config.default_folder = Some(folder);
                    self.save_config();
                }
            }
            if self.config.default_folder.is_some() && ui.button("지우기").clicked() {
                self.config.default_folder = None;
                self.save_config();
            }
        });
    }
}

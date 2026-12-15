//! 좌측 아이콘 바와, 아이콘에 따라 바뀌는 사이드 패널(탐색기 / 프로젝트 / 설정).

use eframe::egui;

use super::ViewerApp;
use super::editor::{GIT_ICON, TabKind, help_icon};
use crate::config::{EnvVar, Project, TextLayout};

#[derive(Clone, Copy, PartialEq)]
pub enum SidebarView {
    Explorer,
    Search,
    Projects,
}

impl SidebarView {
    fn icon(self) -> &'static str {
        match self {
            SidebarView::Explorer => "🗀",
            SidebarView::Search => "🔍",
            SidebarView::Projects => "★",
        }
    }

    fn label(self) -> &'static str {
        match self {
            SidebarView::Explorer => "탐색기",
            SidebarView::Search => "검색",
            SidebarView::Projects => "프로젝트",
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
    /// 끌어 놓기로 from번째 항목을 insert 자리(그 앞)로 옮긴다.
    Move { from: usize, insert: usize },
}

impl ViewerApp {
    pub(super) fn show_activity_bar(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(6, 10));
        egui::Panel::left("activity_bar").resizable(false).exact_size(48.0).frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            // 아래 icon_button이 self를 빌리므로 Git 탭 상태는 미리 읽고, 클릭 처리는 나중에 한다.
            let git_open = matches!(self.active_tab_ref().map(|tab| &tab.kind), Some(TabKind::GitLog(_)));
            let mut git_clicked = false;
            let mut sync_clicked = false;
            let mut icon_button = |ui: &mut egui::Ui, view: SidebarView| {
                let text = egui::RichText::new(view.icon()).size(22.0);
                let response = ui.selectable_label(self.sidebar_view == view, text).on_hover_text(view.label());
                if response.clicked() {
                    self.sidebar_view = view;
                }
            };
            ui.vertical_centered(|ui| {
                icon_button(ui, SidebarView::Explorer);
                icon_button(ui, SidebarView::Search);
                icon_button(ui, SidebarView::Projects);
                // 설정처럼 넓게 보도록 사이드 패널이 아니라 편집 영역의 탭으로 연다.
                let text = egui::RichText::new(GIT_ICON).size(22.0);
                let response = ui.selectable_label(git_open, text).on_hover_text("Git 그래프
우클릭: 동기화");
                git_clicked = response.clicked();
                response.context_menu(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    if ui.button("동기화").on_hover_text("탐색기 색과 Git 그래프를 다시 읽습니다").clicked() {
                        sync_clicked = true;
                        ui.close();
                    }
                });
            });
            if git_clicked {
                self.open_git_log();
            }
            if sync_clicked {
                self.sync_git();
            }
            // 설정은 넓게 보도록 사이드 패널이 아니라 편집 영역의 탭으로 연다.
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                let settings_open = matches!(self.active_tab_ref().map(|tab| &tab.kind), Some(TabKind::Settings));
                let text = egui::RichText::new("⚙").size(22.0);
                if ui.selectable_label(settings_open, text).on_hover_text("설정").clicked() {
                    self.open_settings();
                }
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
                SidebarView::Search => self.show_search(ui),
                SidebarView::Projects => self.show_projects(ui),
            }
        });
    }

    fn show_projects(&mut self, ui: &mut egui::Ui) {
        let current_folder = self.tree.as_ref().map(|tree| tree.path().to_path_buf());
        let save_clicked = ui
            .horizontal(|ui| {
                let save_button = ui.add_enabled(current_folder.is_some(), egui::Button::new("현재 폴더 저장"));
                help_icon(ui).on_hover_text("끌어서 순서 변경\n우클릭: 이름 변경 / 삭제");
                save_button.on_disabled_hover_text("탐색기에서 폴더를 먼저 여세요").clicked()
            })
            .inner;
        if save_clicked && let Some(path) = current_folder.clone() {
            self.save_project(path);
        }
        // 안내는 목록 위에 둔다. 목록이 남은 높이를 다 차지해서 아래에 두면 잘린다.
        if self.config.projects.is_empty() {
            ui.weak("저장된 프로젝트가 없습니다.\n탐색기에서 폴더를 연 뒤 저장하세요.");
        }
        ui.separator();

        let mut action = None;
        let mut row_rects = Vec::new();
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
                    row_rects.push(response.rect);
                    continue;
                }
                let is_current = current_folder.as_deref() == Some(project.path.as_path());
                let response = ui
                    .selectable_label(is_current, &project.name)
                    .interact(egui::Sense::drag())
                    .on_hover_text(project.path.display().to_string());
                if response.clicked() {
                    action = Some(ProjectAction::Open(index));
                }
                if response.drag_started() {
                    self.dragging_project = Some(index);
                }
                row_rects.push(response.rect);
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
            if let Some(from) = self.dragging_project
                && let Some(drop) = drag_project(ui, from, &row_rects)
            {
                action = Some(drop);
            }
        });

        match action {
            Some(ProjectAction::Open(index)) => {
                let path = self.config.projects[index].path.clone();
                if path.is_dir() {
                    self.switch_folder(path, ui.ctx());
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
            Some(ProjectAction::Move { from, insert }) => {
                self.dragging_project = None;
                // 앞에서 빼면 뒤쪽 자리가 하나씩 당겨진다.
                let to = if insert > from { insert - 1 } else { insert };
                if to != from {
                    let project = self.config.projects.remove(from);
                    self.config.projects.insert(to, project);
                    self.renaming_project = None;
                    self.save_config();
                }
            }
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
        self.config.projects.push(Project { name, path, env_vars: Vec::new() });
        self.save_config();
    }

    pub(super) fn show_settings(&mut self, ui: &mut egui::Ui) {
        ui.heading("설정");
        ui.add_space(12.0);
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

        let mut changed = false;
        changed |= text_layout_settings(ui, "텍스트 편집기", &mut self.config.text_editor, TextLayout::EDITOR);
        changed |= text_layout_settings(ui, "md 편집기", &mut self.config.markdown_editor, TextLayout::EDITOR);
        changed |= text_layout_settings(ui, "md 보기", &mut self.config.markdown_viewer, TextLayout::VIEWER);

        ui.add_space(16.0);
        ui.strong("터미널 환경변수");
        ui.weak("새로 여는 터미널부터 적용됩니다. 값에 %PATH% 처럼 다른 변수를 넣을 수 있습니다.");
        ui.add_space(6.0);
        ui.label("공통");
        changed |= env_vars_editor(ui, "env_global", &mut self.config.env_vars);
        ui.add_space(10.0);
        changed |= self.project_env_vars_settings(ui);

        if changed {
            self.save_config();
        }
    }

    /// 프로젝트를 골라 그 프로젝트의 환경변수를 고친다. 처음에는 지금 연 폴더의 프로젝트를 고른다.
    fn project_env_vars_settings(&mut self, ui: &mut egui::Ui) -> bool {
        ui.label("프로젝트별 (같은 이름이면 공통 값을 덮어씀)");
        if self.config.projects.is_empty() {
            ui.weak("프로젝트 탭에서 폴더를 먼저 저장하세요.");
            return false;
        }
        let current_folder = self.tree.as_ref().map(|tree| tree.path().to_path_buf());
        let selected = self
            .env_project
            .clone()
            .or(current_folder)
            .and_then(|path| self.config.projects.iter().position(|project| project.path == path))
            .unwrap_or(0);
        let mut chosen = selected;
        egui::ComboBox::from_id_salt("env_project")
            .selected_text(&self.config.projects[selected].name)
            .width(ui.available_width() - 8.0)
            .show_ui(ui, |ui| {
                for (index, project) in self.config.projects.iter().enumerate() {
                    ui.selectable_value(&mut chosen, index, &project.name);
                }
            });
        let project = &mut self.config.projects[chosen];
        self.env_project = Some(project.path.clone());
        env_vars_editor(ui, ("env_project", &project.path), &mut project.env_vars)
    }
}

/// 프로젝트 목록을 끄는 중이면 놓일 자리에 선을 긋고, 손을 떼면 옮길 위치를 반환한다.
fn drag_project(ui: &egui::Ui, from: usize, row_rects: &[egui::Rect]) -> Option<ProjectAction> {
    let (pointer, released) =
        ui.input(|i| (i.pointer.interact_pos(), i.pointer.any_released() || !i.pointer.any_down()));
    // 포인터보다 위에 있는 항목 수 = 놓일 자리.
    let insert = pointer.map(|pointer| row_rects.iter().filter(|rect| rect.center().y < pointer.y).count());
    if released {
        // 창 밖에서 놓으면 제자리(from)에 둬서 끌기만 끝낸다.
        return Some(ProjectAction::Move { from, insert: insert.unwrap_or(from) });
    }
    let (pointer, insert) = (pointer?, insert?);
    let gap = ui.spacing().item_spacing.y / 2.0;
    let y = match row_rects.get(insert) {
        Some(rect) => rect.top() - gap,
        None => row_rects.last().map_or(pointer.y, |rect| rect.bottom() + gap),
    };
    ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(2.0, ui.visuals().selection.bg_fill));
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    None
}

/// 이름·값 목록 편집기. 바뀌었으면 true.
fn env_vars_editor(ui: &mut egui::Ui, id_salt: impl std::hash::Hash + std::fmt::Debug, env_vars: &mut Vec<EnvVar>) -> bool {
    let mut changed = false;
    let mut removed = None;
    // Grid 안에서는 입력란 폭 지정이 무시되어 좁아지므로, 한 줄씩 놓고 폭을 직접 정한다.
    let row_height = ui.spacing().interact_size.y;
    let name_width = 180.0;
    let value_width = (ui.available_width() - name_width - 40.0).max(120.0);
    ui.push_id(id_salt, |ui| {
        for (index, var) in env_vars.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let name = egui::TextEdit::singleline(&mut var.name).hint_text("이름");
                changed |= ui.add_sized([name_width, row_height], name).changed();
                let value = egui::TextEdit::singleline(&mut var.value).hint_text("값");
                changed |= ui.add_sized([value_width, row_height], value).on_hover_text(&var.value).changed();
                if ui.small_button("✕").on_hover_text("삭제").clicked() {
                    removed = Some(index);
                }
            });
        }
    });
    if let Some(index) = removed {
        env_vars.remove(index);
        changed = true;
    }
    if ui.small_button("+ 추가").clicked() {
        env_vars.push(EnvVar::default());
        changed = true;
    }
    changed
}

/// 글자 크기·줄 간격·자간 슬라이더. 설정 파일에 저장해야 하면 true.
fn text_layout_settings(ui: &mut egui::Ui, title: &str, layout: &mut TextLayout, default: TextLayout) -> bool {
    let mut save = false;
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.label(title);
        if *layout != default && ui.small_button("기본값").clicked() {
            *layout = default;
            save = true;
        }
    });
    egui::Grid::new(title).num_columns(2).show(ui, |ui| {
        let rows = [
            ("글자 크기", &mut layout.font_size, TextLayout::FONT_SIZE_RANGE, 1.0),
            ("줄 간격", &mut layout.line_spacing, 1.2..=2.5, 0.05),
            ("자간", &mut layout.letter_spacing, -1.0..=4.0, 0.1),
        ];
        for (label, value, range, step) in rows {
            ui.label(label);
            let response = ui.add(egui::Slider::new(value, range).step_by(step));
            // 끄는 동안에는 화면에만 반영하고, 손을 뗄 때 한 번 저장한다.
            save |= response.drag_stopped() || (response.changed() && !response.dragged());
            ui.end_row();
        }
    });
    save
}

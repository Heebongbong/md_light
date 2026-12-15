//! Git 탭: 커밋 그래프와 고른 커밋의 메시지·변경 파일. 보기 전용이다.
//! .git이 바뀌거나 아이콘 바에서 "동기화"를 누르면 stale로 표시되고, 탭이 보일 때 다시 읽는다.

use std::path::{Path, PathBuf};

use eframe::egui;

use super::ViewerApp;
use super::editor::TabKind;
use crate::git_log::{CommitDetail, GitLog};

const ROW_HEIGHT: f32 = 22.0;
const LANE_WIDTH: f32 = 14.0;
const LANE_COLORS: [egui::Color32; 7] = [
    egui::Color32::from_rgb(86, 156, 214),
    egui::Color32::from_rgb(229, 160, 60),
    egui::Color32::from_rgb(198, 120, 221),
    egui::Color32::from_rgb(110, 180, 90),
    egui::Color32::from_rgb(224, 108, 117),
    egui::Color32::from_rgb(86, 182, 194),
    egui::Color32::from_rgb(200, 170, 80),
];

pub struct GitView {
    /// 로그를 읽은 폴더.
    folder: PathBuf,
    log: Result<GitLog, String>,
    selected: Option<usize>,
    detail: Option<CommitDetail>,
    /// 다시 읽어야 한다. 탭이 보일 때 읽어서, 가려진 탭은 자원을 쓰지 않는다.
    stale: bool,
}

impl GitView {
    fn load(folder: &Path) -> Self {
        GitView { folder: folder.to_path_buf(), log: GitLog::load(folder), selected: None, detail: None, stale: false }
    }

    /// 다시 읽되, 고른 커밋이 아직 있으면 계속 고른 상태로 둔다.
    fn reload(&mut self) {
        let folder = self.folder.clone();
        let selected_hash = self.detail.take().map(|detail| detail.hash);
        *self = GitView::load(&folder);
        if let (Some(hash), Ok(log)) = (selected_hash, &self.log)
            && let Some(index) = log.commits.iter().position(|commit| commit.hash == hash)
        {
            self.selected = Some(index);
            self.detail = Some(CommitDetail::load(&folder, &hash));
        }
    }
}

impl ViewerApp {
    pub(super) fn mark_git_log_stale(&mut self) {
        for tab in &mut self.tabs {
            if let TabKind::GitLog(view) = &mut tab.kind {
                view.stale = true;
            }
        }
    }

    /// Git 탭을 연다. 이미 열려 있으면 그 탭으로 가고, 그사이 폴더가 바뀌었으면 다시 읽는다.
    pub(super) fn open_git_log(&mut self) {
        let Some(folder) = self.current_folder().map(Path::to_path_buf) else {
            self.status = Some("탐색기에서 폴더를 먼저 여세요".to_owned());
            return;
        };
        match self.tabs.iter_mut().find(|tab| matches!(tab.kind, TabKind::GitLog(_))) {
            Some(tab) => {
                if let TabKind::GitLog(view) = &mut tab.kind
                    && view.folder != folder
                {
                    *view = GitView::load(&folder);
                }
                self.active_tab = Some(tab.id);
            }
            None => self.add_tab(TabKind::GitLog(GitView::load(&folder))),
        }
    }
}

pub(super) fn show_git_view(ui: &mut egui::Ui, view: &mut GitView) {
    if view.stale {
        view.reload();
    }
    ui.horizontal(|ui| {
        ui.weak(view.folder.display().to_string());
        if let Ok(log) = &view.log {
            ui.weak(format!("커밋 {}개", log.commits.len()));
        }
    });
    ui.separator();
    let log = match &view.log {
        Ok(log) => log,
        Err(e) => {
            ui.weak(e);
            return;
        }
    };

    if let Some(detail) = &view.detail {
        egui::Panel::bottom("git_commit_detail").resizable(true).default_size(220.0).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("git_detail_scroll").auto_shrink(false).show(ui, |ui| {
                show_commit_detail(ui, log, view.selected, detail);
            });
        });
    }

    let mut clicked = None;
    egui::ScrollArea::vertical().id_salt("git_log_scroll").auto_shrink(false).show_rows(
        ui,
        ROW_HEIGHT,
        log.commits.len(),
        |ui, range| {
            for index in range {
                if draw_row(ui, log, index, view.selected == Some(index)).clicked() {
                    clicked = Some(index);
                }
            }
        },
    );
    if let Some(index) = clicked {
        view.selected = Some(index);
        view.detail = Some(CommitDetail::load(&view.folder, &log.commits[index].hash));
    }
}

/// 커밋 한 줄: 그래프, 이름표, 제목, 작성자, 날짜(오른쪽 끝).
fn draw_row(ui: &mut egui::Ui, log: &GitLog, index: usize, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let visuals = ui.visuals();
    if selected {
        painter.rect_filled(rect, 2.0, visuals.selection.bg_fill);
    } else if response.hovered() {
        painter.rect_filled(rect, 2.0, visuals.widgets.hovered.weak_bg_fill);
    }

    // 그래프
    let row = &log.rows[index];
    let lane_x = |column: usize| rect.left() + 4.0 + LANE_WIDTH * (column as f32 + 0.5);
    let (top, middle, bottom) = (rect.top(), rect.center().y, rect.bottom());
    for line in &row.lines {
        let (from_y, to_y, color_column) = if line.top_half { (top, middle, line.from) } else { (middle, bottom, line.to) };
        let points = [egui::pos2(lane_x(line.from), from_y), egui::pos2(lane_x(line.to), to_y)];
        painter.line_segment(points, egui::Stroke::new(1.5, lane_color(color_column)));
    }
    let node = egui::pos2(lane_x(row.column), middle);
    let commit = &log.commits[index];
    if commit.parents.len() > 1 {
        // 병합 커밋은 속이 빈 점.
        painter.circle(node, 4.0, visuals.panel_fill, egui::Stroke::new(1.5, lane_color(row.column)));
    } else {
        painter.circle_filled(node, 4.0, lane_color(row.column));
    }

    // 날짜를 먼저 오른쪽 끝에 그리고, 나머지 글자는 그 앞에서 자른다.
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let weak = visuals.weak_text_color();
    let date = painter.layout_no_wrap(commit.date.clone(), small.clone(), weak);
    let date_left = rect.right() - 6.0 - date.size().x;
    painter.galley(egui::pos2(date_left, middle - date.size().y / 2.0), date, weak);
    let text_painter = painter.with_clip_rect(rect.with_max_x(date_left - 8.0));

    let mut x = lane_x(log.width.max(1) - 1) + LANE_WIDTH / 2.0 + 6.0;
    for name in &commit.refs {
        let (text, fill) = ref_chip(name, visuals);
        let galley = text_painter.layout_no_wrap(text, small.clone(), visuals.strong_text_color());
        let chip = egui::Rect::from_min_size(
            egui::pos2(x, middle - galley.size().y / 2.0 - 1.0),
            galley.size() + egui::vec2(8.0, 2.0),
        );
        text_painter.rect_filled(chip, 3.0, fill);
        text_painter.galley(chip.min + egui::vec2(4.0, 1.0), galley, visuals.strong_text_color());
        x = chip.right() + 4.0;
    }
    let subject = text_painter.layout_no_wrap(commit.subject.clone(), font, visuals.text_color());
    let subject_width = subject.size().x;
    text_painter.galley(egui::pos2(x + 2.0, middle - subject.size().y / 2.0), subject, visuals.text_color());
    let author = text_painter.layout_no_wrap(commit.author.clone(), small, weak);
    text_painter.galley(egui::pos2(x + subject_width + 12.0, middle - author.size().y / 2.0), author, weak);
    response
}

/// 이름표 글자와 배경색. 지금 브랜치(HEAD)는 강조색, 원격 브랜치·태그는 다른 색으로 구분한다.
fn ref_chip(name: &str, visuals: &egui::Visuals) -> (String, egui::Color32) {
    let tint = |color: egui::Color32| color.gamma_multiply(0.45);
    if let Some(branch) = name.strip_prefix("HEAD -> ") {
        (format!("● {branch}"), tint(LANE_COLORS[0]))
    } else if let Some(tag) = name.strip_prefix("tag: ") {
        (format!("tag {tag}"), tint(LANE_COLORS[6]))
    } else if name.contains('/') || name == "HEAD" {
        (name.to_owned(), visuals.widgets.inactive.weak_bg_fill)
    } else {
        (name.to_owned(), tint(LANE_COLORS[3]))
    }
}

fn show_commit_detail(ui: &mut egui::Ui, log: &GitLog, selected: Option<usize>, detail: &CommitDetail) {
    if let Some(commit) = selected.and_then(|index| log.commits.get(index)) {
        ui.horizontal(|ui| {
            ui.monospace(&detail.hash);
            if ui.small_button("복사").on_hover_text("커밋 해시 복사").clicked() {
                ui.ctx().copy_text(detail.hash.clone());
            }
        });
        ui.weak(format!("{} · {}", commit.author, commit.date));
    }
    ui.add_space(6.0);
    ui.add(egui::Label::new(&detail.message).selectable(true));
    ui.add_space(8.0);
    ui.strong(format!("변경 파일 {}개", detail.files.len()));
    for (status, path) in &detail.files {
        ui.horizontal(|ui| {
            ui.monospace(status);
            ui.label(path);
        });
    }
}

fn lane_color(column: usize) -> egui::Color32 {
    LANE_COLORS[column % LANE_COLORS.len()]
}

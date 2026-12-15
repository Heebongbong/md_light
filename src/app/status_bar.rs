//! 창 맨 아래 상태줄. 파일 탭이면 경로·커서 위치·저장 상태를, 터미널 탭이면 어떤 셸인지 보여준다.

use std::time::Duration;

use eframe::egui;

use super::ViewerApp;
use super::editor::TabKind;

/// 저장 후 "저장됨"을 보여주는 시간.
const SAVED_NOTICE_DURATION: Duration = Duration::from_secs(2);

impl ViewerApp {
    pub(super) fn show_status_bar(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(12, 4));
        egui::Panel::bottom("status_bar").frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.style_mut().override_font_id = Some(egui::FontId::proportional(12.0));
                ui.spacing_mut().item_spacing.x = 16.0;

                match self.active_tab_ref().map(|tab| &tab.kind) {
                    Some(TabKind::Document { document, editing_markdown, view, .. }) => {
                        ui.label(document.path.display().to_string());
                        if let Some(status) = &self.status {
                            ui.colored_label(ui.visuals().warn_fg_color, status);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(if document.read_only { "읽기 전용 (UTF-8 아님)" } else { "UTF-8" });
                            if document.is_markdown && !editing_markdown {
                                ui.label("미리보기");
                            } else if let Some((line, column)) = view.cursor {
                                ui.label(format!("줄 {line}, 열 {column}"));
                            }
                            if document.dirty {
                                ui.label("수정됨");
                            } else if let Some(remaining) = self.saved_notice_remaining() {
                                ui.label("저장됨");
                                ui.ctx().request_repaint_after(remaining);
                            }
                        });
                    }
                    Some(TabKind::Terminal { title, .. }) => {
                        ui.label(format!("▶ {title}"));
                    }
                    Some(TabKind::Settings | TabKind::GitLog(_)) | None => {
                        if let Some(status) = &self.status {
                            ui.colored_label(ui.visuals().warn_fg_color, status);
                        }
                    }
                }
            });
        });
    }

    /// "저장됨"을 아직 보여줘야 하면 남은 시간을 반환한다.
    fn saved_notice_remaining(&self) -> Option<Duration> {
        let elapsed = self.saved_at?.elapsed();
        SAVED_NOTICE_DURATION.checked_sub(elapsed).filter(|d| !d.is_zero())
    }
}

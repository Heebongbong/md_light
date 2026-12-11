//! 앱 안에 그리는 확인 창: 저장하지 않은 탭 닫기, 휴지통으로 삭제.
//!
//! Windows 기본 메시지 창 대신 egui로 그려 앱 테마·글꼴을 따른다. 앱 안의 창은 답을 기다리며
//! 멈추지 않으므로, 하려던 일을 Confirm에 기억해 두었다가 답을 받으면 이어서 한다.

use std::path::PathBuf;

use eframe::egui;

use super::ViewerApp;
use super::editor::{self, TabKind};

pub enum Confirm {
    /// 탭들을 차례로 닫다가 저장하지 않은 파일을 만났다. 첫 id가 지금 물어보는 탭이다.
    CloseTabs { tab_ids: Vec<u64>, after: AfterClose },
    /// 다른 폴더로 바꾸면 고정하지 않은 터미널이 종료된다.
    SwitchFolder { path: PathBuf, terminals: usize },
    Delete(PathBuf),
}

/// 탭을 다 닫은 뒤에 이어서 할 일.
pub enum AfterClose {
    Nothing,
    CloseWindow,
    OpenFolder(PathBuf),
}

#[derive(Clone, Copy)]
enum Answer {
    Save,
    Discard,
    Continue,
    Delete,
    Cancel,
}

impl ViewerApp {
    /// 탭들을 차례로 닫는다. 저장하지 않은 파일을 만나면 확인 창을 띄우고 멈췄다가,
    /// 답을 받으면 나머지를 이어서 닫는다. 다 닫으면 after를 한다.
    pub(super) fn close_tabs_in_order(&mut self, tab_ids: Vec<u64>, after: AfterClose, ctx: &egui::Context) {
        for (index, &id) in tab_ids.iter().enumerate() {
            let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else { continue };
            if tab.document().is_some_and(|document| document.dirty) {
                // 어느 파일을 묻는지 보이도록 그 탭으로 이동한다.
                self.active_tab = Some(id);
                self.confirm = Some(Confirm::CloseTabs { tab_ids: tab_ids[index..].to_vec(), after });
                return;
            }
            self.close_tab(id);
        }
        match after {
            AfterClose::Nothing => {}
            AfterClose::CloseWindow => {
                self.exit_confirmed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            AfterClose::OpenFolder(path) => self.open_folder_with_tabs(&path),
        }
    }

    fn close_tab(&mut self, id: u64) {
        if self.tabs.iter().any(|tab| tab.id == id && matches!(tab.kind, TabKind::Terminal { .. })) {
            self.terminals.kill(id);
        }
        self.remove_tab(id);
    }

    pub(super) fn show_confirm(&mut self, ctx: &egui::Context) {
        let Some(confirm) = &self.confirm else { return };
        let (title, message, buttons): (&str, String, &[(Answer, &str)]) = match confirm {
            Confirm::CloseTabs { tab_ids, .. } => {
                let path = self.tabs.iter().find(|tab| tab.id == tab_ids[0]).and_then(|tab| tab.document());
                (
                    "저장하지 않은 변경",
                    format!("{}\n\n변경 내용을 저장할까요?", path.map_or_else(String::new, |d| d.path.display().to_string())),
                    &[(Answer::Save, "저장"), (Answer::Discard, "저장 안 함"), (Answer::Cancel, "취소")],
                )
            }
            Confirm::SwitchFolder { terminals, .. } => (
                "폴더 바꾸기",
                format!("고정하지 않은 터미널 {terminals}개가 종료됩니다.\n계속 실행하려면 취소한 뒤 그 탭을 고정하세요."),
                &[(Answer::Continue, "계속"), (Answer::Cancel, "취소")],
            ),
            Confirm::Delete(path) => (
                "삭제",
                format!("{}\n\n휴지통으로 옮길까요?", path.display()),
                &[(Answer::Delete, "삭제"), (Answer::Cancel, "취소")],
            ),
        };

        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::new("confirm")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(egui::RichText::new(title).strong().size(15.0));
            ui.add_space(8.0);
            ui.label(message);
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // 오른쪽부터 놓이므로 거꾸로 놓아야 왼쪽→오른쪽 순서가 된다. 첫 버튼(주 동작)은 강조한다.
                for (index, &(choice, label)) in buttons.iter().enumerate().rev() {
                    let mut button = egui::Button::new(label).min_size(egui::vec2(72.0, 26.0));
                    if index == 0 {
                        button = button.fill(ui.visuals().selection.bg_fill);
                    }
                    if ui.add(button).clicked() {
                        answer = Some(choice);
                    }
                }
            });
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                answer = Some(buttons[0].0);
            }
        });
        // Esc나 창 바깥 클릭은 취소로 본다.
        if answer.is_none() && modal.should_close() {
            answer = Some(Answer::Cancel);
        }
        let Some(answer) = answer else { return };
        let Some(confirm) = self.confirm.take() else { return };
        self.apply_answer(confirm, answer, ctx);
    }

    fn apply_answer(&mut self, confirm: Confirm, answer: Answer, ctx: &egui::Context) {
        match (confirm, answer) {
            (Confirm::CloseTabs { tab_ids, after }, Answer::Save) => {
                let document = self.tabs.iter_mut().find(|tab| tab.id == tab_ids[0]).and_then(|tab| tab.document_mut());
                if let Some(Err(e)) = document.map(editor::save_document) {
                    // 저장에 실패하면 닫지 않고 멈춘다.
                    self.status = Some(e);
                    return;
                }
                self.close_tabs_in_order(tab_ids, after, ctx);
            }
            (Confirm::CloseTabs { tab_ids, after }, Answer::Discard) => {
                self.close_tab(tab_ids[0]);
                self.close_tabs_in_order(tab_ids[1..].to_vec(), after, ctx);
            }
            (Confirm::SwitchFolder { path, .. }, Answer::Continue) => self.leave_folder(path, ctx),
            (Confirm::Delete(path), Answer::Delete) => {
                if let Err(e) = self.delete_to_recycle_bin(&path) {
                    self.status = Some(e);
                }
            }
            // 취소: 하던 일을 여기서 멈춘다.
            _ => {}
        }
    }
}

//! 사이드 패널의 탐색기: 폴더 트리와 우클릭 메뉴(이름 변경·잘라내기·복사·붙여넣기·삭제 등).

use std::path::{Path, PathBuf};

use eframe::egui;

use super::ViewerApp;
use super::confirm::Confirm;
use crate::file_ops;
use crate::git_status::GitStatus;
use crate::git_watch::GitWatcher;
use crate::tree::TreeAction;

/// 잘라내기·복사로 기억해 둔 항목. 프로그램 안에서만 쓰며 Windows 클립보드와는 별개다.
pub struct FileClipboard {
    path: PathBuf,
    cut: bool,
}

/// 이름 변경 창에서 고치고 있는 항목.
pub struct FileRename {
    path: PathBuf,
    name: String,
    /// 창이 처음 뜰 때 한 번만 입력란에 포커스를 준다.
    focus_given: bool,
}

impl ViewerApp {
    pub(super) fn show_explorer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("폴더 열기").clicked() {
                self.open_folder_dialog(ui.ctx());
            }
            if self.tree.is_some() && ui.button("새로고침").clicked() {
                // 폴더를 연 뒤 git init 했을 수도 있으니 .git 감시도 다시 시작한다.
                self.watched_folder = None;
                self.refresh_tree();
            }
        });
        ui.separator();

        let selected = self.active_tab_ref().and_then(|tab| tab.document()).map(|d| d.path.clone());
        let can_paste = self.file_clipboard.is_some();
        let mut action = None;
        // 이름은 한 줄로 보여주고 넘치면 "…"로 자른다. 가로 스크롤이 있으면 폭이 무한이라 자를 수 없으므로 세로만 스크롤한다.
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            if let Some(tree) = self.tree.as_mut() {
                action = tree.show(ui, selected.as_deref(), can_paste, &self.git_status);
            }
        });
        if let Some(action) = action {
            self.handle_tree_action(action);
        }
        self.show_rename_dialog(ui.ctx());
    }

    fn handle_tree_action(&mut self, action: TreeAction) {
        let result = match action {
            TreeAction::Open(path) => {
                self.open_file(&path);
                Ok(())
            }
            TreeAction::Rename(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.renaming_file = Some(FileRename { path, name, focus_given: false });
                Ok(())
            }
            TreeAction::OpenWithDefaultApp(path) => file_ops::open_with_default_app(&path),
            TreeAction::Reveal(path) => file_ops::reveal_in_explorer(&path),
            TreeAction::Cut(path) => {
                self.file_clipboard = Some(FileClipboard { path, cut: true });
                Ok(())
            }
            TreeAction::Copy(path) => {
                self.file_clipboard = Some(FileClipboard { path, cut: false });
                Ok(())
            }
            TreeAction::Paste(dir) => self.paste_into(&dir),
            TreeAction::Delete(path) => {
                self.confirm = Some(Confirm::Delete(path));
                Ok(())
            }
        };
        if let Err(e) = result {
            self.status = Some(e);
        }
    }

    fn paste_into(&mut self, dir: &Path) -> Result<(), String> {
        let Some(clipboard) = &self.file_clipboard else { return Ok(()) };
        if clipboard.cut {
            let source = clipboard.path.clone();
            let target = file_ops::move_into(&source, dir)?;
            // 잘라낸 항목은 한 번만 붙여넣을 수 있다.
            self.file_clipboard = None;
            self.update_open_paths(&source, &target);
        } else {
            file_ops::copy_into(&clipboard.path, dir)?;
        }
        self.refresh_tree();
        Ok(())
    }

    /// 확인 창에서 "삭제"를 눌렀을 때 실제로 휴지통으로 옮긴다.
    pub(super) fn delete_to_recycle_bin(&mut self, path: &Path) -> Result<(), String> {
        file_ops::move_to_recycle_bin(path)?;
        if self.file_clipboard.as_ref().is_some_and(|c| c.path.starts_with(path)) {
            self.file_clipboard = None;
        }
        self.refresh_tree();
        Ok(())
    }

    fn show_rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(rename) = self.renaming_file.as_mut() else { return };
        let mut confirmed = false;
        let mut cancelled = false;
        let modal = egui::Modal::new(egui::Id::new("rename_file")).show(ctx, |ui| {
            ui.label("새 이름");
            let response = ui.add(egui::TextEdit::singleline(&mut rename.name).desired_width(320.0));
            if !rename.focus_given {
                response.request_focus();
                rename.focus_given = true;
            }
            confirmed = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                confirmed |= ui.button("확인").clicked();
                cancelled = ui.button("취소").clicked();
            });
        });
        if confirmed {
            let path = rename.path.clone();
            match file_ops::rename(&path, &rename.name) {
                Ok(target) => {
                    self.renaming_file = None;
                    self.update_open_paths(&path, &target);
                    self.refresh_tree();
                }
                Err(e) => self.status = Some(e),
            }
        } else if cancelled || modal.should_close() {
            self.renaming_file = None;
        }
    }

    /// 이름이 바뀌거나 옮겨진 파일(폴더면 그 안의 파일)을 열어 둔 탭이 새 경로를 따라가게 한다.
    fn update_open_paths(&mut self, old: &Path, new: &Path) {
        for document in self.tabs.iter_mut().filter_map(|tab| tab.document_mut()) {
            if let Ok(rest) = document.path.strip_prefix(old) {
                document.path = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
            }
        }
    }

    /// 트리를 다시 읽는다. 펼쳐 둔 폴더는 egui가 id(경로)별로 기억하므로 그대로 펼쳐진다. 탭은 건드리지 않는다.
    pub(super) fn refresh_tree(&mut self) {
        if let Some(root) = self.current_folder().map(Path::to_path_buf) {
            self.tree = Some(crate::tree::Node::root(&root));
        }
        self.reload_git_status();
    }

    pub(super) fn reload_git_status(&mut self) {
        self.git_status = self.current_folder().map(GitStatus::load).unwrap_or_default();
    }

    /// 지금 폴더의 .git을 감시하고, git 작업이 있었으면 탐색기 색을 다시 읽고 Git 탭은 다음에 보일 때 다시 읽게 한다.
    pub(super) fn watch_git(&mut self, ctx: &egui::Context) {
        let folder = self.current_folder().map(Path::to_path_buf);
        if folder != self.watched_folder {
            self.git_watcher = folder.as_deref().and_then(|folder| GitWatcher::start(folder, ctx));
            self.watched_folder = folder;
        }
        if self.git_watcher.as_ref().is_some_and(|watcher| watcher.take_change(ctx)) {
            self.reload_git_status();
            self.mark_git_log_stale();
        }
    }

    /// 아이콘 바 Git 버튼의 우클릭 "동기화". 감시로 못 잡는 변경(다른 프로그램의 파일 수정, git init 등)을 반영한다.
    pub(super) fn sync_git(&mut self) {
        // 다음 프레임에 .git 감시를 다시 시작한다.
        self.watched_folder = None;
        self.reload_git_status();
        self.mark_git_log_stale();
    }
}

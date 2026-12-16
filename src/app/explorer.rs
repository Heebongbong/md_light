//! 사이드 패널의 탐색기: 폴더 트리와 우클릭 메뉴(이름 변경·잘라내기·복사·붙여넣기·삭제 등).
//! 사이드 패널에 포커스가 있으면 키보드로도 다룬다(↑↓←→ 이동, Enter 열기, F2, Delete, Ctrl+C/X/V/Z).

use std::path::{Path, PathBuf};

use eframe::egui;

use super::ViewerApp;
use super::confirm::Confirm;
use super::editor::help_icon;
use super::focus::{FocusArea, OpenKey, list_navigation, pressed_open_key, set_collapsing_open, side_list_has_keyboard};
use crate::file_ops;
use crate::git_status::GitStatus;
use crate::git_watch::GitWatcher;
use crate::tree::{ShowOptions, TreeAction, TreeRow};

const KEYBOARD_HELP: &str = "사이드 패널에 포커스가 있을 때 (Alt+2)\n\
↑↓  이동    ←→  접기·펼치기\n\
Enter  열고 편집 영역으로 이동    Space  열기\n\
F2  이름 변경    Delete  삭제\n\
Ctrl+C/X/V  복사·잘라내기·붙여넣기    Ctrl+Z  되돌리기";

/// 잘라내기·복사로 기억해 둔 항목. 붙여넣기는 프로그램 안에서만 되며 Windows 탐색기로는 붙여넣을 수 없다.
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

#[derive(Default)]
pub struct ExplorerState {
    /// 선택한 항목. 파일을 열거나 탭을 바꾸면 그 파일로 따라간다.
    selection: Option<PathBuf>,
    /// 키보드로 선택을 옮겼으니 다음에 그릴 때 선택 항목이 보이게 스크롤한다.
    scroll_to_selection: bool,
    /// 선택이 마지막으로 따라간 활성 탭의 파일. 탭이 바뀐 것을 알아내는 데 쓴다.
    followed_document: Option<PathBuf>,
    /// 되돌리기(Ctrl+Z)용 파일 작업 기록. 마지막 작업이 끝에 있다.
    undo: Vec<FileUndo>,
}

/// 되돌릴 수 있는 파일 작업.
enum FileUndo {
    /// 이름 변경이나 잘라내기·붙여넣기로 from에서 to로 옮겼다.
    Moved { from: PathBuf, to: PathBuf },
    /// 복사·붙여넣기로 만든 항목.
    Copied(PathBuf),
    /// 휴지통으로 보냈다. 되살리기는 지원하지 않고 안내만 한다.
    Deleted,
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
            help_icon(ui).on_hover_text(KEYBOARD_HELP);
        });
        ui.separator();

        // 탭을 바꾸거나 검색 결과로 파일을 열면 선택도 그 파일로 따라간다.
        let active_document = self.active_tab_ref().and_then(|tab| tab.document()).map(|d| d.path.clone());
        if active_document != self.explorer.followed_document {
            if active_document.is_some() {
                self.explorer.selection = active_document.clone();
                self.explorer.scroll_to_selection = true;
            }
            self.explorer.followed_document = active_document;
        }

        let options = ShowOptions {
            selected: self.explorer.selection.as_deref(),
            can_paste: self.file_clipboard.is_some(),
            git: &self.git_status,
            scroll_to_selected: self.explorer.scroll_to_selection,
        };
        let mut output = None;
        // 이름은 한 줄로 보여주고 넘치면 "…"로 자른다. 가로 스크롤이 있으면 폭이 무한이라 자를 수 없으므로 세로만 스크롤한다.
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            if let Some(tree) = self.tree.as_mut() {
                output = Some(tree.show(ui, &options));
            }
        });
        self.explorer.scroll_to_selection = false;
        if let Some(output) = output {
            if let Some(action) = output.action {
                self.handle_tree_action(action, ui.ctx());
            }
            self.handle_explorer_keys(ui.ctx(), &output.rows);
        }
        self.show_rename_dialog(ui.ctx());
    }

    fn handle_tree_action(&mut self, action: TreeAction, ctx: &egui::Context) {
        let result = match action {
            TreeAction::Select(path) => {
                self.explorer.selection = Some(path);
                Ok(())
            }
            TreeAction::Open(path) => {
                self.open_file(&path);
                self.explorer.selection = Some(path);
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
                self.remember_for_paste(path, true, ctx);
                Ok(())
            }
            TreeAction::Copy(path) => {
                self.remember_for_paste(path, false, ctx);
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

    fn remember_for_paste(&mut self, path: PathBuf, cut: bool, ctx: &egui::Context) {
        // egui는 Windows 클립보드에 글자가 없으면 Ctrl+V를 알려주지 않으므로, 경로를 글자로도 넣어 둔다.
        ctx.copy_text(path.display().to_string());
        self.file_clipboard = Some(FileClipboard { path, cut });
    }

    /// 사이드 패널에 포커스가 있을 때의 탐색기 키보드 조작. rows는 이번 프레임에 그린 행들이다(첫 행이 루트).
    fn handle_explorer_keys(&mut self, ctx: &egui::Context, rows: &[TreeRow]) {
        if !side_list_has_keyboard(self, ctx) || self.renaming_file.is_some() || rows.is_empty() {
            return;
        }
        let pressed = |key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        let current = self.explorer.selection.as_ref().and_then(|path| rows.iter().position(|row| &row.path == path));
        let last = rows.len() - 1;
        let mut select = list_navigation(ctx, current, rows.len());
        let mut action = None;
        let mut focus_editor = false;
        if let Some(index) = current {
            let row = &rows[index];
            // →: 접힌 폴더는 펼치고, 펼친 폴더는 첫 항목으로 간다.
            if pressed(egui::Key::ArrowRight)
                && let Some(folder) = &row.folder
            {
                if folder.open {
                    select = Some((index + 1).min(last));
                } else {
                    set_collapsing_open(ctx, folder.state_id, true);
                }
            }
            // ←: 펼친 폴더는 접고, 아니면 부모 폴더로 간다.
            if pressed(egui::Key::ArrowLeft) {
                match &row.folder {
                    Some(folder) if folder.open => set_collapsing_open(ctx, folder.state_id, false),
                    _ => {
                        if let Some(parent) = rows[..index].iter().rposition(|r| r.depth + 1 == row.depth) {
                            select = Some(parent);
                        }
                    }
                }
            }
            // 파일은 열고(Enter면 편집 영역으로 이동), 폴더는 접고 편다.
            if let Some(key) = pressed_open_key(ctx) {
                match &row.folder {
                    Some(folder) => set_collapsing_open(ctx, folder.state_id, !folder.open),
                    None => {
                        action = Some(TreeAction::Open(row.path.clone()));
                        focus_editor = key == OpenKey::Enter;
                    }
                }
            }
            // 루트 폴더는 이름 변경·삭제·복사·잘라내기를 할 수 없다.
            if row.depth > 0 {
                if pressed(egui::Key::F2) {
                    action = Some(TreeAction::Rename(row.path.clone()));
                }
                if pressed(egui::Key::Delete) {
                    action = Some(TreeAction::Delete(row.path.clone()));
                }
                // egui는 Ctrl+C/X를 키가 아니라 Copy/Cut 이벤트로 넘겨준다.
                if take_event(ctx, |e| matches!(e, egui::Event::Copy)) {
                    action = Some(TreeAction::Copy(row.path.clone()));
                }
                if take_event(ctx, |e| matches!(e, egui::Event::Cut)) {
                    action = Some(TreeAction::Cut(row.path.clone()));
                }
            }
        }
        if take_event(ctx, |e| matches!(e, egui::Event::Paste(_))) {
            // 폴더를 골랐으면 그 안에, 파일이면 그 파일이 있는 폴더에, 선택이 없으면 루트에 넣는다.
            let row = &rows[current.unwrap_or(0)];
            let dir = match (&row.folder, row.path.parent()) {
                (None, Some(parent)) => parent.to_path_buf(),
                _ => row.path.clone(),
            };
            action = Some(TreeAction::Paste(dir));
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
            self.undo_file_operation();
        }
        if let Some(index) = select {
            self.explorer.selection = Some(rows[index].path.clone());
            self.explorer.scroll_to_selection = true;
            ctx.request_repaint();
        }
        if let Some(action) = action {
            self.handle_tree_action(action, ctx);
        }
        // 파일을 연 뒤에 옮겨야 새 탭의 편집기에 포커스가 간다.
        if focus_editor {
            self.move_focus_to(FocusArea::Editor, ctx);
        }
    }

    /// 마지막 파일 작업을 되돌린다.
    fn undo_file_operation(&mut self) {
        let Some(operation) = self.explorer.undo.pop() else {
            self.status = Some("되돌릴 파일 작업이 없습니다".to_owned());
            return;
        };
        let result = match operation {
            FileUndo::Moved { from, to } => file_ops::move_to(&to, &from).map(|()| {
                self.update_open_paths(&to, &from);
                self.explorer.selection = Some(from);
            }),
            FileUndo::Copied(path) => file_ops::move_to_recycle_bin(&path),
            FileUndo::Deleted => Err("삭제한 항목은 Windows 휴지통에서 복원하세요".to_owned()),
        };
        match result {
            Ok(()) => self.refresh_tree(),
            Err(e) => self.status = Some(e),
        }
    }

    fn paste_into(&mut self, dir: &Path) -> Result<(), String> {
        let Some(clipboard) = &self.file_clipboard else { return Ok(()) };
        if clipboard.cut {
            let source = clipboard.path.clone();
            let target = file_ops::move_into(&source, dir)?;
            // 잘라낸 항목은 한 번만 붙여넣을 수 있다.
            self.file_clipboard = None;
            if target != source {
                self.update_open_paths(&source, &target);
                self.explorer.undo.push(FileUndo::Moved { from: source, to: target.clone() });
            }
            self.explorer.selection = Some(target);
        } else {
            let target = file_ops::copy_into(&clipboard.path, dir)?;
            self.explorer.undo.push(FileUndo::Copied(target.clone()));
            self.explorer.selection = Some(target);
        }
        self.refresh_tree();
        Ok(())
    }

    /// 확인 창에서 "삭제"를 눌렀을 때 실제로 휴지통으로 옮긴다.
    pub(super) fn delete_to_recycle_bin(&mut self, path: &Path) -> Result<(), String> {
        file_ops::move_to_recycle_bin(path)?;
        self.explorer.undo.push(FileUndo::Deleted);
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
                    if target != path {
                        self.explorer.undo.push(FileUndo::Moved { from: path, to: target.clone() });
                    }
                    self.explorer.selection = Some(target);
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

/// 이번 프레임 입력에서 조건에 맞는 이벤트를 빼내고, 있었는지 반환한다.
fn take_event(ctx: &egui::Context, matches: impl Fn(&egui::Event) -> bool) -> bool {
    ctx.input_mut(|input| {
        let before = input.events.len();
        input.events.retain(|event| !matches(event));
        input.events.len() != before
    })
}

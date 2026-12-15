//! 다른 폴더(프로젝트)로 바꿀 때의 탭 처리.
//!
//! - 고정하지 않은 탭은 닫는다. 저장하지 않은 파일은 묻고, 고정하지 않은 터미널이 있으면 종료된다고 먼저 확인한다.
//! - 떠나는 폴더에서 열어 둔 파일 탭은 설정에 기억했다가, 그 폴더를 다시 열면 같은 순서로 다시 연다.
//! - 고정한 탭은 건드리지 않는다(저장하지 않은 고정 파일도 묻지 않고 그대로 둔다).

use std::path::{Path, PathBuf};

use eframe::egui;

use super::ViewerApp;
use super::confirm::{AfterClose, Confirm};
use super::editor::TabKind;
use crate::config::FolderTabs;
use crate::tree::Node;

impl ViewerApp {
    /// 프로젝트 목록이나 "폴더 열기"로 다른 폴더를 열 때 쓴다. 같은 폴더면 아무것도 하지 않는다.
    pub(super) fn switch_folder(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.current_folder() == Some(path.as_path()) {
            return;
        }
        let terminals = self.unpinned_tab_ids(|kind| matches!(kind, TabKind::Terminal { .. })).len();
        if terminals > 0 {
            self.confirm = Some(Confirm::SwitchFolder { path, terminals });
        } else {
            self.leave_folder(path, ctx);
        }
    }

    /// 지금 폴더의 탭을 기억하고 고정하지 않은 탭을 닫은 뒤, 다 닫히면 새 폴더를 연다.
    pub(super) fn leave_folder(&mut self, path: PathBuf, ctx: &egui::Context) {
        self.remember_tabs(false);
        let ids = self.unpinned_tab_ids(|_| true);
        self.close_tabs_in_order(ids, AfterClose::OpenFolder(path), ctx);
    }

    /// 폴더를 열고, 그 폴더에서 예전에 열어 둔 파일 탭을 다시 연다. 이미 열린 파일(고정 탭)은 건너뛴다.
    pub(super) fn open_folder_with_tabs(&mut self, path: &Path) {
        self.tree = Some(Node::root(path));
        self.reload_git_status();
        let Some(remembered) = self.config.folder_tabs.get(path).cloned() else { return };
        for file in remembered.files.iter().filter(|file| file.is_file()) {
            self.open_file(file);
            if let Some(label) = remembered.labels.get(file)
                && let Some(tab) = self.active_tab_mut().filter(|tab| tab.document().is_some_and(|d| &d.path == file))
            {
                tab.label = Some(label.clone());
            }
        }
        // 떠날 때 보던 탭을 다시 보여준다. 고정 탭이었어도 같은 경로로 찾는다.
        let active = remembered.active.and_then(|active| {
            self.tabs.iter().find(|tab| tab.document().is_some_and(|d| d.path == active)).map(|tab| tab.id)
        });
        if active.is_some() {
            self.active_tab = active;
        }
    }

    /// 지금 폴더에서 열어 둔 파일 탭을 설정에 기록한다. 폴더를 떠날 때는 고정 탭을 빼고,
    /// 프로그램을 끌 때는 고정이 풀리므로 고정 탭까지 넣는다.
    pub(super) fn remember_tabs(&mut self, include_pinned: bool) {
        let Some(folder) = self.current_folder().map(Path::to_path_buf) else { return };
        let remembered: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| include_pinned || !tab.pinned)
            .filter_map(|tab| tab.document().map(|document| (document.path.clone(), tab.label.clone())))
            .collect();
        let labels = remembered.iter().filter_map(|(path, label)| Some((path.clone(), label.clone()?))).collect();
        let files = remembered.into_iter().map(|(path, _)| path).collect();
        let active = self.active_tab_ref().and_then(|tab| tab.document()).map(|document| document.path.clone());
        self.config.folder_tabs.insert(folder, FolderTabs { files, active, labels });
        self.save_config();
    }

    pub(super) fn current_folder(&self) -> Option<&Path> {
        self.tree.as_ref().map(|tree| tree.path())
    }

    fn unpinned_tab_ids(&self, kind_matches: impl Fn(&TabKind) -> bool) -> Vec<u64> {
        self.tabs.iter().filter(|tab| !tab.pinned && kind_matches(&tab.kind)).map(|tab| tab.id).collect()
    }
}

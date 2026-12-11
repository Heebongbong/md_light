//! 좌측 파일 탐색기 트리. 폴더는 펼칠 때 처음 한 번만 읽는다(지연 로딩).

use std::fs;
use std::path::{Path, PathBuf};

use eframe::egui;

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

    /// 트리를 그리고, 사용자가 클릭한 파일 경로를 반환한다.
    pub fn show(&mut self, ui: &mut egui::Ui, selected: Option<&Path>) -> Option<PathBuf> {
        let mut clicked = None;
        self.show_inner(ui, selected, &mut clicked);
        clicked
    }

    fn show_inner(&mut self, ui: &mut egui::Ui, selected: Option<&Path>, clicked: &mut Option<PathBuf>) {
        if self.is_dir {
            egui::CollapsingHeader::new(format!("📁 {}", self.name))
                .id_salt(&self.path)
                .show(ui, |ui| {
                    let path = &self.path;
                    let children = self.children.get_or_insert_with(|| read_children(path));
                    for child in children {
                        child.show_inner(ui, selected, clicked);
                    }
                });
        } else {
            let is_selected = selected == Some(self.path.as_path());
            if ui.selectable_label(is_selected, &self.name).clicked() {
                *clicked = Some(self.path.clone());
            }
        }
    }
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

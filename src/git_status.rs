//! 탐색기에서 파일 이름에 색을 넣기 위한 git 상태. `git status`를 실행해 읽는다.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use eframe::egui::Color32;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 순서가 우선순위다. 폴더 안에 여러 상태가 섞여 있으면 큰 쪽 색으로 칠한다.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileStatus {
    Ignored,
    /// 새로 만들었지만 git add 하지 않은 파일.
    Untracked,
    /// git add로 새로 추가한 파일.
    Added,
    Modified,
}

impl FileStatus {
    /// 이름 오른쪽에 붙이는 글자. 폴더는 안에 바뀐 파일이 있다는 점만 표시한다.
    pub fn badge(self, is_dir: bool) -> Option<&'static str> {
        match self {
            FileStatus::Ignored => None,
            _ if is_dir => Some("•"),
            FileStatus::Untracked => Some("U"),
            FileStatus::Added => Some("A"),
            FileStatus::Modified => Some("M"),
        }
    }

    pub fn color(self, dark_mode: bool) -> Color32 {
        match (self, dark_mode) {
            (FileStatus::Ignored, true) => Color32::from_rgb(120, 120, 120),
            (FileStatus::Ignored, false) => Color32::from_rgb(150, 150, 150),
            (FileStatus::Untracked, true) => Color32::from_rgb(115, 201, 145),
            (FileStatus::Untracked, false) => Color32::from_rgb(40, 140, 70),
            (FileStatus::Added, true) => Color32::from_rgb(100, 170, 255),
            (FileStatus::Added, false) => Color32::from_rgb(30, 100, 210),
            (FileStatus::Modified, true) => Color32::from_rgb(226, 192, 110),
            (FileStatus::Modified, false) => Color32::from_rgb(170, 110, 0),
        }
    }
}

#[derive(Default)]
pub struct GitStatus {
    /// git이 알려준 파일·폴더의 상태.
    entries: HashMap<PathBuf, FileStatus>,
    /// 안에 바뀐 파일이 있는 폴더. 무시된 항목은 넣지 않는다.
    changed_dirs: HashMap<PathBuf, FileStatus>,
}

impl GitStatus {
    /// root가 git 저장소 안이 아니거나 git이 없으면 빈 상태를 반환한다.
    pub fn load(root: &Path) -> Self {
        let mut status = GitStatus::default();
        // git이 주는 경로는 저장소 최상위 기준이므로, root가 최상위에서 어디인지(예: "docs/")를 먼저 구한다.
        let Some(prefix) = run_git(root, &["rev-parse", "--show-prefix"]) else { return status };
        let prefix = prefix.trim_end();
        let Some(output) = run_git(root, &["status", "--porcelain", "-z", "--ignored"]) else { return status };

        // 각 항목은 "XY 경로\0" 이고, 이름 변경(R)·복사(C)는 뒤에 원래 경로가 한 번 더 온다.
        let mut fields = output.split('\0');
        while let Some(field) = fields.next() {
            if field.len() < 4 {
                continue;
            }
            let (code, path) = field.split_at(3);
            let (index, worktree) = (code.as_bytes()[0], code.as_bytes()[1]);
            if matches!(index, b'R' | b'C') {
                fields.next();
            }
            let file_status = match (index, worktree) {
                (b'!', _) => FileStatus::Ignored,
                (b'?', _) => FileStatus::Untracked,
                (b'A' | b'R' | b'C', _) => FileStatus::Added,
                (b'M', _) | (_, b'M') => FileStatus::Modified,
                // 지운 파일은 트리에 없으니 건너뛴다.
                _ => continue,
            };
            // 연 폴더 밖의 항목은 건너뛴다.
            let Some(relative) = path.strip_prefix(prefix) else { continue };
            let relative = relative.trim_end_matches('/');
            if relative.is_empty() {
                continue;
            }
            let full = relative.split('/').fold(root.to_path_buf(), |path, part| path.join(part));
            status.entries.insert(full.clone(), file_status);
            if file_status != FileStatus::Ignored {
                for dir in full.ancestors().skip(1).take_while(|dir| dir.starts_with(root)) {
                    let current = status.changed_dirs.entry(dir.to_path_buf()).or_insert(file_status);
                    *current = (*current).max(file_status);
                }
            }
        }
        status
    }

    pub fn get(&self, path: &Path) -> Option<FileStatus> {
        if let Some(status) = self.entries.get(path).or_else(|| self.changed_dirs.get(path)) {
            return Some(*status);
        }
        // 새 폴더나 무시된 폴더는 git이 폴더만 알려주므로, 그 안의 항목은 폴더 상태를 따른다.
        path.ancestors().skip(1).find_map(|dir| match self.entries.get(dir) {
            Some(status @ (FileStatus::Ignored | FileStatus::Untracked)) => Some(*status),
            _ => None,
        })
    }
}

/// git 명령을 콘솔 창 없이 실행해 표준 출력을 반환한다. 실패하면 None.
pub fn run_git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        // --no-optional-locks: git status가 .git/index를 고쳐 쓰지 않게 한다. 안 그러면 .git 감시가 그걸 변경으로 알고 다시 status를 부르는 일이 반복된다.
        .args(["--no-optional-locks", "-c", "core.quotepath=false"])
        .args(args)
        .current_dir(dir)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

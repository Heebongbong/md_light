//! Git 탭에 보여줄 커밋 목록과 그래프 배치. `git log`를 한 번 실행해 읽는다(자동 갱신 없음).

use std::path::Path;

use crate::git_status::run_git;

/// 한 번에 읽는 최대 커밋 수. 큰 저장소에서도 열고 그리는 데 오래 걸리지 않게 제한한다.
const MAX_COMMITS: usize = 2000;

pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    /// "HEAD -> main", "origin/main", "tag: v1" 같은 이름표.
    pub refs: Vec<String>,
    pub subject: String,
}

/// 그래프 한 줄. 줄을 위쪽 절반(윗줄에서 커밋 점까지)과 아래쪽 절반(커밋 점에서 아랫줄까지)으로 나눠 선을 긋는다.
pub struct GraphRow {
    /// 커밋 점이 놓이는 칸.
    pub column: usize,
    pub lines: Vec<GraphLine>,
}

/// from 칸에서 to 칸으로 잇는 선. 색은 선이 속한 칸(위쪽은 from, 아래쪽은 to)으로 정한다.
pub struct GraphLine {
    pub top_half: bool,
    pub from: usize,
    pub to: usize,
}

pub struct GitLog {
    pub commits: Vec<Commit>,
    pub rows: Vec<GraphRow>,
    /// 그래프가 차지하는 최대 칸 수.
    pub width: usize,
}

pub struct CommitDetail {
    pub hash: String,
    pub message: String,
    /// (상태 글자, 경로). 상태는 A·M·D·R 등.
    pub files: Vec<(String, String)>,
}

impl GitLog {
    pub fn load(root: &Path) -> Result<Self, String> {
        let max = format!("-n{MAX_COMMITS}");
        // 칸은 \x1f, 커밋은 \x1e로 나눈다(git이 %x1f 등을 그 문자로 바꿔 준다). 제목·이름에 들어갈 일이 없는 문자다.
        let args = [
            "log",
            "--branches",
            "--remotes",
            "--tags",
            "HEAD",
            "--topo-order",
            "--date=format:%Y-%m-%d %H:%M",
            "--format=%H%x1f%P%x1f%an%x1f%ad%x1f%D%x1f%s%x1e",
            &max,
        ];
        let output = run_git(root, &args)
            .ok_or_else(|| "git 저장소가 아니거나 커밋이 없습니다".to_owned())?;
        let commits: Vec<Commit> = output.split('\x1e').filter_map(parse_commit).collect();
        let (rows, width) = layout_graph(&commits);
        Ok(GitLog { commits, rows, width })
    }
}

impl CommitDetail {
    pub fn load(root: &Path, hash: &str) -> Self {
        let message = run_git(root, &["show", "-s", "--format=%B", hash]).unwrap_or_default();
        // 병합 커밋은 첫 번째 부모와 비교한 변경 파일을 보여준다.
        let files = run_git(root, &["show", "--format=", "--name-status", "--diff-merges=first-parent", hash])
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let status = fields.next()?.chars().next()?.to_string();
                // 이름 변경(R)·복사(C)는 "R100\t옛 경로\t새 경로"이므로 마지막 경로를 쓴다.
                let path = fields.last()?.to_owned();
                Some((status, path))
            })
            .collect();
        CommitDetail { hash: hash.to_owned(), message: message.trim_end().to_owned(), files }
    }
}

fn parse_commit(record: &str) -> Option<Commit> {
    let mut fields = record.trim_start_matches('\n').split('\x1f');
    let hash = fields.next()?.to_owned();
    if hash.is_empty() {
        return None;
    }
    let parents = fields.next()?.split_whitespace().map(str::to_owned).collect();
    let author = fields.next()?.to_owned();
    let date = fields.next()?.to_owned();
    let refs = fields.next()?.split(", ").filter(|r| !r.is_empty()).map(str::to_owned).collect();
    let subject = fields.next()?.to_owned();
    Some(Commit { hash, parents, author, date, refs, subject })
}

/// 커밋마다 칸을 정하고 선을 배치한다. lanes[칸]은 그 칸을 따라 내려가며 기다리는 커밋이다.
fn layout_graph(commits: &[Commit]) -> (Vec<GraphRow>, usize) {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    let mut width = 0;
    for commit in commits {
        let hash = commit.hash.as_str();
        let column = lanes.iter().position(|lane| *lane == Some(hash)).unwrap_or_else(|| free_lane(&mut lanes));
        let mut lines = Vec::new();

        // 위쪽 절반: 이 커밋을 기다리던 칸은 모두 커밋 점으로 모이고, 나머지는 곧게 지나간다.
        for (index, lane) in lanes.iter().enumerate() {
            match lane {
                Some(waiting) if *waiting == hash => lines.push(GraphLine { top_half: true, from: index, to: column }),
                Some(_) => lines.push(GraphLine { top_half: true, from: index, to: index }),
                None => {}
            }
        }
        for lane in lanes.iter_mut().filter(|lane| **lane == Some(hash)) {
            *lane = None;
        }

        // 아래쪽 절반: 지나가는 칸은 그대로 내려가고, 커밋 점에서 부모 칸으로 선이 갈라진다.
        for (index, lane) in lanes.iter().enumerate() {
            if lane.is_some() {
                lines.push(GraphLine { top_half: false, from: index, to: index });
            }
        }
        for (order, parent) in commit.parents.iter().enumerate() {
            let parent = parent.as_str();
            // 부모를 이미 다른 칸이 기다리고 있으면 그 칸으로 합친다.
            let target = match lanes.iter().position(|lane| *lane == Some(parent)) {
                Some(existing) => existing,
                None => {
                    let target = if order == 0 { column } else { free_lane(&mut lanes) };
                    lanes[target] = Some(parent);
                    target
                }
            };
            lines.push(GraphLine { top_half: false, from: column, to: target });
        }

        width = width.max(lanes.len()).max(column + 1);
        while lanes.last() == Some(&None) {
            lanes.pop();
        }
        rows.push(GraphRow { column, lines });
    }
    (rows, width)
}

/// 비어 있는 칸을 찾고, 없으면 오른쪽에 새로 만든다.
fn free_lane(lanes: &mut Vec<Option<&str>>) -> usize {
    lanes.iter().position(Option::is_none).unwrap_or_else(|| {
        lanes.push(None);
        lanes.len() - 1
    })
}

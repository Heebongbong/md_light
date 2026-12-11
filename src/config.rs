//! 설정과 프로젝트 목록. %APPDATA%\md_light\config.json에 저장한다.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub dark_mode: bool,
    /// "폴더 열기" 대화상자가 처음 보여줄 폴더.
    pub default_folder: Option<PathBuf>,
    pub projects: Vec<Project>,
    /// md가 아닌 파일을 여는 텍스트 편집기.
    pub text_editor: TextLayout,
    /// md 파일의 원문 편집 화면.
    pub markdown_editor: TextLayout,
    /// md 파일의 보기 화면.
    pub markdown_viewer: TextLayout,
    /// 모든 터미널에 넣을 환경변수. 프로젝트별 환경변수가 이 뒤에 적용된다.
    pub env_vars: Vec<EnvVar>,
    /// 폴더별로 마지막에 열어 둔 파일 탭. 그 폴더를 다시 열면 복원한다.
    pub folder_tabs: BTreeMap<PathBuf, FolderTabs>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            dark_mode: false,
            default_folder: None,
            projects: Vec::new(),
            text_editor: TextLayout::EDITOR,
            markdown_editor: TextLayout::EDITOR,
            markdown_viewer: TextLayout::VIEWER,
            env_vars: Vec::new(),
            folder_tabs: BTreeMap::new(),
        }
    }
}

/// 글자 크기·줄 간격·자간.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLayout {
    pub font_size: f32,
    /// 줄 높이를 글자 크기의 몇 배로 할지.
    pub line_spacing: f32,
    /// 글자 사이에 더 띄울 간격(pt). 음수면 좁아진다.
    pub letter_spacing: f32,
}

impl TextLayout {
    /// 설정 슬라이더와 Ctrl+휠로 고를 수 있는 글자 크기 범위.
    pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<f32> = 10.0..=28.0;

    pub const EDITOR: Self = TextLayout { font_size: 14.0, line_spacing: 1.5, letter_spacing: 0.0 };
    pub const VIEWER: Self = TextLayout { font_size: 15.0, line_spacing: 1.7, letter_spacing: 0.0 };

    pub fn line_height(&self) -> f32 {
        self.font_size * self.line_spacing
    }
}

impl Default for TextLayout {
    fn default() -> Self {
        TextLayout::EDITOR
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    /// 이 폴더를 열어 둔 상태에서 여는 터미널에만 넣을 환경변수.
    #[serde(default)]
    pub env_vars: Vec<EnvVar>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderTabs {
    /// 탭 순서대로의 파일 경로.
    pub files: Vec<PathBuf>,
    /// 떠날 때 보고 있던 파일.
    pub active: Option<PathBuf>,
    /// 탭에 붙인 이름(파일 경로 → 이름). 실제 파일 이름과는 별개다.
    pub labels: BTreeMap<PathBuf, String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    /// %PATH% 처럼 다른 환경변수를 넣으면 터미널을 열 때 그 값으로 바뀐다.
    pub value: String,
}

impl Config {
    /// 파일이 없거나 읽을 수 없으면 기본값을 쓴다.
    pub fn load() -> Self {
        config_path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path().ok_or("APPDATA 경로를 찾을 수 없습니다")?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("md_light").join("config.json"))
}

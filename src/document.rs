//! 우측 편집기에 열린 파일 하나.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// 이보다 큰 파일은 열지 않는다(TextEdit가 느려지고 메모리를 많이 쓴다).
const MAX_FILE_SIZE: u64 = 10 * 1024 * 1024;

pub struct Document {
    pub path: PathBuf,
    pub text: String,
    pub is_markdown: bool,
    /// UTF-8이 아니어서 손실 변환한 파일은 저장하면 내용이 깨지므로 읽기 전용으로 연다.
    pub read_only: bool,
    pub dirty: bool,
}

pub enum OpenError {
    TooLarge,
    Binary,
    Io(io::Error),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::TooLarge => write!(f, "파일이 너무 큽니다 (10MB 초과)"),
            OpenError::Binary => write!(f, "바이너리 파일은 열 수 없습니다"),
            OpenError::Io(e) => write!(f, "파일을 열 수 없습니다: {e}"),
        }
    }
}

impl Document {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let size = fs::metadata(path).map_err(OpenError::Io)?.len();
        if size > MAX_FILE_SIZE {
            return Err(OpenError::TooLarge);
        }
        let bytes = fs::read(path).map_err(OpenError::Io)?;
        if bytes.iter().take(8000).any(|&b| b == 0) {
            return Err(OpenError::Binary);
        }
        let (text, read_only) = match String::from_utf8(bytes) {
            Ok(text) => (text, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        let is_markdown = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"));
        Ok(Document { path: path.to_path_buf(), text, is_markdown, read_only, dirty: false })
    }

    pub fn save(&mut self) -> io::Result<()> {
        fs::write(&self.path, &self.text)?;
        self.dirty = false;
        Ok(())
    }
}

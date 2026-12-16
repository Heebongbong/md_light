//! 탐색기의 파일 작업(우클릭 메뉴·단축키).

use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW,
};

/// 같은 폴더 안에서 이름만 바꾼다. 바뀐 경로를 반환한다.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let new_name = new_name.trim();
    if new_name.is_empty() || new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("사용할 수 없는 이름입니다".to_owned());
    }
    let target = path.with_file_name(new_name);
    // 대소문자만 바꾸는 경우는 Windows에서 같은 파일로 보이므로 존재 검사를 건너뛴다.
    if target.exists() && !only_case_differs(path, &target) {
        return Err("같은 이름이 이미 있습니다".to_owned());
    }
    fs::rename(path, &target).map_err(|e| format!("이름 변경 실패: {e}"))?;
    Ok(target)
}

/// 파일이나 폴더를 dir 안으로 복사한다. 같은 이름이 있으면 " - 복사본"을 붙인다.
pub fn copy_into(source: &Path, dir: &Path) -> Result<PathBuf, String> {
    check_not_into_itself(source, dir)?;
    let target = unique_target(source, dir);
    copy_recursively(source, &target).map_err(|e| format!("복사 실패: {e}"))?;
    Ok(target)
}

/// 파일이나 폴더를 dir 안으로 옮긴다. 이미 그 폴더에 있으면 그대로 둔다.
pub fn move_into(source: &Path, dir: &Path) -> Result<PathBuf, String> {
    if source.parent() == Some(dir) {
        return Ok(source.to_path_buf());
    }
    check_not_into_itself(source, dir)?;
    let target = unique_target(source, dir);
    move_to(source, &target)?;
    Ok(target)
}

/// source를 target 경로로 옮긴다(이름 변경 포함). target이 이미 있으면 실패한다. 되돌리기에서 쓴다.
pub fn move_to(source: &Path, target: &Path) -> Result<(), String> {
    if target.exists() && !only_case_differs(source, target) {
        return Err(format!("같은 이름이 이미 있습니다: {}", target.display()));
    }
    // 다른 드라이브로는 rename이 안 되므로 복사한 뒤 원본을 지운다.
    let moved = fs::rename(source, target).or_else(|_| {
        copy_recursively(source, target)?;
        if source.is_dir() { fs::remove_dir_all(source) } else { fs::remove_file(source) }
    });
    moved.map_err(|e| format!("이동 실패: {e}"))
}

/// 대소문자만 다른 경로는 Windows에서 같은 파일로 보인다.
fn only_case_differs(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// 휴지통으로 보낸다(영구 삭제하지 않는다).
pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    // 경로 목록은 NUL 두 개로 끝나야 한다.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: operation과 from은 호출이 끝날 때까지 살아 있다.
    let result = unsafe { SHFileOperationW(&mut operation) };
    if result == 0 && operation.fAnyOperationsAborted == 0 {
        Ok(())
    } else {
        Err(format!("삭제 실패 (코드 {result})"))
    }
}

/// Windows에 연결된 기본 프로그램으로 파일을 연다(예: .xlsx는 엑셀).
pub fn open_with_default_app(path: &Path) -> Result<(), String> {
    // explorer에 파일 경로를 넘기면 연결 프로그램으로 연다.
    Command::new("explorer")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("파일을 열 수 없습니다: {e}"))
}

/// Windows 탐색기를 열고 그 항목을 선택해 보여준다.
pub fn reveal_in_explorer(path: &Path) -> Result<(), String> {
    // explorer는 따옴표로 통째로 감싼 인자를 해석하지 못해서 raw_arg로 넘긴다.
    Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("탐색기를 열 수 없습니다: {e}"))
}

fn check_not_into_itself(source: &Path, dir: &Path) -> Result<(), String> {
    if dir.starts_with(source) {
        Err("폴더를 자기 안으로 옮기거나 복사할 수 없습니다".to_owned())
    } else {
        Ok(())
    }
}

/// dir 안에서 source와 같은 이름을 쓰되, 이미 있으면 "이름 - 복사본", "이름 - 복사본 (2)"… 로 바꾼다.
fn unique_target(source: &Path, dir: &Path) -> PathBuf {
    let name = source.file_name().unwrap_or_default();
    let target = dir.join(name);
    if !target.exists() {
        return target;
    }
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = match path.extension() {
        Some(ext) if source.is_file() => format!(".{}", ext.to_string_lossy()),
        _ => String::new(),
    };
    let stem = if extension.is_empty() { name.to_string_lossy() } else { stem };
    (1..)
        .map(|n| {
            let suffix = if n == 1 { " - 복사본".to_owned() } else { format!(" - 복사본 ({n})") };
            dir.join(format!("{stem}{suffix}{extension}"))
        })
        .find(|candidate| !candidate.exists())
        .expect("빈 이름은 언젠가 나온다")
}

fn copy_recursively(source: &Path, target: &Path) -> io::Result<()> {
    if source.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_recursively(&entry.path(), &target.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(source, target).map(|_| ())
    }
}

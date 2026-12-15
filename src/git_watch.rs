//! .git 폴더를 감시해 git 작업(add·commit·checkout 등)이 있었는지 알려준다.
//! Windows가 변경을 알려줄 때만 스레드가 깨어나므로, 기다리는 동안에는 자원을 거의 쓰지 않는다.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eframe::egui;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, ReadDirectoryChangesW,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

use crate::git_status::run_git;

/// 커밋 한 번에도 알림이 수십 개 오므로, 마지막 알림 뒤 이만큼 조용하면 한 번만 갱신한다.
const DEBOUNCE: Duration = Duration::from_millis(300);

pub struct GitWatcher {
    /// 마지막으로 관련 변경을 알린 시각. 아직 처리하지 않았으면 Some.
    last_change: Arc<Mutex<Option<Instant>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GitWatcher {
    /// folder가 git 저장소가 아니면 None.
    pub fn start(folder: &Path, ctx: &egui::Context) -> Option<Self> {
        // worktree·submodule에서는 .git이 파일이므로 실제 git 폴더 위치를 git에게 묻는다.
        let git_dir = PathBuf::from(run_git(folder, &["rev-parse", "--absolute-git-dir"])?.trim_end());
        let directory = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&git_dir)
            .ok()?;
        let last_change = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (last_change, stop, ctx) = (last_change.clone(), stop.clone(), ctx.clone());
            std::thread::spawn(move || watch(directory, &last_change, &stop, &ctx))
        };
        Some(GitWatcher { last_change, stop, thread: Some(thread) })
    }

    /// 변경이 있었고 잠잠해졌으면 true를 한 번 반환한다. 아직 알림이 이어지는 중이면 그때 다시 그리도록 예약한다.
    pub fn take_change(&self, ctx: &egui::Context) -> bool {
        let mut last_change = self.last_change.lock().unwrap();
        let Some(at) = *last_change else { return false };
        match DEBOUNCE.checked_sub(at.elapsed()) {
            Some(remaining) if !remaining.is_zero() => {
                ctx.request_repaint_after(remaining);
                false
            }
            _ => {
                *last_change = None;
                true
            }
        }
    }
}

impl Drop for GitWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // 스레드는 ReadDirectoryChangesW에서 멈춰 있으므로 그 대기를 취소해 깨운다.
            // 대기에 들어가기 직전이라 취소가 빗나갈 수 있으니 끝날 때까지 반복한다.
            while !thread.is_finished() {
                unsafe { CancelSynchronousIo(thread.as_raw_handle()) };
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = thread.join();
        }
    }
}

fn watch(directory: File, last_change: &Mutex<Option<Instant>>, stop: &AtomicBool, ctx: &egui::Context) {
    // FILE_NOTIFY_INFORMATION은 4바이트 정렬이 필요하다.
    let mut buffer = vec![0u32; 16 * 1024];
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
    while !stop.load(Ordering::Relaxed) {
        let mut bytes = 0;
        let ok = unsafe {
            ReadDirectoryChangesW(
                directory.as_raw_handle(),
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 4) as u32,
                1,
                filter,
                &mut bytes,
                std::ptr::null_mut(),
                None,
            )
        };
        if ok == 0 {
            // 취소됐거나 .git 폴더가 사라졌다.
            return;
        }
        // bytes가 0이면 알림이 버퍼를 넘친 것이므로 무엇이 바뀌었든 갱신한다.
        if bytes == 0 || changed_names(&buffer, bytes as usize).any(|name| is_relevant(&name)) {
            *last_change.lock().unwrap() = Some(Instant::now());
            ctx.request_repaint_after(DEBOUNCE);
        }
    }
}

/// 알림 버퍼에 담긴 파일 경로들(.git 폴더 기준, 구분자는 \).
fn changed_names(buffer: &[u32], bytes: usize) -> impl Iterator<Item = String> + '_ {
    let base = buffer.as_ptr().cast::<u8>();
    let mut offset = Some(0usize);
    std::iter::from_fn(move || {
        let current = offset.filter(|&o| o < bytes)?;
        let info = unsafe { &*base.add(current).cast::<FILE_NOTIFY_INFORMATION>() };
        let name_len = info.FileNameLength as usize / 2;
        let name = unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), name_len) };
        offset = (info.NextEntryOffset != 0).then(|| current + info.NextEntryOffset as usize);
        Some(String::from_utf16_lossy(name))
    })
}

/// 스테이징(index), 현재 브랜치(HEAD), 브랜치·태그(refs)가 바뀐 경우만 본다.
/// objects·logs 등은 위 파일과 함께 바뀌므로 무시한다. 잠금 파일(.lock)은 끝나면 진짜 이름으로 바뀌므로 무시한다.
fn is_relevant(name: &str) -> bool {
    if name.ends_with(".lock") {
        return false;
    }
    name == "index" || name == "HEAD" || name == "packed-refs" || name.starts_with("refs\\")
}

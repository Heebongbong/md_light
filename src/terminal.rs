//! Git Bash / PowerShell 셸 프로세스들. 화면의 탭과 같은 id로 관리한다.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use egui_term::{BackendSettings, PtyEvent, TerminalBackend};

use crate::config::EnvVar;

const GIT_BASH_PATH: &str = r"C:\Program Files\Git\bin\bash.exe";
const PWSH_PATH: &str = r"C:\Program Files\PowerShell\7\pwsh.exe";
/// 자식 프로세스(taskkill)를 띄울 때 콘솔 창이 깜빡이지 않게 한다.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy)]
pub enum Shell {
    GitBash,
    PowerShell,
}

impl Shell {
    pub const ALL: [Shell; 2] = [Shell::GitBash, Shell::PowerShell];

    pub fn label(self) -> &'static str {
        match self {
            Shell::GitBash => "Git Bash",
            Shell::PowerShell => "PowerShell",
        }
    }

    fn command(self) -> Result<(String, Vec<String>), String> {
        match self {
            Shell::GitBash if Path::new(GIT_BASH_PATH).exists() => {
                Ok((GIT_BASH_PATH.to_owned(), vec!["--login".to_owned(), "-i".to_owned()]))
            }
            Shell::GitBash => Err(format!("Git Bash를 찾을 수 없습니다: {GIT_BASH_PATH}")),
            // PowerShell 7이 있으면 쓰고, 없으면 윈도우 기본 PowerShell 5를 쓴다.
            Shell::PowerShell => {
                let program = if Path::new(PWSH_PATH).exists() { PWSH_PATH } else { "powershell.exe" };
                Ok((program.to_owned(), vec!["-NoLogo".to_owned()]))
            }
        }
    }
}

pub struct Terminals {
    backends: HashMap<u64, TerminalBackend>,
    // 수신 측은 앱이 살아 있는 동안 계속 들고 있어야 한다.
    // egui_term은 이벤트 전송에 실패하면 panic을 일으키기 때문이다.
    event_sender: Sender<(u64, PtyEvent)>,
    event_receiver: Receiver<(u64, PtyEvent)>,
}

impl Default for Terminals {
    fn default() -> Self {
        let (event_sender, event_receiver) = mpsc::channel();
        Terminals { backends: HashMap::new(), event_sender, event_receiver }
    }
}

impl Terminals {
    /// 셸을 띄운다. env_vars는 앞에서부터 차례로 적용되므로 뒤의 값이 앞의 같은 이름을 덮어쓴다.
    pub fn open(
        &mut self,
        id: u64,
        shell: Shell,
        working_directory: Option<&Path>,
        env_vars: &[EnvVar],
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let (program, args) = shell.command()?;
        let settings = BackendSettings {
            shell: program,
            args,
            working_directory: working_directory.map(PathBuf::from),
        };
        let backend = with_env_vars(env_vars, || {
            TerminalBackend::new(id, ctx.clone(), self.event_sender.clone(), settings)
        })
        .map_err(|e| format!("{} 실행 실패: {e}", shell.label()))?;
        self.backends.insert(id, backend);
        Ok(())
    }

    /// 셸 프로세스를 종료시킨다. backend는 셸이 끝났다는 이벤트를 받은 뒤 `poll_exited`에서 버린다.
    /// (TerminalBackend를 바로 drop하면 egui_term 내부 스레드가 빈 루프를 계속 돈다.)
    pub fn kill(&self, id: u64) {
        let Some(backend) = self.backends.get(&id) else { return };
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &backend.pty_id().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    pub fn kill_all(&self) {
        for &id in self.backends.keys() {
            self.kill(id);
        }
    }

    /// 셸이 종료된 터미널을 정리하고 그 id들을 반환한다.
    pub fn poll_exited(&mut self) -> Vec<u64> {
        let mut exited = Vec::new();
        while let Ok((id, event)) = self.event_receiver.try_recv() {
            if matches!(event, PtyEvent::Exit) {
                self.backends.remove(&id);
                exited.push(id);
            }
        }
        exited
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut TerminalBackend> {
        self.backends.get_mut(&id)
    }
}

/// 환경변수를 이 프로세스에 잠시 설정한 채로 spawn을 실행하고, 끝나면 원래 값으로 되돌린다.
///
/// egui_term은 셸에 환경변수를 넘기는 설정이 없어서, 자식 프로세스가 만들어지는 순간의
/// 부모 환경을 물려받는 점을 이용한다. 이름이 비었거나 쓸 수 없는 글자가 있는 항목은 건너뛴다.
fn with_env_vars<T>(env_vars: &[EnvVar], spawn: impl FnOnce() -> T) -> T {
    let valid = env_vars.iter().filter(|var| {
        let name = var.name.trim();
        !name.is_empty() && !name.contains(['=', '\0']) && !var.value.contains('\0')
    });
    let mut previous: Vec<(String, Option<OsString>)> = Vec::new();
    for var in valid {
        let name = var.name.trim().to_owned();
        let value = expand_env_vars(&var.value);
        previous.push((name.clone(), std::env::var_os(&name)));
        // SAFETY: Windows는 환경변수 읽기·쓰기를 OS가 직렬화하므로 다른 스레드와 겹쳐도 메모리 안전하다.
        // 이 프로그램에서 그 사이 프로세스를 띄우는 다른 스레드는 없다.
        unsafe { std::env::set_var(&name, value) };
    }
    let result = spawn();
    // 같은 이름이 여러 번 나왔을 수 있으므로 거꾸로 되돌려야 처음 값이 남는다.
    for (name, value) in previous.into_iter().rev() {
        // SAFETY: 위와 같다.
        unsafe {
            match value {
                Some(value) => std::env::set_var(&name, value),
                None => std::env::remove_var(&name),
            }
        }
    }
    result
}

/// "%NAME%"을 지금 환경변수 값으로 바꾼다. 없는 변수는 그대로 둔다(cmd와 같은 동작).
fn expand_env_vars(value: &str) -> String {
    let mut expanded = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(found) => expanded.push_str(&found),
                    Err(_) => expanded.push_str(&rest[start..start + end + 2]),
                }
                rest = &after[end + 1..];
            }
            _ => {
                expanded.push('%');
                rest = after;
            }
        }
    }
    expanded.push_str(rest);
    expanded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_known_variables_only() {
        // SAFETY: 테스트 전용 이름이라 다른 곳과 겹치지 않는다.
        unsafe { std::env::set_var("MD_LIGHT_TEST_HOME", r"C:\java") };
        assert_eq!(expand_env_vars(r"%MD_LIGHT_TEST_HOME%\bin;x"), r"C:\java\bin;x");
        assert_eq!(expand_env_vars("%MD_LIGHT_NOT_SET%;50%"), "%MD_LIGHT_NOT_SET%;50%");
    }
}

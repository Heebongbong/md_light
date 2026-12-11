//! Git Bash / PowerShell 셸 프로세스들. 화면의 탭과 같은 id로 관리한다.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use egui_term::{BackendSettings, PtyEvent, TerminalBackend};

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
    pub fn open(&mut self, id: u64, shell: Shell, working_directory: Option<&Path>, ctx: &egui::Context) -> Result<(), String> {
        let (program, args) = shell.command()?;
        let settings = BackendSettings {
            shell: program,
            args,
            working_directory: working_directory.map(PathBuf::from),
        };
        let backend = TerminalBackend::new(id, ctx.clone(), self.event_sender.clone(), settings)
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

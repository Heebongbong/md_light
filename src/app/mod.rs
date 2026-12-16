mod confirm;
mod editor;
mod explorer;
mod focus;
mod folder_switch;
mod git_view;
mod search;
mod sidebar;
mod status_bar;
mod text_editor;

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui::{Key, KeyboardShortcut, Modifiers};

use crate::config::Config;
use crate::document::Document;
use crate::git_status::GitStatus;
use crate::git_watch::GitWatcher;
use crate::terminal::{Shell, Terminals};
use crate::text_match;
use crate::title_bar;
use crate::tree::Node;
use confirm::{AfterClose, Confirm};
use editor::{Tab, TabKind, TabRename};
use explorer::{ExplorerState, FileClipboard, FileRename};
use focus::FocusArea;
use search::SearchPanel;
use sidebar::{ProjectRename, SidebarView};
use text_editor::{FindBar, GotoLine, Jump, TextView};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const TOGGLE_EDIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const GOTO_LINE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::G);
const PREVIOUS_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft);
const NEXT_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight);

pub struct ViewerApp {
    config: Config,
    tree: Option<Node>,
    /// 탐색기 이름 색. 트리를 새로 읽거나 파일을 저장할 때 다시 읽는다.
    git_status: GitStatus,
    /// 지금 폴더의 .git 감시. git 저장소가 아니면 None.
    git_watcher: Option<GitWatcher>,
    /// git_watcher를 만든 폴더. 탐색기 폴더가 바뀌면 감시를 다시 시작한다.
    watched_folder: Option<PathBuf>,
    sidebar_view: SidebarView,
    /// 키보드 입력을 받는 영역.
    focus_area: FocusArea,
    /// 아이콘 바에서 키보드로 고르고 있는 항목의 순서.
    activity_cursor: usize,
    /// 프로젝트 목록에서 키보드로 고르고 있는 항목의 순서.
    project_cursor: Option<usize>,
    /// 탐색기의 선택 항목과 되돌리기 기록.
    explorer: ExplorerState,
    tabs: Vec<Tab>,
    active_tab: Option<u64>,
    renaming_tab: Option<TabRename>,
    /// 탭 바가 마지막으로 보이게 스크롤한 탭. 선택한 탭이 바뀌면 한 번 스크롤한다.
    tab_bar_scrolled_to: Option<u64>,
    next_tab_id: u64,
    terminals: Terminals,
    /// 파일을 열지 못했거나 저장에 실패했을 때 상태줄에 보여줄 메시지.
    status: Option<String>,
    /// 마지막으로 저장한 시각. 상태줄에 "저장됨"을 잠시 보여주는 데 쓴다.
    saved_at: Option<Instant>,
    window_title: String,
    renaming_project: Option<ProjectRename>,
    /// 프로젝트 목록에서 끌고 있는 항목.
    dragging_project: Option<usize>,
    /// 설정의 프로젝트별 환경변수에서 고른 프로젝트.
    env_project: Option<PathBuf>,
    renaming_file: Option<FileRename>,
    file_clipboard: Option<FileClipboard>,
    search: SearchPanel,
    /// 편집기 위의 찾기·바꾸기 막대. 탭을 바꿔도 검색어를 유지하도록 앱에 하나만 둔다.
    find: Option<FindBar>,
    goto_line: Option<GotoLine>,
    /// 답을 기다리는 확인 창(저장 확인, 삭제 확인).
    confirm: Option<Confirm>,
    /// 저장 확인을 다 마치고 창을 닫는 중이다. 다음 닫기 요청은 막지 않는다.
    exit_confirmed: bool,
    /// 직전 프레임에 창이 포커스를 갖고 있었는지. 다른 창(git bash 등)에서 돌아오면 git 상태를 다시 읽는다.
    window_focused: bool,
    /// 제목 표시줄을 마지막으로 칠한 테마(다크 모드 여부). 테마가 바뀔 때만 다시 칠한다.
    title_bar_dark_mode: Option<bool>,
}

impl ViewerApp {
    /// 실행 인자로 폴더나 파일 경로를 받을 수 있다.
    pub fn new(ctx: &egui::Context, config: Config, start_path: Option<PathBuf>) -> Self {
        let mut app = ViewerApp {
            config,
            tree: None,
            git_status: GitStatus::default(),
            git_watcher: None,
            watched_folder: None,
            sidebar_view: SidebarView::Explorer,
            focus_area: FocusArea::Editor,
            activity_cursor: 0,
            project_cursor: None,
            explorer: ExplorerState::default(),
            tabs: Vec::new(),
            active_tab: None,
            renaming_tab: None,
            tab_bar_scrolled_to: None,
            next_tab_id: 0,
            terminals: Terminals::default(),
            status: None,
            saved_at: None,
            window_title: String::new(),
            renaming_project: None,
            dragging_project: None,
            env_project: None,
            renaming_file: None,
            file_clipboard: None,
            search: SearchPanel::default(),
            find: None,
            goto_line: None,
            confirm: None,
            exit_confirmed: false,
            window_focused: true,
            title_bar_dark_mode: None,
        };
        app.apply_theme(ctx);
        if let Some(path) = start_path {
            if path.is_dir() {
                app.open_folder_with_tabs(&path);
            } else if path.is_file() {
                if let Some(parent) = path.parent() {
                    app.open_folder_with_tabs(parent);
                }
                app.open_file(&path);
            }
        }
        app
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(if self.config.dark_mode { egui::Theme::Dark } else { egui::Theme::Light });
    }

    fn save_config(&mut self) {
        if let Err(e) = self.config.save() {
            self.status = Some(format!("설정 저장 실패: {e}"));
        }
    }

    fn open_folder_dialog(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = &self.config.default_folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.switch_folder(folder, ctx);
        }
    }

    /// 파일을 새 탭으로 연다. 이미 열려 있으면 그 탭으로 이동한다.
    fn open_file(&mut self, path: &Path) {
        if let Some(tab) = self.tabs.iter().find(|tab| tab.document().is_some_and(|d| d.path == path)) {
            self.active_tab = Some(tab.id);
            return;
        }
        match Document::open(path) {
            Ok(document) => {
                self.status = document.read_only.then(|| "UTF-8이 아닌 파일이라 읽기 전용으로 엽니다".to_owned());
                self.add_tab(TabKind::Document {
                    document,
                    editing_markdown: false,
                    view: TextView::default(),
                    markdown_blocks: None,
                });
            }
            Err(e) => self.status = Some(e.to_string()),
        }
    }

    /// 파일을 열고 편집 화면에서 line번째 줄(1부터)의 [start, end) 글자를 선택한다. 검색 결과에서 쓴다.
    /// focus_editor면 편집기에 포커스를 주고, 아니면 키보드는 검색 목록에 남긴다.
    fn open_file_at(&mut self, path: &Path, line: usize, start: usize, end: usize, focus_editor: bool) {
        self.open_file(path);
        let Some(TabKind::Document { document, editing_markdown, view, .. }) = self.active_tab_mut().map(|t| &mut t.kind)
        else {
            return;
        };
        if document.path != path {
            return;
        }
        *editing_markdown = true;
        let line_start = text_match::line_start_char(&document.text, line);
        view.jump = Some(Jump { start: line_start + start, end: line_start + end, focus: focus_editor });
        if focus_editor {
            self.focus_area = FocusArea::Editor;
        }
    }

    /// 탐색기에 연 폴더에서 셸을 새 탭으로 띄운다.
    fn open_terminal(&mut self, shell: Shell, ctx: &egui::Context) {
        let id = self.next_tab_id;
        let folder = self.current_folder().map(Path::to_path_buf);
        // 공통 환경변수 뒤에 지금 연 폴더의 프로젝트 환경변수를 붙여, 같은 이름이면 프로젝트 값이 이긴다.
        let project = self.config.projects.iter().find(|project| Some(&project.path) == folder.as_ref());
        let env_vars: Vec<_> =
            self.config.env_vars.iter().chain(project.into_iter().flat_map(|p| &p.env_vars)).cloned().collect();
        match self.terminals.open(id, shell, folder.as_deref(), &env_vars, ctx) {
            Ok(()) => self.add_tab(TabKind::Terminal { title: shell.label().to_owned(), folder }),
            Err(e) => self.status = Some(e),
        }
    }

    /// 설정 탭을 연다. 이미 열려 있으면 그 탭으로 이동한다.
    fn open_settings(&mut self) {
        match self.tabs.iter().find(|tab| matches!(tab.kind, TabKind::Settings)) {
            Some(tab) => self.active_tab = Some(tab.id),
            None => self.add_tab(TabKind::Settings),
        }
    }

    fn add_tab(&mut self, kind: TabKind) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab { id, kind, pinned: false, label: None });
        self.active_tab = Some(id);
    }

    fn save_active_document(&mut self) {
        let Some(document) = self.active_tab_mut().and_then(Tab::document_mut) else { return };
        match editor::save_document(document) {
            Ok(()) => {
                self.status = None;
                self.saved_at = Some(Instant::now());
                self.reload_git_status();
            }
            Err(e) => self.status = Some(e),
        }
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let document = self.active_tab_ref().and_then(Tab::document);
        let title = match document {
            Some(d) => format!("{}{} - md_light", if d.dirty { "* " } else { "" }, d.path.display()),
            None => "md_light".to_owned(),
        };
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        self.handle_focus_shortcuts(ctx);
        // 탭 이동은 편집 영역에서만 쓴다. 터미널 탭에서도 쓰도록 셸보다 먼저 가로챈다.
        if self.focus_area == FocusArea::Editor {
            if ctx.input_mut(|i| i.consume_shortcut(&PREVIOUS_TAB)) {
                self.activate_neighbor_tab(false);
            }
            if ctx.input_mut(|i| i.consume_shortcut(&NEXT_TAB)) {
                self.activate_neighbor_tab(true);
            }
        }
        // 터미널에서는 Ctrl+S, Ctrl+E를 셸이 써야 하므로 파일 탭일 때만 가로챈다.
        if self.active_tab_ref().and_then(Tab::document).is_some() {
            if ctx.input_mut(|i| i.consume_shortcut(&SAVE)) {
                self.save_active_document();
            }
            if ctx.input_mut(|i| i.consume_shortcut(&TOGGLE_EDIT)) {
                if let Some(TabKind::Document { editing_markdown, .. }) = self.active_tab_mut().map(|t| &mut t.kind) {
                    *editing_markdown = !*editing_markdown;
                }
            }
            // 찾기·줄 이동은 편집 화면에서만 되므로 md 보기 중이면 편집으로 바꾼다.
            if ctx.input_mut(|i| i.consume_shortcut(&FIND)) {
                self.focus_area = FocusArea::Editor;
                self.show_editing_view();
                match &mut self.find {
                    Some(bar) => bar.focus(),
                    None => self.find = Some(FindBar::new()),
                }
            }
            if ctx.input_mut(|i| i.consume_shortcut(&GOTO_LINE)) {
                self.focus_area = FocusArea::Editor;
                self.show_editing_view();
                self.goto_line = Some(GotoLine::new());
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            let unsaved: Vec<u64> =
                self.tabs.iter().filter(|tab| tab.document().is_some_and(|d| d.dirty)).map(|tab| tab.id).collect();
            // 다음에 이 폴더를 열면 지금 탭들이 다시 열리도록 기억한다. 저장 확인 중에 탭이 닫히기 전에 기록해야 한다.
            if !self.exit_confirmed && self.confirm.is_none() {
                self.remember_tabs(true);
            }
            if self.exit_confirmed || unsaved.is_empty() {
                // 셸이 살아 있으면 의사 콘솔(ConPTY) 정리가 끝나지 않아 프로그램이 종료되지 않는다.
                self.terminals.kill_all();
            } else {
                // 저장하지 않은 파일만 차례로 물어본다. 중간에 취소하면 나머지 탭은 그대로 남는다.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.confirm.is_none() {
                    self.close_tabs_in_order(unsaved, AfterClose::CloseWindow, ctx);
                }
            }
        }
    }

    /// 이전·다음 탭으로 간다. 끝에서는 반대쪽 끝으로 돌아간다.
    fn activate_neighbor_tab(&mut self, forward: bool) {
        let count = self.tabs.len();
        let Some(index) = self.tabs.iter().position(|tab| Some(tab.id) == self.active_tab) else { return };
        let next = if forward { (index + 1) % count } else { (index + count - 1) % count };
        self.active_tab = Some(self.tabs[next].id);
    }

    fn show_editing_view(&mut self) {
        if let Some(TabKind::Document { editing_markdown, .. }) = self.active_tab_mut().map(|t| &mut t.kind) {
            *editing_markdown = true;
        }
    }

    fn active_tab_ref(&self) -> Option<&Tab> {
        self.tabs.iter().find(|tab| Some(tab.id) == self.active_tab)
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| Some(tab.id) == self.active_tab)
    }
}

impl eframe::App for ViewerApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.filter_raw_input(raw_input);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.title_bar_dark_mode != Some(self.config.dark_mode) {
            let theme = if self.config.dark_mode { egui::Theme::Dark } else { egui::Theme::Light };
            title_bar::apply(frame, &ctx.style_of(theme).visuals);
            self.title_bar_dark_mode = Some(self.config.dark_mode);
        }
        // 사용자가 exit를 입력하는 등 셸이 스스로 끝난 터미널 탭을 닫는다.
        for id in self.terminals.poll_exited() {
            self.remove_tab(id);
        }
        self.watch_git(&ctx);
        let focused = ctx.input(|i| i.focused);
        if focused && !self.window_focused {
            self.reload_git_status();
        }
        self.window_focused = focused;
        self.handle_shortcuts(&ctx);
        // 상태줄은 창 전체 폭을 쓰도록 좌측 패널들보다 먼저 배치한다.
        self.show_status_bar(ui);
        self.show_activity_bar(ui);
        self.show_side_panel(ui);
        self.show_editor(ui);
        self.show_confirm(&ctx);
        self.update_window_title(&ctx);
    }
}

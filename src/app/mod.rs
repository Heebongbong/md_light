mod editor;
mod sidebar;
mod status_bar;

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;
use egui::{Key, KeyboardShortcut, Modifiers};
use egui_commonmark::CommonMarkCache;

use crate::config::Config;
use crate::document::Document;
use crate::terminal::{Shell, Terminals};
use crate::title_bar;
use crate::tree::Node;
use editor::{Tab, TabKind};
use sidebar::{ProjectRename, SidebarView};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const TOGGLE_EDIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);

pub struct ViewerApp {
    config: Config,
    tree: Option<Node>,
    sidebar_view: SidebarView,
    tabs: Vec<Tab>,
    active_tab: Option<u64>,
    next_tab_id: u64,
    terminals: Terminals,
    markdown_cache: CommonMarkCache,
    /// 파일을 열지 못했거나 저장에 실패했을 때 상태줄에 보여줄 메시지.
    status: Option<String>,
    /// 마지막으로 저장한 시각. 상태줄에 "저장됨"을 잠시 보여주는 데 쓴다.
    saved_at: Option<Instant>,
    window_title: String,
    renaming_project: Option<ProjectRename>,
    /// 제목 표시줄을 마지막으로 칠한 테마(다크 모드 여부). 테마가 바뀔 때만 다시 칠한다.
    title_bar_dark_mode: Option<bool>,
}

impl ViewerApp {
    /// 실행 인자로 폴더나 파일 경로를 받을 수 있다.
    pub fn new(ctx: &egui::Context, config: Config, start_path: Option<PathBuf>) -> Self {
        let mut app = ViewerApp {
            config,
            tree: None,
            sidebar_view: SidebarView::Explorer,
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 0,
            terminals: Terminals::default(),
            markdown_cache: CommonMarkCache::default(),
            status: None,
            saved_at: None,
            window_title: String::new(),
            renaming_project: None,
            title_bar_dark_mode: None,
        };
        app.apply_theme(ctx);
        if let Some(path) = start_path {
            if path.is_dir() {
                app.open_folder(&path);
            } else if path.is_file() {
                if let Some(parent) = path.parent() {
                    app.open_folder(parent);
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

    fn open_folder(&mut self, path: &Path) {
        self.tree = Some(Node::root(path));
    }

    fn open_folder_dialog(&mut self) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(folder) = &self.config.default_folder {
            dialog = dialog.set_directory(folder);
        }
        if let Some(folder) = dialog.pick_folder() {
            self.open_folder(&folder);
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
                self.add_tab(TabKind::Document { document, editing_markdown: false, cursor: None });
            }
            Err(e) => self.status = Some(e.to_string()),
        }
    }

    /// 탐색기에 연 폴더에서 셸을 새 탭으로 띄운다.
    fn open_terminal(&mut self, shell: Shell, ctx: &egui::Context) {
        let id = self.next_tab_id;
        let working_directory = self.tree.as_ref().map(|tree| tree.path());
        match self.terminals.open(id, shell, working_directory, ctx) {
            Ok(()) => self.add_tab(TabKind::Terminal { title: shell.label().to_owned() }),
            Err(e) => self.status = Some(e),
        }
    }

    fn add_tab(&mut self, kind: TabKind) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(Tab { id, kind });
        self.active_tab = Some(id);
    }

    fn save_active_document(&mut self) {
        let Some(document) = self.active_tab_mut().and_then(Tab::document_mut) else { return };
        match editor::save_document(document) {
            Ok(()) => {
                self.status = None;
                self.saved_at = Some(Instant::now());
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
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.confirm_all_unsaved() {
                // 셸이 살아 있으면 의사 콘솔(ConPTY) 정리가 끝나지 않아 프로그램이 종료되지 않는다.
                self.terminals.kill_all();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
    }

    /// 창을 닫기 전에 저장하지 않은 파일마다 물어본다. 닫아도 되면 true.
    fn confirm_all_unsaved(&mut self) -> bool {
        self.tabs
            .iter_mut()
            .filter_map(Tab::document_mut)
            .all(editor::confirm_close_document)
    }

    fn active_tab_ref(&self) -> Option<&Tab> {
        self.tabs.iter().find(|tab| Some(tab.id) == self.active_tab)
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| Some(tab.id) == self.active_tab)
    }
}

impl eframe::App for ViewerApp {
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
        self.handle_shortcuts(&ctx);
        // 상태줄은 창 전체 폭을 쓰도록 좌측 패널들보다 먼저 배치한다.
        self.show_status_bar(ui);
        self.show_activity_bar(ui);
        self.show_side_panel(ui);
        self.show_editor(ui);
        self.update_window_title(&ctx);
    }
}

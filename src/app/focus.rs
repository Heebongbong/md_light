//! 키보드 포커스 영역: 아이콘 바(Alt+1), 사이드 패널(Alt+2), 편집 영역(Alt+3).
//!
//! 키보드 입력은 포커스를 가진 영역만 받는다. 영역 안을 클릭하거나 Alt+숫자를 누르면 그 영역으로 옮긴다.
//! 터미널은 편집 영역에 포커스가 있을 때만 키보드를 가져가므로, 다른 영역의 단축키를 가로채지 않는다.

use eframe::egui;
use egui::{Key, KeyboardShortcut, Modifiers};

use super::ViewerApp;
use super::editor::TabKind;
use super::sidebar::SidebarView;
use super::text_editor;

#[derive(Clone, Copy, PartialEq)]
pub enum FocusArea {
    ActivityBar,
    SidePanel,
    Editor,
}

const SHORTCUTS: [(KeyboardShortcut, FocusArea); 3] = [
    (KeyboardShortcut::new(Modifiers::ALT, Key::Num1), FocusArea::ActivityBar),
    (KeyboardShortcut::new(Modifiers::ALT, Key::Num2), FocusArea::SidePanel),
    (KeyboardShortcut::new(Modifiers::ALT, Key::Num3), FocusArea::Editor),
];

impl ViewerApp {
    /// Alt+1/2/3. 터미널에서도 쓰도록 셸보다 먼저 가로챈다.
    pub(super) fn handle_focus_shortcuts(&mut self, ctx: &egui::Context) {
        for (shortcut, area) in SHORTCUTS {
            if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
                self.move_focus_to(area, ctx);
            }
        }
    }

    /// egui가 입력을 처리하기 전에 고친다(eframe의 raw_input_hook에서 부른다).
    /// Tab은 egui가 프레임을 시작할 때 포커스 이동에 써 버리므로, 그리면서는 막을 수 없어 여기서 거른다.
    pub(super) fn filter_raw_input(&mut self, raw_input: &mut egui::RawInput) {
        // Alt+숫자는 키와 함께 그 숫자 글자도 오므로, 영역 이동에 쓴 숫자가 편집기·셸에 들어가지 않게 지운다.
        let digits: Vec<&str> = raw_input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key { key, pressed: true, modifiers, .. }
                    if SHORTCUTS.iter().any(|(shortcut, _)| {
                        shortcut.logical_key == *key && modifiers.matches_exact(shortcut.modifiers)
                    }) =>
                {
                    Some(key.name())
                }
                _ => None,
            })
            .collect();
        if !digits.is_empty() {
            raw_input.events.retain(|event| !matches!(event, egui::Event::Text(text) if digits.contains(&text.as_str())));
        }

        // 아이콘 바·사이드 패널에서는 Tab으로 egui가 아무 위젯에나 포커스를 주지 않게 한다.
        // 검색 화면에서는 Tab으로 입력란과 결과 목록을 오간다.
        if self.focus_area == FocusArea::Editor {
            return;
        }
        let is_tab = |event: &egui::Event| matches!(event, egui::Event::Key { key: Key::Tab, .. });
        let tab_pressed =
            raw_input.events.iter().any(|event| matches!(event, egui::Event::Key { key: Key::Tab, pressed: true, .. }));
        raw_input.events.retain(|event| !is_tab(event));
        if tab_pressed && self.focus_area == FocusArea::SidePanel && self.sidebar_view == SidebarView::Search {
            self.search.toggle_focus();
        }
    }

    /// 키보드로 영역을 옮긴다. 입력란이 갖고 있던 포커스는 거두고, 편집 영역이면 편집기에 포커스를 준다.
    /// (터미널은 그릴 때 스스로 포커스를 가져간다.) 검색 화면이면 검색 입력란에 포커스를 준다.
    pub(super) fn move_focus_to(&mut self, area: FocusArea, ctx: &egui::Context) {
        self.focus_area = area;
        ctx.memory_mut(|memory| memory.stop_text_input());
        if area == FocusArea::SidePanel && self.sidebar_view == SidebarView::Search {
            self.search.focus_input();
        }
        if area != FocusArea::Editor {
            return;
        }
        if let Some(TabKind::Document { document, editing_markdown, .. }) = self.active_tab_ref().map(|tab| &tab.kind)
            && (!document.is_markdown || *editing_markdown)
        {
            let id = text_editor::editor_id(&document.path);
            ctx.memory_mut(|memory| memory.request_focus(id));
        }
    }

    /// 영역 안을 누르면 그 영역으로 옮긴다. 패널 내용을 그리기 전에 그 패널의 ui로 부른다.
    /// 팝업·확인 창은 다른 층이라 ui_contains_pointer가 false이므로 영역이 바뀌지 않는다.
    pub(super) fn focus_area_on_click(&mut self, ui: &egui::Ui, area: FocusArea) {
        if ui.input(|i| i.pointer.any_pressed()) && ui.ui_contains_pointer() {
            self.focus_area = area;
        }
    }
}

/// 사이드 패널 목록(탐색기·검색 결과·프로젝트)이 키보드를 받아도 되는지.
/// 입력란·이름 변경·확인 창 등 다른 위젯이 키보드를 쓰고 있으면 false.
pub(super) fn side_list_has_keyboard(app: &ViewerApp, ctx: &egui::Context) -> bool {
    app.focus_area == FocusArea::SidePanel && app.confirm.is_none() && ctx.memory(|m| m.focused().is_none())
}

/// ↑↓ Home End를 눌렀으면 목록에서 옮겨 갈 위치를 반환한다. 아직 고른 항목이 없으면 처음부터 시작한다.
pub(super) fn list_navigation(ctx: &egui::Context, current: Option<usize>, len: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    let mut target = None;
    if pressed(Key::ArrowDown) {
        target = Some(current.map_or(0, |index| (index + 1).min(last)));
    }
    if pressed(Key::ArrowUp) {
        target = Some(current.map_or(0, |index| index.saturating_sub(1)));
    }
    if pressed(Key::Home) {
        target = Some(0);
    }
    if pressed(Key::End) {
        target = Some(last);
    }
    target
}

/// 목록 항목을 여는 키. Enter는 열고 편집 영역으로 가고, Space는 열기만 하고 목록에 남는다.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum OpenKey {
    Enter,
    Space,
}

pub(super) fn pressed_open_key(ctx: &egui::Context) -> Option<OpenKey> {
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
        Some(OpenKey::Enter)
    } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
        Some(OpenKey::Space)
    } else {
        None
    }
}

/// 접을 수 있는 항목(탐색기 폴더, 검색 결과 파일)을 펼치거나 접는다. 다음 프레임에 그릴 때 반영된다.
pub(super) fn set_collapsing_open(ctx: &egui::Context, id: egui::Id, open: bool) {
    // 저장된 상태가 없으면 기본값을 open으로 읽으므로, 항목마다 다른 기본값을 몰라도 된다.
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, id, open);
    state.set_open(open);
    state.store(ctx);
    ctx.request_repaint();
}

/// 포커스를 가진 영역이나 항목의 테두리.
pub(super) fn paint_focus_outline(ui: &egui::Ui, rect: egui::Rect) {
    let stroke = egui::Stroke::new(1.0, ui.visuals().selection.bg_fill);
    ui.painter().rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Inside);
}

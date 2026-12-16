// 릴리스 빌드에서는 콘솔 창을 띄우지 않는다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod document;
mod file_ops;
mod git_log;
mod git_status;
mod git_watch;
mod markdown;
mod terminal;
mod text_match;
mod title_bar;
mod tree;

use std::sync::Arc;

use eframe::egui;

use app::ViewerApp;
use config::Config;

/// egui 기본 폰트에 없는 글자를 채울 윈도우 폰트들. 앞에 있는 폰트가 우선한다.
/// 맑은 고딕은 한글, Segoe UI Symbol은 🗀·⚙·🗐 같은 기호용이다.
const FALLBACK_FONTS: [(&str, &str); 2] = [
    ("malgun", r"C:\Windows\Fonts\malgun.ttf"),
    ("segoe_symbol", r"C:\Windows\Fonts\seguisym.ttf"),
];

fn main() -> eframe::Result {
    let start_path = std::env::args_os().nth(1).map(Into::into);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 750.0]).with_icon(window_icon()),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "md_light",
        options,
        Box::new(|cc| {
            add_fallback_fonts(&cc.egui_ctx);
            // 디버그 빌드에서만 켜지는 경고. 폴더를 접는 애니메이션 중에는 행이 밀리면서 같은 자리의 위젯 id가 바뀌어
            // 실수가 아닌데도 빨간 테두리가 깜빡이므로 끈다(릴리스 빌드에는 이 설정 자체가 없다).
            #[cfg(debug_assertions)]
            cc.egui_ctx.all_styles_mut(|style| style.debug.warn_if_rect_changes_id = false);
            Ok(Box::new(ViewerApp::new(&cc.egui_ctx, Config::load(), start_path)))
        }),
    )
}

/// 제목 표시줄·작업 표시줄 아이콘. 메모리를 아끼려고 원본(512px) 대신 128px 사본을 쓴다.
fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/window_icon.png")).expect("내장 아이콘은 올바른 PNG다")
}

fn add_fallback_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, path) in FALLBACK_FONTS {
        let Ok(bytes) = std::fs::read(path) else { continue };
        fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_owned(bytes)));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.to_owned());
        }
    }
    ctx.set_fonts(fonts);
}

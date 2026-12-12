//! XVM Manager 앱 진입점.
//!
//! 순서: 경로 → 로그 → 설정 → 루트 결정 → 세션 열기. 세션을 열기 전에 실패하면
//! 오류 창만 띄우고 어디에도 쓰지 않는다.

// 릴리스 빌드는 콘솔 창 없이 GUI 앱으로 실행한다. 디버그 빌드는 콘솔을 남겨 로그를 본다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod views;

use std::io::Write;

use gpui::{App, AppContext, SharedString, TaskExt, TitlebarOptions, WindowOptions};
use gpui_component::{Root, Theme};
use xvm_app::app_state::{AppState, expected_mode};
use xvm_app::env::{AppPaths, init_logging};
use xvm_app::i18n::{Catalog, Lang};
use xvm_app::messages;

use views::MainView;

/// 기본 글꼴.
const FONT_FAMILY: &str = "Malgun Gothic";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let debug_build = cfg!(debug_assertions);

    // 로그 가드는 앱이 끝날 때까지 들고 있어야 파일에 기록된다.
    let mut _log_guard = None;
    let state = match AppPaths::from_env() {
        Ok(paths) => {
            match init_logging(&paths.logs_dir) {
                Ok(guard) => _log_guard = Some(guard),
                // 로그 없이도 앱은 계속 쓸 수 있다. 콘솔이 없을 수 있으므로(릴리스)
                // `eprintln!` 대신 쓰기 실패를 무시하는 `writeln!`을 쓴다(패닉하지 않는다).
                Err(e) => {
                    let _ = writeln!(std::io::stderr(), "로그 없이 실행합니다: {e}");
                }
            }
            AppState::open(paths, &args, debug_build)
        }
        Err(e) => AppState::failed(
            messages::env_error(Catalog::get(Lang::Ko), &e),
            AppPaths::new(std::path::PathBuf::new()),
            expected_mode(&args, debug_build),
        ),
    };

    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            Theme::update(cx, |theme| {
                theme.font_family = SharedString::from(FONT_FAMILY);
            });
            views::bind_keys(cx);

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(SharedString::from(state.title())),
                    ..Default::default()
                }),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| MainView::new(state, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
        });
}

//! XVM Manager 앱 진입점.
//!
//! 순서: 경로 → 로그 → 설정 → 루트 결정 → 세션 열기. 세션을 열기 전에 실패하면
//! 오류 창만 띄우고 어디에도 쓰지 않는다.

// 릴리스 빌드는 콘솔 창 없이 GUI 앱으로 실행한다. 디버그 빌드는 콘솔을 남겨 로그를 본다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod views;

use std::io::Write;

use gpui::{App, AppContext, SharedString, TaskExt, TitlebarOptions, WindowOptions};
use gpui_component::{Root, Theme, ThemeMode};
use xvm_app::app_state::{AppState, expected_mode};
use xvm_app::env::{AppPaths, init_logging};
use xvm_app::i18n::Lang;
use xvm_app::messages;
use xvm_app::prefs::ThemePref;

use views::MainView;

/// 기본 글꼴.
const FONT_FAMILY: &str = "Malgun Gothic";

fn apply_theme(preference: ThemePref, window: &mut gpui::Window, cx: &mut App) {
    match preference {
        ThemePref::System => Theme::sync_system_appearance(Some(window), cx),
        ThemePref::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        ThemePref::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
    Theme::update(cx, |theme| {
        theme.font_family = SharedString::from(FONT_FAMILY);
    });
}

fn apply_locale(lang: Lang) {
    gpui_component::set_locale(if lang == Lang::Ko { "en" } else { lang.code() });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let debug_build = cfg!(debug_assertions);

    // 로그 가드는 앱이 끝날 때까지 들고 있어야 파일에 기록된다.
    let mut _log_guard = None;
    let state = match AppPaths::from_env() {
        Ok(paths) => {
            let logging_result = init_logging(&paths.logs_dir);
            let state = AppState::open(paths, &args, debug_build);
            match logging_result {
                Ok(guard) => _log_guard = Some(guard),
                // 로그 없이도 앱은 계속 쓸 수 있다. 콘솔이 없을 수 있으므로(릴리스)
                // `eprintln!` 대신 쓰기 실패를 무시하는 `writeln!`을 쓴다(패닉하지 않는다).
                Err(e) => {
                    let cat = state.cat();
                    let detail = messages::env_error(cat, &e);
                    let message = cat.fmt("log_unavailable", &[("detail", &detail)]);
                    let _ = writeln!(std::io::stderr(), "{message}");
                }
            }
            state
        }
        Err(e) => AppState::failed(
            &e,
            AppPaths::new(std::path::PathBuf::new()),
            expected_mode(&args, debug_build),
        ),
    };

    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            apply_locale(state.lang);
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

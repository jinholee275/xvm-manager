//! XVM Manager 앱 진입점.
//!
//! 경로와 설정을 읽고 앱 데이터 위치를 검사한 뒤 로그를 초기화하고 세션을 연다.

// 릴리스 빌드는 콘솔 창 없이 GUI 앱으로 실행한다. 디버그 빌드는 콘솔을 남겨 로그를 본다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod views;

use std::io::Write;

use gpui::{App, AppContext, SharedString, TaskExt, TitlebarOptions, WindowOptions};
use gpui_component::{Root, Theme, ThemeMode};
use xvm_app::app_state::{AppState, expected_mode};
use xvm_app::env::{AppConfig, AppPaths, check_base_outside_root, init_logging};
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

fn start(
    paths: AppPaths,
    args: &[String],
    debug_build: bool,
) -> (
    AppState,
    Option<tracing_appender::non_blocking::WorkerGuard>,
) {
    // 설정을 읽지 못하면 로그 경로가 XVM 루트 밖인지 확인할 수 없다.
    let config = AppConfig::load(&paths.config_file).and_then(|config| {
        check_base_outside_root(&paths.base, &config.root)?;
        Ok(config)
    });
    let config = match config {
        Ok(config) => config,
        Err(error) => {
            return (
                AppState::failed(error, paths, expected_mode(args, debug_build)),
                None,
            );
        }
    };

    let logging_result = init_logging(&paths.logs_dir);
    let state = AppState::open_with_config(paths, Ok(config), args, debug_build);
    let guard = match logging_result {
        Ok(guard) => Some(guard),
        // 로그 없이도 앱은 계속 쓸 수 있다. 릴리스 빌드에는 콘솔이 없을 수 있다.
        Err(e) => {
            let cat = state.cat();
            let detail = messages::env_error(cat, &e);
            let message = cat.fmt("log_unavailable", &[("detail", &detail)]);
            let _ = writeln!(std::io::stderr(), "{message}");
            None
        }
    };
    (state, guard)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let debug_build = cfg!(debug_assertions);

    // 로그 가드는 앱이 끝날 때까지 들고 있어야 파일에 기록된다.
    let (state, _log_guard) = match AppPaths::from_env() {
        Ok(paths) => start(paths, &args, debug_build),
        Err(e) => (
            AppState::failed(
                e,
                AppPaths::new(std::path::PathBuf::new()),
                expected_mode(&args, debug_build),
            ),
            None,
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;
    use xvm_app::env::EnvError;

    #[test]
    fn rejected_base_does_not_create_logs_or_other_app_data() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("xvm");
        let paths = AppPaths::new(root.join("home"));
        fs::create_dir_all(&paths.base).unwrap();
        fs::write(&paths.config_file, format!("root = '{}'\n", root.display())).unwrap();

        let (state, guard) = start(paths.clone(), &[], true);

        assert!(state.open_error.is_some());
        assert!(guard.is_none());
        assert_eq!(fs::read_dir(&paths.base).unwrap().count(), 1);
        assert!(!paths.logs_dir.exists());
    }

    #[test]
    fn config_errors_do_not_create_logs_or_other_app_data() {
        for input in [Some("root ="), Some("root = 'relative/xvm'"), None] {
            let tmp = tempfile::TempDir::new().unwrap();
            let paths = AppPaths::new(tmp.path().join("home"));
            fs::create_dir_all(&paths.base).unwrap();
            if let Some(content) = input {
                fs::write(&paths.config_file, content).unwrap();
            } else {
                fs::create_dir(&paths.config_file).unwrap();
            }
            let error = AppConfig::load(&paths.config_file).unwrap_err();
            assert!(matches!(
                error,
                EnvError::BadConfig { .. } | EnvError::BadRoot { .. } | EnvError::Io { .. }
            ));

            let (mut state, guard) = start(paths.clone(), &[], true);

            assert_eq!(
                state.open_error_message(),
                Some(messages::env_error(state.cat(), &error))
            );
            assert!(guard.is_none());
            assert!(!paths.logs_dir.exists());
            state.set_language(Lang::En);
            assert_eq!(fs::read_dir(&paths.base).unwrap().count(), 1);
            if let Some(content) = input {
                assert_eq!(fs::read_to_string(&paths.config_file).unwrap(), content);
            }
        }
    }
}

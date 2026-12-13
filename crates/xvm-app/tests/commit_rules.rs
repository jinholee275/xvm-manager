#![allow(clippy::unwrap_used, clippy::expect_used)]

use xc_core::{NodePath, ValueType};
use xvm_app::app_state::{AppState, CommitOutcome};
use xvm_app::env::AppPaths;
use xvm_app::input_rules::{CommitDecision, EditorEvent, commit_decision};

/// 입력창 하나를 흉내 낸다. 확정하면 버퍼가 입력값과 같아진다.
struct Sim {
    value: String,
    buffer: String,
    pending: bool,
    commits: usize,
}

impl Sim {
    fn new(v: &str) -> Sim {
        Sim {
            value: v.into(),
            buffer: v.into(),
            pending: false,
            commits: 0,
        }
    }

    fn event(&mut self, ev: EditorEvent, composing: bool, focused: bool) {
        let d = commit_decision(
            ev,
            composing,
            focused,
            self.pending,
            self.value != self.buffer,
        );
        self.pending = d.pending;
        if d.commit {
            self.commits += 1;
            self.buffer = self.value.clone();
        }
    }
}

#[test]
fn blur_while_composing_commits_once_after_composition_ends() {
    let mut s = Sim::new("a");
    s.value = "a한".into();
    s.event(EditorEvent::Blur, true, false);
    assert_eq!(s.commits, 0);
    assert!(s.pending);
    // 조합이 끝나면 Change만 온다.
    s.event(EditorEvent::Change, false, false);
    assert_eq!(s.commits, 1);
    assert!(!s.pending);
    s.event(EditorEvent::Change, false, false);
    assert_eq!(s.commits, 1);
}

#[test]
fn change_while_focused_does_not_commit() {
    assert_eq!(
        commit_decision(EditorEvent::Change, false, true, false, true),
        CommitDecision {
            commit: false,
            pending: false
        }
    );
    // 조합 중 이탈 뒤 다시 포커스를 얻어 편집해도 Change로는 확정하지 않는다.
    assert!(!commit_decision(EditorEvent::Change, false, true, true, true).commit);
    // 아직 조합 중이면 확정하지 않는다.
    assert!(!commit_decision(EditorEvent::Change, true, false, true, true).commit);
}

#[test]
fn enter_while_not_composing_commits() {
    assert_eq!(
        commit_decision(EditorEvent::Enter, false, true, false, true),
        CommitDecision {
            commit: true,
            pending: false
        }
    );
    // 바뀐 것이 없으면 확정하지 않는다.
    assert!(!commit_decision(EditorEvent::Enter, false, true, false, false).commit);
    assert!(!commit_decision(EditorEvent::Blur, false, false, false, false).commit);
}

#[test]
fn forwarded_enter_after_ime_commit_commits_once() {
    let mut s = Sim::new("");
    s.value = "한".into();
    // IME가 조합을 확정하며 Change를 보낸다(포커스 있음).
    s.event(EditorEvent::Change, false, true);
    assert_eq!(s.commits, 0);
    // 이어서 넘겨준 Enter.
    s.event(EditorEvent::Enter, false, true);
    assert_eq!(s.commits, 1);
    // 뒤따르는 포커스 이탈은 다시 확정하지 않는다.
    s.event(EditorEvent::Blur, false, false);
    assert_eq!(s.commits, 1);
}

#[test]
fn focus_clears_pending() {
    let d = commit_decision(EditorEvent::Focus, false, true, true, true);
    assert_eq!(
        d,
        CommitDecision {
            commit: false,
            pending: false
        }
    );
}

#[test]
fn color_same_value_case_change_records_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("xvm");
    let profile = root.join("default");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(root.join("xvm.xc"), r#"${"default/@xvm.xc":"."}"#).unwrap();
    std::fs::write(profile.join("@xvm.xc"), r##"{"color": "#ff00aa"}"##).unwrap();
    let paths = AppPaths::new(tmp.path().join("home"));
    std::fs::create_dir_all(&paths.base).unwrap();
    std::fs::write(&paths.config_file, format!("root = '{}'\n", root.display())).unwrap();
    let mut app = AppState::open(paths, &[], true);
    let path = NodePath::from_dotted("color");
    assert_eq!(
        app.current_display("@xvm.xc", &path).as_deref(),
        Some("#ff00aa")
    );

    assert_eq!(
        app.commit_input_at("@xvm.xc", &path, ValueType::Color, "FF00AA"),
        CommitOutcome::Unchanged
    );
    assert_eq!(app.pending_count(), 0);
    assert_eq!(
        app.current_display("@xvm.xc", &path).as_deref(),
        Some("#ff00aa")
    );
}

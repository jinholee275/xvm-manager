//! 게임(WorldOfTanks.exe) 실행 감지. GPUI에 의존하지 않는다.

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

const GAME_EXE: &str = "WorldOfTanks.exe";

/// 실행 중인 프로세스의 실행 파일 이름을 제공한다.
pub trait ProcessProbe {
    fn exe_names(&mut self) -> Vec<String>;
}

/// `sysinfo`로 프로세스 이름을 새로 읽는 probe.
pub struct SysinfoProbe {
    system: System,
}

impl SysinfoProbe {
    pub fn new() -> Self {
        Self {
            system: System::new(),
        }
    }
}

impl Default for SysinfoProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessProbe for SysinfoProbe {
    fn exe_names(&mut self) -> Vec<String> {
        // 프로세스 이름만 갱신한다(CPU, 메모리, 디스크는 읽지 않는다).
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, ProcessRefreshKind::new());
        self.system
            .processes()
            .values()
            .map(|p| p.name().to_string_lossy().into_owned())
            .collect()
    }
}

/// `WorldOfTanks.exe`가 실행 중이면 `true`. ASCII 대소문자는 무시한다.
pub fn game_running(probe: &mut dyn ProcessProbe) -> bool {
    probe
        .exe_names()
        .iter()
        .any(|name| name.eq_ignore_ascii_case(GAME_EXE))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeProbe(Vec<String>);

    impl ProcessProbe for FakeProbe {
        fn exe_names(&mut self) -> Vec<String> {
            self.0.clone()
        }
    }

    fn fake(names: &[&str]) -> FakeProbe {
        FakeProbe(names.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn 대소문자_무시하고_감지() {
        assert!(game_running(&mut fake(&[
            "explorer.exe",
            "worldoftanks.EXE"
        ])));
    }

    #[test]
    fn 런처는_게임이_아니다() {
        assert!(!game_running(&mut fake(&["WorldOfTanksLauncher.exe"])));
    }

    #[test]
    fn 빈_목록은_false() {
        assert!(!game_running(&mut fake(&[])));
    }

    #[test]
    fn sysinfo_probe는_프로세스를_읽는다() {
        assert!(!SysinfoProbe::new().exe_names().is_empty());
    }
}

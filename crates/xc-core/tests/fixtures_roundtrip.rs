#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use xc_core::lexer::lex;
use xc_core::parse;

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "xc")
            && !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("parse_fail_")
        {
            out.push(path);
        }
    }
}

/// `tests/fixtures/{xvm,synthetic}`와 (있으면) `local/`의 모든 `.xc` 파일.
fn fixture_files() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("tests/fixtures");
    let mut files = Vec::new();
    for sub in ["xvm", "synthetic", "local"] {
        collect(&root.join(sub), &mut files);
    }
    files.sort();
    files
}

#[test]
fn every_fixture_lexes_with_contiguous_spans() {
    let files = fixture_files();
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let src = String::from_utf8(bytes).unwrap();
        let tokens = lex(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut pos = 0;
        for t in &tokens {
            assert_eq!(t.span.start, pos, "{}: 빈틈 또는 겹침", path.display());
            pos = t.span.end;
        }
        assert_eq!(pos, src.len(), "{}", path.display());
        let joined: String = tokens
            .iter()
            .map(|t| &src[t.span.start..t.span.end])
            .collect();
        assert_eq!(joined, src, "{}", path.display());
    }
    assert!(files.len() >= 48, "fixture 수: {}", files.len());
}

#[test]
fn every_fixture_parses() {
    for path in &fixture_files() {
        let src = String::from_utf8(std::fs::read(path).unwrap()).unwrap();
        let doc = parse(&src).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let min = if path.file_name().is_some_and(|n| n == "xvm.xc") {
            1
        } else {
            2
        };
        assert!(doc.walk().len() >= min, "{}", path.display());
        assert_eq!(doc.src, src);
    }
}

#[test]
fn hangar_descriptions_are_extracted() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/xvm/default/hangar.xc");
    let doc = parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    let d = xc_core::extract(&doc);
    assert!(d.file.is_some());
    assert!(
        d.by_path
            .keys()
            .any(|k| k.to_string().starts_with("hangar."))
    );
    assert_eq!(
        d.by_path[&xc_core::NodePath::from_dotted("hangar.lockerIconsFolder")],
        "Path to locker icons.\nПуть к иконкам замков."
    );
}

#[test]
fn default_profile_references_all_resolve() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/xvm/default");
    let mut docs = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "xc") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let src = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
            docs.insert(name, parse(&src).unwrap());
        }
    }
    let ws = xc_core::Workspace { docs };
    let sem = ws.analyze();
    let listing: Vec<String> = sem
        .diagnostics
        .iter()
        .map(|(at, e)| format!("{at}: {e}"))
        .collect();
    assert!(sem.diagnostics.is_empty(), "진단:\n{}", listing.join("\n"));
    // 매크로(약 300개)와 `$ref` 상속 키가 모두 간선이 된다.
    assert!(sem.edges.len() >= 300, "간선 수: {}", sem.edges.len());
    // minimapAlt.xc의 `"minimap": { "$ref": { "file": "minimap.xc", ... } }`는
    // 덮어쓰지 않은 키마다 `minimap.K → minimap.xc:minimap.K` 간선이 된다.
    let alt: Vec<_> = sem
        .edges
        .iter()
        .filter(|e| e.from.file == "minimapAlt.xc" && e.to.file == "minimap.xc")
        .collect();
    assert!(!alt.is_empty());
    for e in alt {
        assert_eq!(e.from.path.0.len(), 2, "{} → {}", e.from, e.to);
        assert_eq!(e.from.path, e.to.path, "{} → {}", e.from, e.to);
        assert_eq!(e.from.path.0[0], xc_core::Seg::Key("minimap".into()));
    }
}

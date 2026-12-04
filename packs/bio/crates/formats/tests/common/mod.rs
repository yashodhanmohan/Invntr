//! Shared helpers for the format tests (`mod common;` in each test file).
#![allow(dead_code)]

use std::path::{Path, PathBuf};

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn corpus_files(ext: &[&str]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(repo().join("tests/corpus"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| ext.contains(&e)))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    files
}

pub fn read_file(path: &Path) -> bench_formats::Loaded {
    let bytes = std::fs::read(path).unwrap();
    let name = path.file_name().unwrap().to_str().unwrap();
    bench_formats::read(&bytes, name).unwrap_or_else(|e| panic!("{name}: {e}"))
}

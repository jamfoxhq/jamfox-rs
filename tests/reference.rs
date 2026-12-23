//! The reference's pages, `docs/src/content/docs/`, kept checkable: `src/reference.rs` hands every
//! page to rustdoc, which compiles each `rust` block on it as a doctest, so these check that no page
//! is left out of it, that every block says how it is checked, and that the pages name this
//! crate's own release.

use std::fs;
use std::path::{Path, PathBuf};

fn pages() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/src/content/docs");
    let mut pages = Vec::new();
    let mut dirs = vec![dir];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("the reference's pages are there") {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "md") {
                pages.push(path);
            }
        }
    }
    pages.sort();
    assert!(!pages.is_empty(), "the reference has no pages");
    pages
}

/// A page's name under the pages' directory, as `src/reference.rs` includes it.
fn name(page: &Path) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/src/content/docs");
    page.strip_prefix(dir)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// Every code block's opening fence, with its line: the language and what follows it.
fn fences(text: &str) -> Vec<(usize, String)> {
    let mut fences = Vec::new();
    let mut inside = false;
    for (index, line) in text.lines().enumerate() {
        if let Some(info) = line.strip_prefix("```") {
            if !inside {
                fences.push((index + 1, info.trim().to_owned()));
            }
            inside = !inside;
        }
    }
    fences
}

#[test]
fn every_page_is_compiled_as_doctests() {
    let listed = include_str!("../src/reference.rs");
    let missing: Vec<String> = pages()
        .iter()
        .map(|page| name(page))
        .filter(|name| !listed.contains(&format!("\"{name}\"")))
        .collect();
    assert!(
        missing.is_empty(),
        "add these pages to src/reference.rs, so that their samples are compiled: {missing:?}"
    );
}

/// rustdoc reads a block with no language as Rust, and these are the ways a Rust block is meant to
/// be checked: run (a sample that runs natively), `no_run` (one that reaches the runtime, compiled
/// only), `no_run test_harness` (tests, compiled with `--test`), and `ignore` for a signature,
/// which is no sample.
#[test]
fn every_block_says_how_it_is_checked() {
    let allowed = [
        "rust",
        "rust no_run",
        "rust no_run test_harness",
        "rust ignore",
    ];
    let mut wrong = Vec::new();
    for page in pages() {
        let text = fs::read_to_string(&page).unwrap();
        for (line, info) in fences(&text) {
            let rust = info == "rust" || info.starts_with("rust ") || info.starts_with("rust,");
            if info.is_empty() || (rust && !allowed.contains(&info.as_str())) {
                wrong.push(format!("{}:{line}: ```{info}", name(&page)));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "give each block a language, and a Rust block one of {allowed:?}: {wrong:?}"
    );
}

/// The pages name the release they document, as the dependency line's tag and in links into this
/// repository at that tag, and so do the README's and the example's dependency lines, so a new
/// version needs them all changed with it.
#[test]
fn the_pages_name_this_release() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = pages();
    files.extend([root.join("README.md"), root.join("example/Cargo.toml")]);
    let mut wrong = Vec::new();
    for page in files {
        let text = fs::read_to_string(&page).unwrap();
        for (marker, end) in [("jamfox-rs\", tag = \"", '"'), ("jamfox-rs/tree/", '/')] {
            for (at, _) in text.match_indices(marker) {
                let named: String = text[at + marker.len()..]
                    .chars()
                    .take_while(|c| *c != end)
                    .collect();
                if named != tag {
                    wrong.push(format!("{} names {named}", page.display()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "this release is {tag}: {wrong:?}");
    let index = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/src/content/docs/index.md");
    let index = fs::read_to_string(index).unwrap();
    assert!(
        index.contains(&format!("tag = \"{tag}\"")),
        "the front page gives the dependency line with the tag {tag}"
    );
}

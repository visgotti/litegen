//! Test only: a folder that is gone when its test is over.
//!
//! The library's tests have it from here, and the programs in `tests/` include this file.

// Each of them uses a part of it.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    static MADE: RefCell<Vec<tempfile::TempDir>> = const { RefCell::new(Vec::new()) };
    static OWN: PathBuf = a_folder();
}

/// A new folder, for what the server that a test builds keeps.
///
/// It is there until the thread that asked for it ends. A test has a thread to itself, and the runtime in which its server still
/// works is gone by then. Kept with `TempDir::keep` such folders stayed on the disk: 600 of them, each time the tests ran.
pub(crate) fn a_folder() -> PathBuf {
    let folder = tempfile::tempdir().expect("a folder for a test");
    let path = folder.path().to_path_buf();
    MADE.with_borrow_mut(|made| made.push(folder));
    path
}

/// The folder of the test that asks, the same one each time.
pub(crate) fn own_folder() -> PathBuf {
    OWN.with(PathBuf::clone)
}

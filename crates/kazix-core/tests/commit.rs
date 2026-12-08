use std::io;

use kazix_core::file_commit::{FileChange, commit_files, commit_files_with};

#[test]
fn commit_writes_and_removals_atomically() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("old.txt"), "remove me").unwrap();

    commit_files(
        dir.path(),
        &[
            FileChange::Write {
                path: "nested/new.txt".into(),
                text: "hello\n".into(),
            },
            FileChange::Remove {
                path: "old.txt".into(),
            },
        ],
    )
    .expect("commit succeeds");

    assert_eq!(
        std::fs::read_to_string(dir.path().join("nested/new.txt")).unwrap(),
        "hello\n"
    );
    assert!(!dir.path().join("old.txt").exists());
}

#[test]
fn commit_rolls_back_all_changes_on_mid_write_failure() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.txt"), "alpha-before").unwrap();
    std::fs::write(dir.path().join("b.txt"), "beta-before").unwrap();
    std::fs::write(dir.path().join("note.json"), "{}").unwrap();

    let changes = vec![
        FileChange::Write {
            path: "a.txt".into(),
            text: "alpha-after".into(),
        },
        FileChange::Remove {
            path: "note.json".into(),
        },
        FileChange::Write {
            path: "created.txt".into(),
            text: "should-disappear".into(),
        },
        FileChange::Write {
            path: "b.txt".into(),
            text: "beta-after".into(),
        },
    ];

    let err = commit_files_with(dir.path(), &changes, |absolute, text| {
        if absolute.file_name().and_then(|s| s.to_str()) == Some("b.txt") {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "disk full"));
        }
        std::fs::write(absolute, text)
    })
    .unwrap_err();

    assert!(err.contains("b.txt"), "{err}");
    assert!(err.contains("put back"), "{err}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "alpha-before"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.txt")).unwrap(),
        "beta-before"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("note.json")).unwrap(),
        "{}"
    );
    assert!(!dir.path().join("created.txt").exists());
}

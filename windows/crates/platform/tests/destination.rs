use hbk_platform::Destination;
use std::fs;
use std::path::PathBuf;

fn target(root: &tempfile::TempDir) -> PathBuf {
    root.path().canonicalize().unwrap().join("Hörbuch 🗣.m4b")
}

#[test]
fn publishes_new_output_and_cleans_workspace() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    let destination = Destination::snapshot(&path).unwrap();
    assert!(!destination.exists());
    let stage = destination.stage().unwrap();
    let work = stage.path().parent().unwrap().to_owned();
    fs::write(stage.path(), b"neue Ausgabe").unwrap();

    stage.commit().unwrap();
    assert_eq!(fs::read(path).unwrap(), b"neue Ausgabe");
    assert!(!work.exists());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn replaces_confirmed_output() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    fs::write(&path, b"alte Ausgabe").unwrap();
    let destination = Destination::snapshot(&path).unwrap();
    assert!(destination.exists());
    let stage = destination.stage().unwrap();
    fs::write(stage.path(), b"neu gemischte Ausgabe").unwrap();

    stage.commit().unwrap();
    assert_eq!(fs::read(path).unwrap(), b"neu gemischte Ausgabe");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn refuses_target_created_after_staging() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    let stage = Destination::snapshot(&path).unwrap().stage().unwrap();
    fs::write(stage.path(), b"Staging").unwrap();
    fs::write(&path, b"Fremde Datei").unwrap();

    assert!(stage.commit().is_err());
    assert_eq!(fs::read(path).unwrap(), b"Fremde Datei");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn refuses_target_swapped_after_approval() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    fs::write(&path, b"Original").unwrap();
    let stage = Destination::snapshot(&path).unwrap().stage().unwrap();
    let old = path.with_extension("original");
    fs::rename(&path, &old).unwrap();
    fs::write(&path, b"Fremde Datei").unwrap();

    assert!(stage.commit().is_err());
    assert_eq!(fs::read(path).unwrap(), b"Fremde Datei");
    assert_eq!(fs::read(old).unwrap(), b"Original");
}

#[test]
fn refuses_in_place_change_after_approval() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    fs::write(&path, b"Original").unwrap();
    let destination = Destination::snapshot(&path).unwrap();
    fs::write(&path, b"Dazwischen bearbeitete Datei").unwrap();

    assert!(destination.stage().is_err());
    assert_eq!(fs::read(path).unwrap(), b"Dazwischen bearbeitete Datei");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn serializes_same_name_and_allows_other_books() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    let first = Destination::snapshot(&path).unwrap();
    let second = Destination::snapshot(&path).unwrap();
    let independent = Destination::snapshot(&path.with_extension("zweites.m4b")).unwrap();
    let stage = first.stage().unwrap();

    assert!(second.stage().is_err());
    assert!(independent.stage().is_ok());
    drop(stage);
    assert!(second.stage().is_ok());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn recovers_reservation_after_sigkill() {
    use std::env;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};

    const CHILD_TARGET: &str = "HBK_TEST_ABORTED_EXPORT_TARGET";
    if let Some(path) = env::var_os(CHILD_TARGET) {
        let path = PathBuf::from(path);
        let stage = Destination::snapshot(&path).unwrap().stage().unwrap();
        fs::write(stage.path(), b"abgebrochene Ausgabe").unwrap();
        let signal = path.with_extension("start");
        fs::write(&signal, stage.path().as_os_str().as_bytes()).unwrap();
        fs::rename(signal, path.with_extension("bereit")).unwrap();
        loop {
            thread::park();
        }
    }

    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    let ready = path.with_extension("bereit");
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "recovers_reservation_after_sigkill"])
        .env(CHILD_TARGET, &path)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready.exists() && child.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    let blocked = Destination::snapshot(&path).unwrap().stage().is_err();
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    assert!(ready.exists(), "Das Kind hat keine Reservierung bestätigt");
    assert!(blocked, "Ein laufender Export hält das Ziel exklusiv");

    let stage = Destination::snapshot(&path).unwrap().stage().unwrap();
    fs::write(stage.path(), b"neue Ausgabe").unwrap();
    stage.commit().unwrap();
    assert_eq!(fs::read(path).unwrap(), b"neue Ausgabe");
    let abandoned = fs::read(ready).unwrap();
    assert_eq!(
        fs::read(OsStr::from_bytes(&abandoned)).unwrap(),
        b"abgebrochene Ausgabe"
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn reserves_and_publishes_full_length_names_independently() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().canonicalize().unwrap();
    let first = parent.join(format!("{}.m4b", "a".repeat(241)));
    let second = parent.join(format!("{}.m4b", "a".repeat(251)));
    let first = Destination::snapshot(&first).unwrap();
    let second = Destination::snapshot(&second).unwrap();
    let first_stage = first.stage().unwrap();
    let second_stage = second.stage().unwrap();
    assert!(first.stage().is_err());
    assert!(second.stage().is_err());

    fs::write(first_stage.path(), b"erstes Buch").unwrap();
    first_stage.commit().unwrap();
    fs::write(second_stage.path(), b"zweites Buch").unwrap();
    second_stage.commit().unwrap();
    assert_eq!(fs::read(first.path()).unwrap(), b"erstes Buch");
    assert_eq!(fs::read(second.path()).unwrap(), b"zweites Buch");
    assert_eq!(fs::read_dir(parent).unwrap().count(), 2);
}

#[test]
fn rejects_staging_file_substitution_and_preserves_intruder() {
    let root = tempfile::tempdir().unwrap();
    let path = target(&root);
    let stage = Destination::snapshot(&path).unwrap().stage().unwrap();
    let staged = stage.path().to_owned();
    fs::rename(&staged, staged.with_extension("original")).unwrap();
    fs::write(&staged, b"Fremde Datei").unwrap();

    assert!(stage.commit().is_err());
    assert!(!path.exists());
    assert_eq!(fs::read(staged).unwrap(), b"Fremde Datei");
}

#[test]
fn rejects_parent_replacement_since_approval() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().canonicalize().unwrap().join("Zielordner");
    fs::create_dir(&parent).unwrap();
    let dest = Destination::snapshot(&parent.join("Ausgabe.m4b")).unwrap();
    fs::rename(&parent, parent.with_extension("original")).unwrap();
    fs::create_dir(&parent).unwrap();

    assert!(dest.stage().is_err());
    assert_eq!(fs::read_dir(parent).unwrap().count(), 0);
}

#[test]
fn rejects_existing_hard_link() {
    let root = tempfile::tempdir().unwrap();
    let file = target(&root);
    fs::write(&file, b"Original").unwrap();
    let link = file.with_extension("link");
    fs::hard_link(&file, &link).unwrap();
    assert!(Destination::snapshot(&link).is_err());
    assert_eq!(fs::read(file).unwrap(), b"Original");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn rejects_file_and_parent_symlinks() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let file = target(&root);
    fs::write(&file, b"Original").unwrap();
    let link = file.with_extension("link");
    symlink(&file, &link).unwrap();
    let directory_link = file.with_extension("ordner-link");
    symlink(file.parent().unwrap(), &directory_link).unwrap();
    assert!(Destination::snapshot(&link).is_err());
    assert!(Destination::snapshot(&directory_link.join("neu.m4b")).is_err());
    assert_eq!(fs::read(file).unwrap(), b"Original");
}

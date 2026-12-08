use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn environment(home: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_hk"))
        .env("HARNESSKIT_HOME", home)
        .env_remove("CODEX_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env_remove("HERMES_HOME")
        .arg("environment")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn two_environments_have_independent_local_profiles_and_identities() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let work = first.path().join(".hermes/profiles/work");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("SOUL.md"), "# Work").unwrap();
    fs::write(work.join("auth.json"), "{}").unwrap();
    fs::create_dir(second.path().join(".codex")).unwrap();

    let first_roots = environment(first.path(), &["discover"]);
    assert_eq!(first_roots.as_array().unwrap().len(), 2);
    assert_eq!(first_roots[0]["selector"]["native_profile"], "default");
    assert_eq!(first_roots[1]["selector"]["native_profile"], "work");
    assert_eq!(first_roots[1]["assets"].as_array().unwrap().len(), 1);
    assert_eq!(first_roots[1]["assets"][0]["relative_path"], "SOUL.md");
    assert!(!first.path().join(".harnesskit").exists());
    let second_roots = environment(second.path(), &["discover"]);
    assert_eq!(second_roots.as_array().unwrap().len(), 1);
    assert_eq!(second_roots[0]["selector"]["harness"], "codex");

    let left = environment(first.path(), &["init", "Work"]);
    let right = environment(second.path(), &["init", "Personal"]);
    assert_ne!(left["id"], right["id"]);
    assert_eq!(left, environment(first.path(), &["status"]));
    assert!(!first.path().join(".harnesskit/metadata.db").exists());
}

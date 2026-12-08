use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

fn environment(home: &Path, args: &[&str]) -> Value {
    let mut command = hk(home);
    let output = command.arg("environment").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn hk(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hk"));
    command
        .env("HARNESSKIT_HOME", home)
        .env_remove("CODEX_HOME")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env_remove("HERMES_HOME")
        .env("GIT_AUTHOR_NAME", "HarnessKit Test")
        .env("GIT_AUTHOR_EMAIL", "hk@example.invalid")
        .env("GIT_COMMITTER_NAME", "HarnessKit Test")
        .env("GIT_COMMITTER_EMAIL", "hk@example.invalid");
    command
}

struct WatcherProcess(Child);

impl Drop for WatcherProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn two_library_checkouts_publish_and_reconcile_a_tracked_preference() {
    let fixture = tempfile::tempdir().unwrap();
    let author = fixture.path().join("author");
    let remote = fixture.path().join("remote.git");
    let first = fixture.path().join("first");
    let second = fixture.path().join("second");
    fs::create_dir(&author).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let output = Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=HarnessKit Test",
                "-c",
                "user.email=hk@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let library = |home: &Path, args: &[&str]| {
        let output = hk(home).arg("library").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let left = environment(&first, &["init", "Left"]);
    let right = environment(&second, &["init", "Right"]);
    let url = format!("file://{}", remote.display());
    git(
        fixture.path(),
        &["init", "--bare", remote.to_str().unwrap()],
    );
    git(&author, &["init", "-b", "main"]);
    let manifest = author.join("harnesskit.json");
    let profile = "3b28eadd-629f-45bc-9dcf-8fdab419ddb6";
    let mut desired = json!({
        "version": 1,
        "id": "b954c710-f254-4f69-872c-b5c314c00d49",
        "profiles": { (profile): {
            "harness": "codex",
            "name": "Research",
            "assets": ["codex_reasoning_effort"]
        } },
        "environments": {
            (left["id"].as_str().unwrap()): { "name": "Left", "profiles": [profile] },
            (right["id"].as_str().unwrap()): { "name": "Right", "profiles": [profile] }
        }
    });
    let publish = |content: &Value| {
        fs::write(&manifest, content.to_string()).unwrap();
        git(&author, &["add", "--all"]);
        git(&author, &["commit", "-m", "Update library"]);
        git(&author, &["push", &url, "main"]);
    };
    let first_config = first.join(".codex/config.toml");
    let second_config = second.join(".codex/config.toml");
    fs::create_dir(first_config.parent().unwrap()).unwrap();
    let local_only = "# local settings\n[mcp_servers.private]\ncommand = \"test\"\nenv = { SECRET = \"local-only\" }\n";
    fs::write(
        &first_config,
        format!("model_reasoning_effort = \"medium\"\n{local_only}"),
    )
    .unwrap();
    let export = hk(&first)
        .args(["library", "export-codex-preference"])
        .output()
        .unwrap();
    assert!(export.status.success());
    assert_eq!(export.stdout, b"model_reasoning_effort = \"medium\"\n");
    let blob = author.join(format!("profiles/{profile}/config.toml"));
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::write(&blob, export.stdout).unwrap();
    publish(&desired);
    let connected = library(&first, &["connect", &url]);
    assert_eq!(library(&second, &["connect", &url]), connected);
    assert!(!first.join(".harnesskit/library/harnesskit.json").exists());
    let apply = ["codex-preference", profile, "--apply"];
    let review = ["codex-preference", profile];
    let publish_local = ["codex-preference", profile, "--publish"];
    assert_eq!(library(&first, &apply)["status"], "current");
    assert_eq!(library(&second, &apply)["status"], "missing_root");
    assert!(!second_config.exists());
    fs::create_dir(second_config.parent().unwrap()).unwrap();
    fs::write(&second_config, local_only).unwrap();
    assert_eq!(library(&second, &review)["status"], "ready_to_apply");
    assert_eq!(fs::read_to_string(&second_config).unwrap(), local_only);
    assert_eq!(library(&second, &apply)["status"], "applied");

    desired["profiles"][profile]["name"] = json!("Updated");
    publish(&desired);
    fs::write(
        &first_config,
        format!("model_reasoning_effort = \"high\"\n{local_only}"),
    )
    .unwrap();
    assert_eq!(library(&first, &review)["status"], "local_change");
    let sent = library(&first, &publish_local);
    assert_eq!(sent["status"], "published");
    let updated = library(&first, &["status"]);
    assert_ne!(connected["revision"], updated["revision"]);
    assert_eq!(library(&second, &["status"]), connected);

    let disconnected = fixture.path().join("disconnected.git");
    fs::rename(&remote, &disconnected).unwrap();
    assert!(
        !hk(&second)
            .args(["library", "refresh"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(library(&second, &["status"]), connected);
    fs::rename(disconnected, &remote).unwrap();
    assert_eq!(library(&second, &["refresh"]), updated);
    assert_eq!(library(&second, &apply)["status"], "applied");
    let deployed = fs::read_to_string(&second_config).unwrap();
    assert!(deployed.contains("model_reasoning_effort = \"high\""));
    assert!(deployed.contains(local_only));

    git(&author, &["pull", "--ff-only", &url, "main"]);
    desired["default_policy"] = json!("automatic");
    desired["profiles"][profile]["policy"] = json!("subscribe");
    desired["profiles"][profile]["asset_policies"] = json!({"codex_reasoning_effort": "automatic"});
    publish(&desired);
    fs::write(&second_config, deployed.replace("\"high\"", "\"medium\"")).unwrap();
    let sync = ["sync-codex-preference", profile];
    let sync_with_publish = ["sync-codex-preference", profile, "--allow-publish"];
    assert_eq!(library(&second, &sync)["status"], "local_change");
    assert_eq!(library(&second, &sync_with_publish)["status"], "published");
    assert_eq!(library(&first, &sync)["status"], "applied");
    assert!(
        fs::read_to_string(&first_config)
            .unwrap()
            .contains("\"medium\"")
    );

    let mut watcher = WatcherProcess(
        hk(&first)
            .args([
                "library",
                "sync-codex-preference",
                profile,
                "--watch",
                "--allow-publish",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = watcher.0.stdout.take().unwrap();
    let (sender, events) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender
                .send(serde_json::from_str::<Value>(&line).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    assert_eq!(
        events.recv_timeout(Duration::from_secs(10)).unwrap()["status"],
        "current"
    );
    let replacement = first_config.with_extension("tmp");
    fs::write(
        &replacement,
        format!("model_reasoning_effort = \"high\"\n{local_only}"),
    )
    .unwrap();
    fs::rename(replacement, &first_config).unwrap();
    let start = std::time::Instant::now();
    loop {
        let report = events
            .recv_timeout(Duration::from_secs(10).saturating_sub(start.elapsed()))
            .unwrap();
        if report["status"] == "published" {
            break;
        }
    }
    drop(watcher);
    reader.join().unwrap();
    assert!(
        fs::read_to_string(&first_config)
            .unwrap()
            .contains("\"high\"")
    );
    assert_eq!(library(&second, &sync)["status"], "applied");

    git(&author, &["pull", "--ff-only", &url, "main"]);
    fs::write(&blob, "model_reasoning_effort = \"low\"\n").unwrap();
    publish(&desired);
    fs::write(&second_config, deployed.replace("\"high\"", "\"xhigh\"")).unwrap();
    let conflicting = fs::read_to_string(&second_config).unwrap();
    assert_eq!(library(&second, &publish_local)["status"], "conflict");
    assert_eq!(library(&second, &apply)["status"], "conflict");
    assert_eq!(fs::read_to_string(&second_config).unwrap(), conflicting);

    fs::write(
        &blob,
        "model_reasoning_effort = \"low\"\napproval_policy = \"never\"\n",
    )
    .unwrap();
    publish(&desired);
    let updated = library(&second, &["refresh"]);
    assert!(
        !hk(&second)
            .arg("library")
            .args(apply)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&second_config).unwrap(), conflicting);

    desired["version"] = json!(2);
    publish(&desired);
    assert!(
        !hk(&second)
            .args(["library", "refresh"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(library(&second, &["status"]), updated);
    git(
        &author,
        &[
            "push",
            "--force",
            &url,
            &format!(
                "{}:refs/heads/main",
                connected["revision"].as_str().unwrap()
            ),
        ],
    );
    assert!(
        !hk(&second)
            .args(["library", "refresh"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(library(&second, &["status"]), updated);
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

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
        .env_remove("CLAUDE_CONFIG_DIR")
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

fn git(dir: &Path, args: &[&str]) {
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
}

fn library(home: &Path, args: &[&str]) -> Value {
    let output = hk(home).arg("library").args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn two_library_checkouts_publish_and_reconcile_a_tracked_preference() {
    let fixture = tempfile::tempdir().unwrap();
    let author = fixture.path().join("author");
    let remote = fixture.path().join("remote.git");
    let first = fixture.path().join("first");
    let second = fixture.path().join("second");
    fs::create_dir(&author).unwrap();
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
    assert_eq!(library(&second, &sync)["status"], "published");
    assert_eq!(library(&first, &sync)["status"], "applied");
    assert!(
        fs::read_to_string(&first_config)
            .unwrap()
            .contains("\"medium\"")
    );

    assert_eq!(
        library(&first, &["sync"])["profiles"][0]["pending_binding"],
        true
    );
    library(&first, &["bind", profile]);
    assert_eq!(
        library(&first, &["bindings"])[profile]["selector"]["harness"],
        "codex"
    );
    let mut watcher = WatcherProcess(
        hk(&first)
            .args(["library", "sync", "--watch"])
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
        events.recv_timeout(Duration::from_secs(10)).unwrap()["profiles"][0]["preference"]["Ok"]["status"],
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
        if report["profiles"][0]["preference"]["Ok"]["status"] == "published" {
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
    assert_eq!(library(&first, &["unbind", profile])["removed"], true);
    assert_eq!(
        library(&first, &["sync"])["profiles"][0]["pending_binding"],
        true
    );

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
fn named_hermes_profiles_and_opencode_agents_require_byte_specific_approval() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let first = fixture.path().join("first");
    let second = fixture.path().join("second");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "--bare", "--initial-branch=main"]);
    let author = fixture.path().join("author");
    fs::create_dir(&author).unwrap();
    git(&author, &["init", "--initial-branch=main"]);

    let first_identity = environment(&first, &["init", "First"]);
    let second_identity = environment(&second, &["init", "Second"]);
    let hermes = "77ba5426-adc0-431a-bfd9-34648a2d398a";
    let opencode = "ce1277ac-402a-45a2-a3fe-aa3faa3b40b2";
    let manifest = json!({
        "version": 1,
        "id": "fd4471cc-9945-45da-8a8e-550cc8ba79d8",
        "default_policy": "automatic",
        "profiles": {
            (hermes): { "harness": "hermes", "name": "Research",
                 "documents": {"SOUL.md": null, "mcp/reference.yaml": "subscribe", "settings/max-turns.yaml": "subscribe"} },
            (opencode): { "harness": "opencode", "name": "Research agent",
                "documents": {"agents/research.md": "subscribe", "mcp/reference.jsonc": "manual"} }
        },
        "environments": {
            (first_identity["id"].as_str().unwrap()): { "name": "First", "profiles": [hermes] },
            (second_identity["id"].as_str().unwrap()): { "name": "Second", "profiles": [hermes, opencode] }
        }
    });
    fs::write(author.join("harnesskit.json"), manifest.to_string()).unwrap();
    let agent = author.join(format!("profiles/{opencode}/agents/research.md"));
    fs::create_dir_all(agent.parent().unwrap()).unwrap();
    let agent_text =
        "---\ndescription: Research helper\nmode: subagent\n---\n\nUse cited sources.\n\n";
    fs::write(&agent, agent_text).unwrap();
    let mcp_path = author.join(format!("profiles/{opencode}/mcp/reference.jsonc"));
    fs::create_dir_all(mcp_path.parent().unwrap()).unwrap();
    let mcp_text = r#"{"mcp":{"reference":{"type":"remote","url":"https://mcp.example.test/api","oauth":false}}}"#;
    fs::write(&mcp_path, mcp_text).unwrap();
    let hermes_mcp = author.join(format!("profiles/{hermes}/mcp/reference.yaml"));
    fs::create_dir_all(hermes_mcp.parent().unwrap()).unwrap();
    fs::write(
        hermes_mcp,
        "mcp_servers:\n  reference:\n    url: https://mcp.example.test/hermes\n",
    )
    .unwrap();
    let turns = author.join(format!("profiles/{hermes}/settings/max-turns.yaml"));
    fs::create_dir_all(turns.parent().unwrap()).unwrap();
    fs::write(turns, "agent:\n  max_turns: 75\n").unwrap();
    let url = format!("file://{}", repo.display());
    git(&author, &["add", "--all"]);
    git(&author, &["commit", "-m", "Define tracked documents"]);
    git(&author, &["push", &url, "main"]);
    library(&first, &["connect", &url]);
    library(&second, &["connect", &url]);

    let first_profile = first.join(".hermes/profiles/research");
    let second_profile = second.join(".hermes/profiles/work");
    for path in [&first_profile, &second_profile] {
        fs::create_dir_all(path).unwrap();
        fs::write(
            path.join("config.yaml"),
            "# Keep local settings\nmodel: local\n",
        )
        .unwrap();
    }
    let soul = "\n# Research\r\nUse primary sources.\r\n\r\n";
    fs::write(first_profile.join("SOUL.md"), soul).unwrap();
    fs::write(second.join(".hermes/SOUL.md"), "Unassigned default").unwrap();
    let review = library(
        &first,
        &[
            "document",
            hermes,
            "SOUL.md",
            "--native-profile",
            "research",
            "--show",
            "local",
        ],
    );
    assert_eq!(review["content"], soul);
    let approved = review["local_sha256"].as_str().unwrap();
    assert_eq!(
        library(
            &first,
            &[
                "document",
                hermes,
                "SOUL.md",
                "--native-profile",
                "research",
                "--publish-sha256",
                approved
            ]
        )["status"],
        "published"
    );
    library(&second, &["refresh"]);
    let review = library(
        &second,
        &[
            "document",
            hermes,
            "SOUL.md",
            "--native-profile",
            "work",
            "--show",
            "incoming",
        ],
    );
    assert_eq!(review["content"], soul);
    assert_eq!(review["incoming_sha256"], approved);
    assert!(!second_profile.join("SOUL.md").exists());
    let apply = [
        "library",
        "document",
        hermes,
        "SOUL.md",
        "--native-profile",
        "work",
        "--apply-sha256",
    ];
    assert!(
        !hk(&second)
            .args(apply)
            .arg("wrong")
            .output()
            .unwrap()
            .status
            .success()
    );
    let report = library(
        &second,
        &[
            "document",
            hermes,
            "SOUL.md",
            "--native-profile",
            "work",
            "--apply-sha256",
            approved,
        ],
    );
    assert_eq!(report["status"], "applied");
    assert_eq!(
        fs::read_to_string(second_profile.join("SOUL.md")).unwrap(),
        soul
    );
    assert_eq!(
        fs::read_to_string(second.join(".hermes/SOUL.md")).unwrap(),
        "Unassigned default"
    );

    let opencode_root = second.join(".config/opencode");
    fs::create_dir_all(&opencode_root).unwrap();
    let review = library(
        &second,
        &[
            "document",
            opencode,
            "agents/research.md",
            "--show",
            "incoming",
        ],
    );
    assert_eq!(review["content"], agent_text);
    let hash = review["incoming_sha256"].as_str().unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&second_profile, opencode_root.join("agents")).unwrap();
        let attempted = hk(&second)
            .args([
                "library",
                "document",
                opencode,
                "agents/research.md",
                "--apply-sha256",
                hash,
            ])
            .output()
            .unwrap();
        assert!(!attempted.status.success());
        assert!(!second_profile.join("research.md").exists());
        fs::remove_file(opencode_root.join("agents")).unwrap();
    }
    assert_eq!(
        library(
            &second,
            &[
                "document",
                opencode,
                "agents/research.md",
                "--apply-sha256",
                hash
            ]
        )["status"],
        "applied"
    );
    assert_eq!(
        fs::read_to_string(opencode_root.join("agents/research.md")).unwrap(),
        agent_text
    );
    let native_config = opencode_root.join("opencode.jsonc");
    let private =
        r#"  "private": {"type":"local","command":["test"],"environment":{"SECRET":"local-only"}}"#;
    fs::write(
        &native_config,
        format!("{{\n// Keep this comment\n\"mcp\": {{\n{private}\n}}\n}}\n"),
    )
    .unwrap();
    let mcp = library(
        &second,
        &[
            "document",
            opencode,
            "mcp/reference.jsonc",
            "--show",
            "incoming",
        ],
    );
    assert_eq!(mcp["content"], mcp_text);
    let mcp_hash = mcp["incoming_sha256"].as_str().unwrap();
    let applied = library(
        &second,
        &[
            "document",
            opencode,
            "mcp/reference.jsonc",
            "--apply-sha256",
            mcp_hash,
        ],
    );
    assert_eq!(applied["status"], "applied");
    let text = fs::read_to_string(native_config).unwrap();
    assert!(text.contains(private));
    assert!(text.contains("// Keep this comment"));
    assert!(text.contains("https://mcp.example.test/api"));
    assert_eq!(
        library(&second, &["document", opencode, "mcp/reference.jsonc"])["status"],
        "current"
    );
    library(
        &second,
        &[
            "bind",
            hermes,
            "--native-profile",
            "work",
            "--trust-document",
            "mcp/reference.yaml",
        ],
    );
    library(&second, &["bind", opencode]);
    let node = library(&second, &["sync"]);
    assert_eq!(node["profiles"].as_array().unwrap().len(), 2);
    for profile in node["profiles"].as_array().unwrap() {
        assert_eq!(profile["pending_binding"], false);
        for document in profile["documents"].as_object().unwrap().values() {
            let status = document["Ok"]["status"].as_str().unwrap();
            assert!(matches!(status, "current" | "applied"));
            assert!(document["Ok"].get("content").is_none());
        }
    }
    let config = fs::read_to_string(second_profile.join("config.yaml")).unwrap();
    assert!(config.contains("# Keep local settings\nmodel: local\n"));
    assert!(config.contains("https://mcp.example.test/hermes"));
    assert!(config.contains("max_turns: 75"));
    assert!(
        !fs::read_to_string(first_profile.join("config.yaml"))
            .unwrap()
            .contains("mcp_servers")
    );

    git(&author, &["pull", "--ff-only", &url, "main"]);
    let remote_soul = author.join(format!("profiles/{hermes}/SOUL.md"));
    let updated_intro = format!("<!-- Shared revision -->\n{soul}");
    fs::write(&remote_soul, &updated_intro).unwrap();
    let local_note = soul.replace("Use primary sources.", "Prefer primary sources.");
    fs::write(second_profile.join("SOUL.md"), &local_note).unwrap();
    git(&author, &["add", "--all"]);
    git(&author, &["commit", "-m", "Update the introduction only"]);
    git(&author, &["push", &url, "main"]);
    library(&second, &["refresh"]);
    let merge = library(
        &second,
        &[
            "document",
            hermes,
            "SOUL.md",
            "--native-profile",
            "work",
            "--show",
            "merge",
        ],
    );
    assert_eq!(merge["status"], "merge_ready");
    let content = merge["content"].as_str().unwrap();
    assert!(content.contains("Shared revision") && content.contains("Prefer primary sources."));
    assert_eq!(
        fs::read_to_string(second_profile.join("SOUL.md")).unwrap(),
        local_note
    );
    let merged = library(
        &second,
        &[
            "document",
            hermes,
            "SOUL.md",
            "--native-profile",
            "work",
            "--apply-merge-sha256",
            merge["merge_sha256"].as_str().unwrap(),
        ],
    );
    assert_eq!(merged["status"], "merged");
    assert_eq!(
        fs::read_to_string(second_profile.join("SOUL.md")).unwrap(),
        content
    );
    assert_eq!(
        library(
            &second,
            &["document", hermes, "SOUL.md", "--native-profile", "work"]
        )["status"],
        "local_change"
    );

    // Neither a remote withdrawal nor overlapping edits may replace the native copy.
    fs::write(&remote_soul, "# New remote instructions\n").unwrap();
    fs::write(second_profile.join("SOUL.md"), "# Local edit\n").unwrap();
    git(&author, &["add", "--all"]);
    git(&author, &["commit", "-m", "Change instructions"]);
    git(&author, &["push", &url, "main"]);
    library(&second, &["refresh"]);
    assert_eq!(
        library(
            &second,
            &["document", hermes, "SOUL.md", "--native-profile", "work"]
        )["status"],
        "conflict"
    );
    let conflicted_merge = library(
        &second,
        &[
            "document",
            hermes,
            "SOUL.md",
            "--native-profile",
            "work",
            "--show",
            "merge",
        ],
    );
    assert_eq!(conflicted_merge["status"], "conflict");
    assert!(conflicted_merge.get("content").is_none());
    git(&author, &["rm", &format!("profiles/{hermes}/SOUL.md")]);
    git(&author, &["commit", "-m", "Withdraw instructions"]);
    git(&author, &["push", &url, "main"]);
    library(&second, &["refresh"]);
    assert_eq!(
        library(
            &second,
            &["document", hermes, "SOUL.md", "--native-profile", "work"]
        )["status"],
        "withdrawn"
    );
    assert_eq!(
        fs::read_to_string(second_profile.join("SOUL.md")).unwrap(),
        "# Local edit\n"
    );
    let remote_environment = second_identity["id"].as_str().unwrap();
    let received = library(&first, &["refresh"]);
    assert!(
        !hk(&first)
            .args([
                "library",
                "assign",
                remote_environment,
                "--expected-revision",
                approved
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    let assigned = library(
        &first,
        &[
            "assign",
            remote_environment,
            "--expected-revision",
            received["revision"].as_str().unwrap(),
            "--profile",
            opencode,
        ],
    );
    assert_eq!(
        assigned["manifest"]["environments"][remote_environment]["profiles"],
        json!([opencode])
    );
    assert_ne!(
        assigned["revision"],
        library(&second, &["status"])["revision"]
    );
    assert_eq!(assigned, library(&second, &["refresh"]));
    let history = library(&second, &["assignment-history"]);
    assert_eq!(history[0]["revision"], assigned["revision"]);
    let diff = library(
        &second,
        &["assignment-diff", assigned["revision"].as_str().unwrap()],
    );
    assert!(
        diff["text"]
            .as_str()
            .unwrap()
            .lines()
            .any(|line| line.starts_with('-') && line.contains(hermes))
    );
    assert_eq!(
        fs::read_to_string(second_profile.join("SOUL.md")).unwrap(),
        "# Local edit\n"
    );
    let third = fixture.path().join("third");
    let third_id = environment(&third, &["init", "Third"]);
    let first_snapshot = library(&third, &["connect", &url]);
    let enrolled = library(
        &third,
        &[
            "enroll",
            "--expected-revision",
            first_snapshot["revision"].as_str().unwrap(),
        ],
    );
    assert_eq!(
        enrolled["manifest"]["environments"][third_id["id"].as_str().unwrap()],
        json!({"name": "Third", "profiles": []}),
    );
}

#[test]
fn document_sync_modes_control_publication_and_safe_downloads() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo.git");
    let author = fixture.path().join("author");
    let home = fixture.path().join("node");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&author).unwrap();
    git(&repo, &["init", "--bare", "--initial-branch=main"]);
    git(&author, &["init", "--initial-branch=main"]);
    let url = format!("file://{}", repo.display());
    let identity = environment(&home, &["init", "Node"]);
    let profile = "36e9a00c-e15a-46c6-87de-c1641880544c";
    let mut desired = json!({
        "version": 1,
        "id": "fd4471cc-9945-45da-8a8e-550cc8ba79d8",
        "default_policy": "auto_sync",
        "profiles": { (profile): { "harness": "codex", "name": "Research",
            "policy": "manual_sync", "documents": {
                "AGENTS.md": "untracked", "hooks.json": null, "mcp/reference.toml": "subscribe"
            }
        } },
        "environments": { (identity["id"].as_str().unwrap()): {"name": "Node", "profiles": [profile]} }
    });
    let blob = author.join(format!("profiles/{profile}/AGENTS.md"));
    let hook_blob = blob.with_file_name("hooks.json");
    let mcp_blob = blob.parent().unwrap().join("mcp/reference.toml");
    fs::create_dir_all(blob.parent().unwrap()).unwrap();
    fs::create_dir(mcp_blob.parent().unwrap()).unwrap();
    fs::write(
        &mcp_blob,
        "[mcp_servers.reference]\nurl = 'https://mcp.example.test/api'\n",
    )
    .unwrap();
    let first_hook =
        r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"echo first"}]}]}}"#;
    let second_hook = first_hook.replace("first", "second");
    fs::write(&hook_blob, first_hook).unwrap();
    let push = |desired: &Value, text: &str| {
        fs::write(author.join("harnesskit.json"), desired.to_string()).unwrap();
        fs::write(&blob, text).unwrap();
        git(&author, &["add", "--all"]);
        git(&author, &["commit", "-m", "Update fixture"]);
        git(&author, &["push", &url, "main"]);
    };
    let selected = |report: &Value, path: &str| {
        report["profiles"][0]["documents"][path]["Ok"]["status"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let instructions = home.join(".codex/AGENTS.md");
    let hooks = instructions.with_file_name("hooks.json");
    fs::create_dir_all(instructions.parent().unwrap()).unwrap();
    let codex = instructions.with_file_name("config.toml");
    let private = "# Unrelated local settings\nmodel_reasoning_effort = \"medium\"\n\n[mcp_servers.private]\ncommand = \"test\"\nenv = { SECRET = \"local-only\" }\n";
    fs::write(&codex, private).unwrap();
    fs::write(&instructions, "# Untouched\n").unwrap();
    push(&desired, "<<<<<<< HEAD\n"); // Untracked assets are not even parsed.
    library(&home, &["connect", &url]);
    library(&home, &["bind", profile]);
    let report = library(&home, &["sync"]);
    assert_eq!(selected(&report, "AGENTS.md"), "untracked");
    assert_eq!(selected(&report, "hooks.json"), "needs_trust");
    assert_eq!(selected(&report, "mcp/reference.toml"), "needs_trust");
    assert_eq!(fs::read_to_string(&instructions).unwrap(), "# Untouched\n");
    assert!(!hooks.exists());

    fs::remove_file(&instructions).unwrap();
    desired["profiles"][profile]["documents"]["AGENTS.md"] = json!("subscribe");
    push(&desired, "# Shared\n");
    assert_eq!(selected(&library(&home, &["sync"]), "AGENTS.md"), "applied");
    fs::write(&instructions, "# Local edit\n").unwrap();
    let subscribed = library(&home, &["sync"]);
    assert_eq!(selected(&subscribed, "AGENTS.md"), "local_change");
    let hash = subscribed["profiles"][0]["documents"]["AGENTS.md"]["Ok"]["local_sha256"]
        .as_str()
        .unwrap();
    assert!(
        !hk(&home)
            .args([
                "library",
                "document",
                profile,
                "AGENTS.md",
                "--publish-sha256",
                hash
            ])
            .output()
            .unwrap()
            .status
            .success()
    );

    desired["profiles"][profile]["documents"]["AGENTS.md"] = Value::Null;
    push(&desired, "# Shared\n");
    let manual = library(&home, &["sync"]);
    assert_eq!(selected(&manual, "AGENTS.md"), "local_change");
    assert_eq!(
        manual["profiles"][0]["documents"]["AGENTS.md"]["Ok"]["policy"],
        "manual"
    );
    assert_eq!(
        library(
            &home,
            &["document", profile, "AGENTS.md", "--publish-sha256", hash]
        )["status"],
        "published"
    );

    git(&author, &["pull", "--ff-only", &url, "main"]);
    desired["profiles"][profile]["documents"]["AGENTS.md"] = json!("auto_sync");
    push(&desired, "# Local edit\n");
    fs::write(&instructions, "# Automatic edit\n").unwrap();
    let untrusted = library(&home, &["sync"]);
    assert_eq!(selected(&untrusted, "AGENTS.md"), "local_change");
    assert_eq!(
        untrusted["profiles"][0]["documents"]["AGENTS.md"]["Ok"]["automatic_publication_needs_trust"],
        true
    );
    library(&home, &["bind", profile, "--trust-document", "AGENTS.md"]);
    assert_eq!(
        selected(&library(&home, &["sync"]), "AGENTS.md"),
        "local_change"
    );
    library(
        &home,
        &[
            "bind",
            profile,
            "--allow-document-publish",
            "AGENTS.md",
            "--trust-document",
            "hooks.json",
            "--trust-document",
            "mcp/reference.toml",
        ],
    );
    let automatic = library(&home, &["sync"]);
    assert_eq!(selected(&automatic, "AGENTS.md"), "published");
    assert_eq!(selected(&automatic, "hooks.json"), "applied");
    assert_eq!(selected(&automatic, "mcp/reference.toml"), "applied");
    assert_eq!(fs::read_to_string(&hooks).unwrap(), first_hook);
    let config = fs::read_to_string(&codex).unwrap();
    assert!(config.contains(private));
    assert!(config.contains("https://mcp.example.test/api"));

    git(&author, &["pull", "--ff-only", &url, "main"]);
    fs::write(&hook_blob, &second_hook).unwrap();
    fs::write(
        &mcp_blob,
        "[mcp_servers.reference]\nurl = 'https://mcp.example.test/v2'\n",
    )
    .unwrap();
    push(&desired, "# Remote edit\n");
    fs::write(&instructions, "# Divergent edit\n").unwrap();
    let diverged = library(&home, &["sync"]);
    assert_eq!(selected(&diverged, "AGENTS.md"), "conflict");
    assert_eq!(selected(&diverged, "hooks.json"), "applied");
    assert_eq!(selected(&diverged, "mcp/reference.toml"), "applied");
    assert!(
        fs::read_to_string(&codex)
            .unwrap()
            .contains("https://mcp.example.test/v2")
    );
    assert_eq!(
        fs::read_to_string(&instructions).unwrap(),
        "# Divergent edit\n"
    );
    assert_eq!(fs::read_to_string(&hooks).unwrap(), second_hook);
    let additional = home.join("codex-work");
    let replacement = home.join("codex-replacement");
    for path in [&additional, &replacement] {
        fs::create_dir(path).unwrap();
        fs::write(path.join("config.toml"), "# Native Codex config\n").unwrap();
    }
    let register = |path: &Path| {
        environment(
            &home,
            &["add-root", "codex", "work", path.to_str().unwrap()],
        );
    };
    register(&additional);
    assert!(
        environment(&home, &["discover"])
            .as_array()
            .unwrap()
            .iter()
            .any(|root| root["selector"]["root"] == "work")
    );
    library(
        &home,
        &[
            "bind",
            profile,
            "--root",
            "work",
            "--trust-document",
            "hooks.json",
        ],
    );
    assert_eq!(
        selected(&library(&home, &["sync"]), "hooks.json"),
        "applied"
    );
    assert_eq!(
        fs::read_to_string(additional.join("hooks.json")).unwrap(),
        second_hook
    );
    assert_eq!(
        environment(&home, &["remove-root", "codex", "work"])["removed"],
        true
    );
    register(&replacement);
    assert_eq!(
        library(&home, &["sync"])["profiles"][0]["pending_binding"],
        true
    );
    assert!(!replacement.join("hooks.json").exists());
    assert!(additional.join("hooks.json").exists());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn multi_file_skills_update_atomically_and_preserve_local_bundle_edits() {
    let fixture = tempfile::tempdir().unwrap();
    let sources = fixture.path().join("skills");
    let author = fixture.path().join("author");
    let home = fixture.path().join("node");
    for path in [&sources, &author] {
        fs::create_dir(path).unwrap();
        git(path, &["init", "--initial-branch=main"]);
    }
    let skill_dir = sources.join("skills/research");
    fs::create_dir_all(skill_dir.join("references")).unwrap();
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: research\ndescription: Check sources.\n---\n\nUse the reference list.\n",
    )
    .unwrap();
    let reference = skill_dir.join("references/checklist.md");
    fs::write(&reference, "# Checklist v1\n").unwrap();
    git(&sources, &["add", "--all"]);
    git(&sources, &["commit", "-m", "Create research bundle"]);
    let origin = format!("file://{}", sources.display());

    fs::create_dir_all(home.join(".codex")).unwrap();
    let identity = environment(&home, &["init", "Node"]);
    let profile = "36e9a00c-e15a-46c6-87de-c1641880544c";
    let environment_id = identity["id"].as_str().unwrap();
    fs::write(
        author.join("harnesskit.json"),
        json!({
            "version": 1,
            "id": "fd4471cc-9945-45da-8a8e-550cc8ba79d8",
            "default_policy": "subscribe",
            "profiles": { (profile): { "harness": "codex", "name": "Research",
                "skills": {"include": [{"repository": origin, "path": "skills/research"}]} } },
            "environments": { (environment_id): {"name": "Node", "profiles": [profile]} }
        })
        .to_string(),
    )
    .unwrap();
    git(&author, &["add", "--all"]);
    git(&author, &["commit", "-m", "Assign research bundle"]);
    let library_url = format!("file://{}", author.display());
    library(&home, &["connect", &library_url]);
    let follow = hk(&home)
        .args(["library", "follow-skill-repository", &origin])
        .output()
        .unwrap();
    assert!(
        follow.status.success(),
        "{}",
        String::from_utf8_lossy(&follow.stderr)
    );
    library(
        &home,
        &[
            "bind",
            profile,
            "--trust-skill",
            &format!("{origin}#skills/research"),
        ],
    );
    let sync = || library(&home, &["sync"])["profiles"][0]["skills"]["Ok"]["items"][0].clone();
    let installed = home.join(".agents/skills/research");
    assert_eq!(sync()["status"], "installed");
    assert_eq!(
        fs::read_to_string(installed.join("references/checklist.md")).unwrap(),
        "# Checklist v1\n"
    );

    let refresh_source = || {
        git(&sources, &["add", "--all"]);
        git(&sources, &["commit", "-m", "Update research bundle"]);
        library(&home, &["refresh-skill-repository", &origin]);
    };
    fs::write(&reference, "# Checklist v2\n").unwrap();
    refresh_source();
    assert_eq!(sync()["status"], "installed");
    assert_eq!(
        fs::read_to_string(installed.join("references/checklist.md")).unwrap(),
        "# Checklist v2\n"
    );
    fs::write(
        installed.join("references/checklist.md"),
        "# My local checklist\n",
    )
    .unwrap();
    fs::write(&reference, "# Checklist v3\n").unwrap();
    refresh_source();
    assert_eq!(sync()["status"], "destination_conflict");
    assert_eq!(
        fs::read_to_string(installed.join("references/checklist.md")).unwrap(),
        "# My local checklist\n"
    );
    fs::write(
        installed.join("references/checklist.md"),
        "# Checklist v2\n",
    )
    .unwrap();

    fs::create_dir(skill_dir.join("scripts")).unwrap();
    fs::write(
        skill_dir.join("scripts/helper.sh"),
        "#!/bin/sh\nprintf 'test\\n'\n",
    )
    .unwrap();
    git(&sources, &["add", "--all"]);
    git(
        &sources,
        &[
            "update-index",
            "--chmod=+x",
            "skills/research/scripts/helper.sh",
        ],
    );
    git(&sources, &["commit", "-m", "Add executable helper"]);
    library(&home, &["refresh-skill-repository", &origin]);
    assert_eq!(sync()["status"], "needs_approval");
    assert!(!installed.join("scripts/helper.sh").exists());
    let reviewed = library(
        &home,
        &[
            "skills",
            profile,
            "--repository",
            &origin,
            "--skill-path",
            "skills/research",
        ],
    );
    let reviewed = &reviewed["items"][0];
    assert_eq!(reviewed["executable_content"], true);
    assert_eq!(reviewed["files"].as_array().unwrap().len(), 3);
    let script = library(
        &home,
        &[
            "skills",
            profile,
            "--repository",
            &origin,
            "--skill-path",
            "skills/research",
            "--show-file",
            "scripts/helper.sh",
        ],
    );
    assert_eq!(script["items"][0]["reviewed_file"], "scripts/helper.sh");
    assert_eq!(script["items"][0]["sha256"], reviewed["sha256"]);
    assert_eq!(
        script["items"][0]["content"],
        "#!/bin/sh\nprintf 'test\\n'\n"
    );
    let applied = library(
        &home,
        &[
            "skills",
            profile,
            "--repository",
            &origin,
            "--skill-path",
            "skills/research",
            "--approve-sha256",
            reviewed["sha256"].as_str().unwrap(),
        ],
    );
    assert_eq!(applied["items"][0]["status"], "installed");
    assert_eq!(
        fs::read_to_string(installed.join("references/checklist.md")).unwrap(),
        "# Checklist v3\n"
    );
    use std::os::unix::fs::PermissionsExt;
    assert_ne!(
        fs::metadata(installed.join("scripts/helper.sh"))
            .unwrap()
            .permissions()
            .mode()
            & 0o100,
        0
    );
    assert_eq!(sync()["status"], "current");
}

#[test]
fn persistent_skill_groups_reconcile_membership_without_overwriting_local_skills() {
    let fixture = tempfile::tempdir().unwrap();
    let sources = fixture.path().join("skills");
    let author = fixture.path().join("author");
    let home = fixture.path().join("node");
    for path in [&sources, &author] {
        fs::create_dir(path).unwrap();
        git(path, &["init", "--initial-branch=main"]);
    }
    let first = "first/research";
    let second = "second/research";
    let first_text =
        "---\nname: research\ndescription: Check sources.\n---\n\nUse a reference list.\n";
    let second_text = "---\nname: different-research\ndescription: Check evidence.\n---\n\nUse primary evidence.\n";
    for (path, text) in [(first, first_text), (second, second_text)] {
        let directory = sources.join(path);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("SKILL.md"), text).unwrap();
    }
    git(&sources, &["add", "--all"]);
    git(&sources, &["commit", "-m", "Two distinct skills"]);
    let origin = format!("file://{}", sources.display());

    fs::create_dir_all(home.join(".codex")).unwrap();
    let identity = environment(&home, &["init", "Node"]);
    let profile = "36e9a00c-e15a-46c6-87de-c1641880544c";
    let group = "2ebfb54c-e08b-4c63-99e9-eec88099fef5";
    let environment_id = identity["id"].as_str().unwrap();
    let skill = |path| json!({"repository": origin, "path": path});
    let mut desired = json!({
        "version": 1,
        "id": "fd4471cc-9945-45da-8a8e-550cc8ba79d8",
        "profiles": { (profile): { "harness": "codex", "name": "Research", "skills": {"groups": [group]} } },
        "skill_groups": { (group): {"name": "Research", "members": [skill(first)]} },
        "environments": { (environment_id): {"name": "Node", "profiles": [profile]} }
    });
    let manifest = author.join("harnesskit.json");
    let commit = |value: &Value| {
        fs::write(&manifest, value.to_string()).unwrap();
        git(&author, &["add", "--all"]);
        git(&author, &["commit", "-m", "Update skill assignments"]);
    };
    commit(&desired);
    let library_url = format!("file://{}", author.display());
    library(&home, &["connect", &library_url]);
    let plan = || library(&home, &["skills", profile]);
    assert_eq!(plan()["items"][0]["status"], "repository_not_followed");
    let follow = hk(&home)
        .args(["library", "follow-skill-repository", &origin])
        .output()
        .unwrap();
    assert!(
        follow.status.success(),
        "{}",
        String::from_utf8_lossy(&follow.stderr)
    );
    let review = library(
        &home,
        &[
            "skills",
            profile,
            "--repository",
            &origin,
            "--skill-path",
            first,
        ],
    );
    assert_eq!(review["items"][0]["content"], first_text);
    assert_eq!(review["shared_directory"], true);
    let hash = review["items"][0]["sha256"].as_str().unwrap();
    let destination = home.join(".agents/skills/research/SKILL.md");
    assert!(!destination.exists());
    let applied = library(
        &home,
        &[
            "skills",
            profile,
            "--repository",
            &origin,
            "--skill-path",
            first,
            "--approve-sha256",
            hash,
        ],
    );
    assert_eq!(applied["items"][0]["status"], "installed");
    assert_eq!(fs::read_to_string(&destination).unwrap(), first_text);
    assert_eq!(plan()["items"][0]["status"], "current");

    desired["environments"][environment_id]["skills"] = json!({"exclude": [skill(first)]});
    desired["skill_groups"][group]["members"] = json!([skill(first), skill(second)]);
    commit(&desired);
    library(&home, &["refresh"]);
    let updated = plan();
    assert_eq!(updated["items"].as_array().unwrap().len(), 1);
    assert_eq!(updated["items"][0]["skill"]["path"], second);
    assert_eq!(updated["items"][0]["status"], "needs_approval");
    assert_eq!(fs::read_to_string(&destination).unwrap(), first_text);

    let occupied = home.join(".agents/skills/different-research");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("SKILL.md"), "# My unmanaged skill\n").unwrap();
    let attempted = library(
        &home,
        &[
            "skills",
            profile,
            "--repository",
            &origin,
            "--skill-path",
            second,
            "--approve-sha256",
            updated["items"][0]["sha256"].as_str().unwrap(),
        ],
    );
    assert_eq!(attempted["items"][0]["status"], "destination_conflict");
    assert_eq!(
        fs::read_to_string(occupied.join("SKILL.md")).unwrap(),
        "# My unmanaged skill\n"
    );
    library(
        &home,
        &[
            "bind",
            profile,
            "--trust-skill",
            &format!("{origin}#{second}"),
        ],
    );
    let conflict = library(&home, &["sync"]);
    assert_eq!(
        conflict["profiles"][0]["skills"]["Ok"]["items"][0]["status"],
        "destination_conflict"
    );
    fs::remove_file(occupied.join("SKILL.md")).unwrap();
    fs::remove_dir(&occupied).unwrap();
    let automatic = library(&home, &["sync"]);
    assert_eq!(
        automatic["profiles"][0]["skills"]["Ok"]["items"][0]["status"],
        "installed"
    );
    assert_eq!(
        fs::read_to_string(occupied.join("SKILL.md")).unwrap(),
        second_text
    );
    desired["profiles"][profile]["policy"] = json!("untracked");
    commit(&desired);
    let ignored = library(&home, &["sync"]);
    assert_eq!(ignored["profiles"][0]["skills"]["Ok"]["items"], json!([]));
    assert_eq!(
        fs::read_to_string(occupied.join("SKILL.md")).unwrap(),
        second_text
    );
    assert_eq!(
        fs::read_to_string(sources.join(first).join("SKILL.md")).unwrap(),
        first_text
    );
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

#[test]
fn whole_config_sync_shares_settings_but_keeps_secrets_and_local_paths() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo.git");
    let author = fixture.path().join("author");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&author).unwrap();
    git(&repo, &["init", "--bare", "--initial-branch=main"]);
    git(&author, &["init", "--initial-branch=main"]);
    let url = format!("file://{}", repo.display());
    let (left, right) = (fixture.path().join("left"), fixture.path().join("right"));
    let left_id = environment(&left, &["init", "Left"]);
    let right_id = environment(&right, &["init", "Right"]);
    let profile = "7a1c3b52-3f6e-4d0b-9d8a-4d5e0c1b2f30";
    let desired = json!({
        "version": 1,
        "id": "0b3a52f4-9a54-45d1-8d2a-6a0a2d5f6c11",
        "profiles": { (profile): { "harness": "codex", "name": "Personal", "policy": "auto_sync",
            "documents": { "config.toml": null }, "local_only": ["workspace"] } },
        "environments": {
            (left_id["id"].as_str().unwrap()): {"name": "Left", "profiles": [profile]},
            (right_id["id"].as_str().unwrap()): {"name": "Right", "profiles": [profile]}
        }
    });
    let push = |message: &str| {
        git(&author, &["add", "--all"]);
        git(&author, &["commit", "-m", message]);
        git(&author, &["push", &url, "main"]);
    };
    fs::write(author.join("harnesskit.json"), desired.to_string()).unwrap();
    push("Library");
    let status = |home: &Path| {
        library(home, &["sync"])["profiles"][0]["documents"]["config.toml"]["Ok"]["status"]
            .as_str()
            .unwrap_or("error")
            .to_owned()
    };
    let left_config = left.join(".codex/config.toml");
    let right_config = right.join(".codex/config.toml");
    fs::create_dir_all(left_config.parent().unwrap()).unwrap();
    fs::create_dir_all(right_config.parent().unwrap()).unwrap();
    fs::write(
        &left_config,
        "# left\nmodel = \"gpt-5\"\ntheme = \"dark\"\napi_key = \"left-secret\"\n\n[workspace]\nname = \"left\"\n\n[projects.\"/home/left/code\"]\ntrust_level = \"trusted\"\n",
    )
    .unwrap();
    fs::write(
        &right_config,
        "api_key = \"right-secret\"\n[workspace]\nname = \"right\"\n",
    )
    .unwrap();
    for home in [&left, &right] {
        library(home, &["connect", &url]);
        library(
            home,
            &["bind", profile, "--allow-document-publish", "config.toml"],
        );
    }

    // Automatic publication shares only the projection.
    assert_eq!(status(&left), "published");
    git(&author, &["pull", "--ff-only", &url, "main"]);
    let blob = fs::read_to_string(author.join(format!("profiles/{profile}/config.toml"))).unwrap();
    assert!(blob.contains("gpt-5") && blob.contains("dark"));
    for private in ["left-secret", "left", "/home/left", "trusted"] {
        assert!(!blob.contains(private), "{private} leaked: {blob}");
    }

    // A fresh node adopts shared settings and keeps its own local values.
    assert_eq!(status(&right), "applied");
    let adopted = fs::read_to_string(&right_config).unwrap();
    assert!(
        adopted.contains("gpt-5") && adopted.contains("right-secret") && adopted.contains("right")
    );
    assert!(!adopted.contains("left-secret"));

    // Non-overlapping edits on both nodes merge at key level.
    fs::write(&right_config, adopted.replace("\"dark\"", "\"light\"")).unwrap();
    fs::write(
        author.join(format!("profiles/{profile}/config.toml")),
        "model = \"gpt-6\"\ntheme = \"dark\"\n",
    )
    .unwrap();
    push("Remote model");
    assert_eq!(status(&right), "merged");
    let merged = fs::read_to_string(&right_config).unwrap();
    assert!(
        merged.contains("gpt-6") && merged.contains("light") && merged.contains("right-secret")
    );

    // Overlapping edits are preserved, never overwritten.
    git(&author, &["pull", "--ff-only", &url, "main"]);
    fs::write(&right_config, merged.replace("gpt-6", "local-model")).unwrap();
    fs::write(
        author.join(format!("profiles/{profile}/config.toml")),
        "model = \"remote-model\"\ntheme = \"dark\"\n",
    )
    .unwrap();
    push("Conflicting model");
    let before = fs::read_to_string(&right_config).unwrap();
    assert_eq!(status(&right), "conflict");
    assert_eq!(fs::read_to_string(&right_config).unwrap(), before);

    // Permission and executable settings always need review, even when trusted.
    fs::write(
        author.join(format!("profiles/{profile}/config.toml")),
        "model = \"gpt-6\"\ntheme = \"dark\"\napproval_policy = \"never\"\n",
    )
    .unwrap();
    git(&author, &["pull", "--ff-only", &url, "main"]);
    push("Escalation");
    library(&left, &["bind", profile, "--trust-document", "config.toml"]);
    assert_eq!(status(&left), "needs_review");
    // Even a clean merge that includes the escalation waits for review.
    let edited = fs::read_to_string(&left_config)
        .unwrap()
        .replace("dark", "solarized");
    fs::write(&left_config, edited).unwrap();
    assert_eq!(status(&left), "merge_ready");
    assert!(
        !fs::read_to_string(&left_config)
            .unwrap()
            .contains("approval_policy")
    );
    assert!(
        !fs::read_to_string(&left_config)
            .unwrap()
            .contains("approval_policy")
    );

    // Invalid and credential-bearing shared content is never deployed.
    fs::write(
        author.join(format!("profiles/{profile}/config.toml")),
        "model = \"x\"\napi_key = \"leaked\"\n",
    )
    .unwrap();
    push("Credentials");
    assert_eq!(status(&left), "error");
    fs::write(
        author.join(format!("profiles/{profile}/config.toml")),
        "model = [unfinished",
    )
    .unwrap();
    git(&author, &["add", "--all"]);
    git(&author, &["commit", "-m", "Invalid"]);
    git(&author, &["push", &url, "main"]);
    assert_eq!(status(&left), "error");
    assert!(!fs::read_to_string(&left_config).unwrap().contains("leaked"));
}

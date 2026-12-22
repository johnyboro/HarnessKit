use axum::body::Body;
use axum::http::{Request, StatusCode};
use hk_core::{adapter, store::Store};
use hk_web::state::WebState;
use parking_lot::Mutex;
use std::sync::Arc;
use tower::ServiceExt;

// Keep TempDir alive so the database file isn't deleted during the test.
fn test_state() -> (WebState, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let db_path = tmp.path().join("test.db");
    let store = Store::open(&db_path).unwrap();
    // The allowlist's home is a sibling of the fixtures, not the real home:
    // on Windows the OS temp dir lives under the user profile, so fixture
    // paths would otherwise be allowed by the home-prefix check.
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let state = WebState {
        store: Arc::new(Mutex::new(store)),
        adapters: Arc::new(adapter::all_adapters()),
        pending_clones: Default::default(),
        token: None,
        peer_token: None,
        node_token: None,
        allow_remote_owner: false,
        node_name: "test-node".to_string(),
        home,
    };
    (state, tmp)
}

#[tokio::test]
async fn peer_status_is_opt_in_and_the_peer_token_cannot_access_administration() {
    let (mut state, _tmp) = test_state();
    state.token = Some("admin".into());
    let status_path = hk_core::distributed::PEER_STATUS_PATH;
    let app = hk_web::router::build_router(state.clone());
    let response = app
        .oneshot(Request::get(status_path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    state.peer_token = Some("peer-secret".into());
    std::fs::create_dir(state.home.join(".codex")).unwrap();
    hk_core::distributed::EnvironmentIdentity::initialize(
        &state.home.join(".harnesskit"),
        "Fixture",
    )
    .unwrap();
    let app = hk_web::router::build_router(state);
    for (path, token) in [
        (status_path, "admin"),
        ("/api/environment_overview", "peer-secret"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get(path)
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let status =
        tokio::task::spawn_blocking(move || hk_core::distributed::query_peer(&url, "peer-secret"))
            .await
            .unwrap()
            .unwrap();
    server.abort();
    assert_eq!(status.node_name, "test-node");
    assert_eq!(status.environment.unwrap().name, "Fixture");
    assert!(
        status
            .roots
            .iter()
            .any(|root| root.harness == hk_core::distributed::Harness::Codex)
    );
    assert!(status.accepted_revision.is_none() && status.last_sync.is_none());
}

#[tokio::test]
async fn health_returns_ok() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);

    let response = app
        .oneshot(Request::get("/api/health").body(Body::empty()).unwrap())
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn server_info_returns_node_name() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);

    let response = app
        .oneshot(
            Request::post("/api/server_info")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["node_name"], "test-node");
}

#[tokio::test]
async fn environment_overview_uses_local_home_and_requires_the_web_token() {
    let (mut state, _tmp) = test_state();
    state.token = Some("test-token".into());
    let identity = hk_core::distributed::EnvironmentIdentity::initialize(
        &state.home.join(".harnesskit"),
        "Fixture",
    )
    .unwrap();
    let app = hk_web::router::build_router(state);
    let request = || Request::post("/api/environment_overview");
    let rejected = app
        .clone()
        .oneshot(request().body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    let response = app
        .oneshot(
            request()
                .header("authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["local"]["id"], identity.id.to_string());
    assert!(value["library"].is_null());
}

#[tokio::test]
async fn unauthenticated_web_mode_cannot_publish_environment_assignments() {
    let (mut state, _tmp) = test_state();
    state.token = None;
    let response = hk_web::router::build_router(state).oneshot(
        Request::post("/api/update_environment_assignments")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"change":{"expected_revision":"fixture","environment":"00000000-0000-0000-0000-000000000001","profiles":[],"skill_groups":[]}}"#))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn unauthenticated_web_mode_cannot_read_native_document_content() {
    let (mut state, _tmp) = test_state();
    state.token = None;
    let response = hk_web::router::build_router(state).oneshot(
        Request::post("/api/review_library_document")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"request":{"profile":"00000000-0000-0000-0000-000000000001","path":"SOUL.md","root":"default","action":{"kind":"show_local"}}}"#))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn list_extensions_returns_array() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);

    let response = app
        .oneshot(
            Request::post("/api/list_extensions")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn receiving_machine_allows_only_direct_opted_in_owners() {
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    let (mut state, _tmp) = test_state();
    state.token = Some("owner".into());
    state.node_token = Some("node-test".into());
    state.allow_remote_owner = true;
    let app = hk_web::router::build_router(state);
    let call = |token: &str, forwarded: bool, path: &str, body: &str| {
        let mut req = Request::post(format!("/api/{path}"))
            .extension(ConnectInfo(
                "100.88.201.89:8080".parse::<SocketAddr>().unwrap(),
            ))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json");
        if forwarded {
            req = req.header("x-hk-forwarded", "1");
        }
        app.clone()
            .oneshot(req.body(Body::from(body.to_owned())).unwrap())
    };
    let set = "set_remote_access";
    let disabled = r#"{"access":"disabled"}"#;
    assert_eq!(
        call("owner", false, set, disabled).await.unwrap().status(),
        200
    );
    assert_eq!(
        call("owner", false, "get_remote_access", "{}")
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        call("node-test", false, set, disabled)
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        call("owner", true, set, disabled).await.unwrap().status(),
        403
    );
    assert_eq!(
        call("bad", false, set, disabled).await.unwrap().status(),
        401
    );
    assert_eq!(
        call("node-test", false, "server_info", "{}")
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        call("owner", false, set, r#"{"access":"full"}"#)
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn receiving_machine_controls_remote_access() {
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    let (mut state, _tmp) = test_state();
    state.token = Some("owner".into());
    state.node_token = Some("node-test".into());
    let app = hk_web::router::build_router(state);
    let call = |local: bool, path: &str, body: &str| {
        let addr: SocketAddr = if local {
            "127.0.0.1:8000"
        } else {
            "192.0.2.1:8000"
        }
        .parse()
        .unwrap();
        app.clone().oneshot(
            Request::post(format!("/api/{path}"))
                .extension(ConnectInfo(addr))
                .header("authorization", "Bearer owner")
                .header("content-type", "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
    };
    let node = |path: &str| {
        app.clone().oneshot(
            Request::post(format!("/api/{path}"))
                .extension(ConnectInfo("127.0.0.1:8080".parse::<SocketAddr>().unwrap()))
                .header("authorization", "Bearer node-test")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
    };
    assert_eq!(node("server_info").await.unwrap().status(), 200);
    assert_eq!(node("set_remote_access").await.unwrap().status(), 403);
    let set = "set_remote_access";
    let read = r#"{"access":"read_only"}"#;
    assert_eq!(call(true, set, read).await.unwrap().status(), 200);
    assert_eq!(node("library_export").await.unwrap().status(), 204);
    assert_eq!(node("delete_extension").await.unwrap().status(), 403);
    assert_eq!(
        call(false, "server_info", "{}").await.unwrap().status(),
        200
    );
    assert_eq!(
        call(false, "list_extensions", "{}").await.unwrap().status(),
        200
    );
    for path in [
        set,
        "library_import",
        "toggle_extension",
        "add_node",
        "install_update",
        "library_items",
    ] {
        assert_eq!(
            call(false, path, r#"{"request":{"kind":"sync"}}"#)
                .await
                .unwrap()
                .status(),
            403,
            "{path}"
        );
    }
    assert_eq!(
        call(true, set, r#"{"access":"disabled"}"#)
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        call(false, "server_info", "{}").await.unwrap().status(),
        403
    );
    assert_eq!(
        call(true, set, r#"{"access":"full"}"#)
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(call(false, set, read).await.unwrap().status(), 403);
    assert_eq!(
        call(false, "server_info", "{}").await.unwrap().status(),
        200
    );
}

#[tokio::test]
async fn auth_required_when_token_set() {
    let (mut state, _tmp) = test_state();
    state.token = Some("secret123".into());
    let app = hk_web::router::build_router(state);

    // Without token — should be 401
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/list_extensions")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // With token — should be 200
    let response = app
        .oneshot(
            Request::post("/api/list_extensions")
                .header("content-type", "application/json")
                .header("authorization", "Bearer secret123")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn dashboard_stats_returns_valid_json() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);

    let response = app
        .oneshot(
            Request::post("/api/get_dashboard_stats")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let stats: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(stats["total_extensions"].is_number());
}

/// Regression guard for the web-mode Kits outage: the frontend transport posts
/// to `/api/{command}` (e.g. `/api/list_kit_asset_candidates`), but the kit
/// routes were once registered REST-style (`GET /api/kits/candidates`). The
/// mismatch fell through to the SPA fallback, returning `200 text/html`, which
/// the frontend then failed to parse as JSON — so kits/candidates silently
/// showed empty in the browser while desktop worked. Assert every kit command
/// the frontend calls reaches a real JSON handler.
#[tokio::test]
async fn kit_command_routes_return_json_not_spa_html() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);

    // Read-only commands the frontend posts with an empty body. Each must hit a
    // handler (200 + application/json), not the HTML SPA fallback. `list_kits`
    // and `list_project_install_records` return JSON arrays; the candidates
    // command returns a `{ extensions, config_files }` object — so we only
    // require valid JSON of the right shape, the point being it isn't HTML.
    for command in [
        "list_kits",
        "list_kit_asset_candidates",
        "list_project_install_records",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post(format!("/api/{command}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            response.status(),
            StatusCode::OK,
            "POST /api/{command} should reach a handler"
        );
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(
            content_type.starts_with("application/json"),
            "POST /api/{command} returned {content_type}, not JSON (SPA fallback?)"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        // The decisive guard against the SPA-fallback regression: the body must
        // parse as JSON at all (HTML would fail here) and be a real array/object
        // rather than a bare string like an HTML document slurped as text.
        let value: serde_json::Value = serde_json::from_slice(&body)
            .unwrap_or_else(|e| panic!("POST /api/{command} returned non-JSON body: {e}"));
        assert!(
            value.is_array() || value.is_object(),
            "POST /api/{command} should return a JSON array or object, got: {value}"
        );
    }
}

/// Every repository command answers the body shape the frontend sends with
/// JSON from its handler. Commands that would run git are sent an unknown id.
#[tokio::test]
async fn repository_commands_accept_the_frontend_body_shapes() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state.clone());
    let post = |command: &'static str, body: serde_json::Value| {
        let app = app.clone();
        async move {
            let response = app
                .oneshot(
                    Request::post(format!("/api/{command}"))
                        .header("content-type", "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let json: serde_json::Value = serde_json::from_slice(&bytes)
                .unwrap_or_else(|e| panic!("{command} returned non-JSON: {e}"));
            (status, json)
        }
    };

    // A refused URL: adding a real one would clone it.
    let (status, _) = post("add_repository", serde_json::json!({ "url": "/tmp/repo" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let added = hk_core::repositories::new_repository("acme/skills").unwrap();
    state.store.lock().insert_repository(&added).unwrap();
    let (_, listed) = post("list_repositories", serde_json::json!({})).await;
    assert_eq!(listed[0]["id"], added.id);
    assert_eq!(listed[0]["items"], serde_json::json!([]));

    let ignore =
        serde_json::json!({ "req": { "repo_id": added.id, "item_id": "pdf", "ignored": true } });
    let install = serde_json::json!({ "req": {
        "repo_id": "unknown", "item_id": "pdf",
        "target_agents": ["claude"], "target_scope": { "type": "global" },
    } });
    for (command, body) in [
        ("ignore_repository_item", ignore),
        ("install_repository_item", install),
        (
            "get_repository_item_content",
            serde_json::json!({ "repo_id": "unknown", "item_id": "pdf" }),
        ),
        ("sync_repository", serde_json::json!({ "id": "unknown" })),
        ("delete_repository", serde_json::json!({ "id": "unknown" })),
    ] {
        let (status, error) = post(command, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{command}: {error}");
    }
}

/// install_to_agent requires target_scope: an old client omitting the field
/// must get a client error, never a silent Global-scope install.
#[tokio::test]
async fn install_to_agent_missing_target_scope_is_client_error() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);

    let response = app
        .oneshot(
            Request::post("/api/install_to_agent")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"extension_id":"x","target_agent":"claude","hermes_category":null}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert!(
        response.status().is_client_error(),
        "missing target_scope must be rejected, got {}",
        response.status()
    );
}

/// Both ConfigScope wire shapes deserialize. The requests then 404 on the
/// unknown extension — reaching the handler body proves the scope parsed
/// (a shape error would be a 4xx from the Json extractor instead).
#[tokio::test]
async fn install_to_agent_accepts_both_scope_shapes() {
    for scope in [
        r#"{"type":"global"}"#,
        r#"{"type":"project","name":"p","path":"/tmp/p"}"#,
    ] {
        let (state, _tmp) = test_state();
        let app = hk_web::router::build_router(state);
        let body = format!(
            r#"{{"extension_id":"missing","target_agent":"claude","hermes_category":null,"target_scope":{scope}}}"#
        );
        let response = app
            .oneshot(
                Request::post("/api/install_to_agent")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "scope shape {scope} should parse and 404 on the missing extension"
        );
    }
}

/// Single-file extensions (e.g. Oh My Pi `.ts` plugins) live directly in the
/// agent's extension directory, so `list_skill_files` must return a one-entry
/// tree instead of a 404 — the Documentation panel walks
/// the tree and previews each file it finds.
#[tokio::test]
async fn list_skill_files_returns_single_entry_for_file() {
    let (state, tmp) = test_state();
    // Adapters' real skill dirs are not writable in tests; register the
    // fixture root as an allowed project so the path check passes.
    {
        let store = state.store.lock();
        store
            .insert_project(&hk_core::models::Project {
                id: "proj-test".into(),
                name: "test".into(),
                path: tmp.path().to_string_lossy().to_string(),
                created_at: chrono::Utc::now(),
                exists: true,
            })
            .unwrap();
    }
    let ext_dir = tmp.path().join("extensions");
    std::fs::create_dir_all(&ext_dir).unwrap();
    let file_path = ext_dir.join("my-plugin.ts");
    std::fs::write(&file_path, "// plugin\n").unwrap();

    let app = hk_web::router::build_router(state);
    let response = app
        .oneshot(
            Request::post("/api/list_skill_files")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "path": file_path.to_string_lossy() }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let entries = value.as_array().expect("array of FileEntry");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "my-plugin.ts");
    assert_eq!(entries[0]["is_dir"], false);
    assert_eq!(entries[0]["children"], serde_json::Value::Null);
}

/// The single-file branch must stay BEHIND the path allowlist: an existing
/// file outside every adapter root and registered project is rejected, never
/// listed. Locks the check ordering against future reordering.
#[tokio::test]
async fn list_skill_files_rejects_file_outside_allowed_roots() {
    let (state, tmp) = test_state();
    // No project registered for this fixture dir, and the state's home is a
    // sibling directory (see `test_state`), so the path is not allowed.
    let file_path = tmp.path().join("stray-plugin.ts");
    std::fs::write(&file_path, "// plugin\n").unwrap();

    let app = hk_web::router::build_router(state);
    let response = app
        .oneshot(
            Request::post("/api/list_skill_files")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "path": file_path.to_string_lossy() }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert!(
        response.status().is_client_error(),
        "file outside allowed roots must be rejected, got {}",
        response.status()
    );
}

/// Directories keep the existing tree behavior.
#[tokio::test]
async fn list_skill_files_lists_directory_entries() {
    let (state, tmp) = test_state();
    {
        let store = state.store.lock();
        store
            .insert_project(&hk_core::models::Project {
                id: "proj-test".into(),
                name: "test".into(),
                path: tmp.path().to_string_lossy().to_string(),
                created_at: chrono::Utc::now(),
                exists: true,
            })
            .unwrap();
    }
    let skill_dir = tmp.path().join("my-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "# skill\n").unwrap();

    let app = hk_web::router::build_router(state);
    let response = app
        .oneshot(
            Request::post("/api/list_skill_files")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "path": skill_dir.to_string_lossy() }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let entries = value.as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["name"], "SKILL.md");
}

/// Missing paths still 404.
#[tokio::test]
async fn list_skill_files_missing_path_is_not_found() {
    let (state, _tmp) = test_state();
    let app = hk_web::router::build_router(state);
    let response = app
        .oneshot(
            Request::post("/api/list_skill_files")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"path":"/does/not/exist-xyz"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

async fn serve_node(state: WebState) -> String {
    let app = hk_web::router::build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

async fn post(url: &str, token: &str, body: serde_json::Value) -> (u16, String) {
    let response = reqwest::Client::new()
        .post(url)
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.text().await.unwrap())
}

#[tokio::test]
async fn one_node_can_browse_another_without_exposing_its_token() {
    let (mut remote, _remote_tmp) = test_state();
    remote.token = Some("remote-secret".into());
    remote.node_name = "remote-box".into();
    let remote_url = serve_node(remote).await;

    let (mut local, _local_tmp) = test_state();
    local.token = Some("local-secret".into());
    let local_url = serve_node(local).await;

    // A wrong credential is refused when adding, and nothing is saved.
    let (status, _) = post(
        &format!("{local_url}/api/add_node"),
        "local-secret",
        serde_json::json!({"name": "remote", "url": remote_url, "token": "wrong"}),
    )
    .await;
    assert_ne!(status, 200);
    let (_, nodes) = post(
        &format!("{local_url}/api/list_nodes"),
        "local-secret",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(nodes, "[]");

    let (status, added) = post(
        &format!("{local_url}/api/add_node"),
        "local-secret",
        serde_json::json!({"name": "remote", "url": remote_url, "token": "remote-secret"}),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    let id = serde_json::from_str::<serde_json::Value>(&added).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!added.contains("remote-secret"));

    let (status, renamed) = post(
        &format!("{local_url}/api/rename_node"),
        "local-secret",
        serde_json::json!({"id": id, "name": "  Mini PC  "}),
    )
    .await;
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&renamed).unwrap(),
        serde_json::json!({"id": id, "name": "Mini PC", "url": remote_url})
    );
    let (status, _) = post(
        &format!("{local_url}/api/node/{id}/rename_node"),
        "local-secret",
        serde_json::json!({"id": id, "name": "Forbidden"}),
    )
    .await;
    assert_eq!(status, 403);

    // The browser sees the remote node's identity through the local server.
    let (status, info) = post(
        &format!("{local_url}/api/node/{id}/server_info"),
        "local-secret",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 200);
    assert!(info.contains("remote-box"));

    // Registry commands are never forwarded, and forwards cannot be chained.
    let (status, _) = post(
        &format!("{local_url}/api/node/{id}/add_node"),
        "local-secret",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 403);
    // The local token does not unlock the forwarding endpoint on its own.
    let (status, _) = post(
        &format!("{local_url}/api/node/{id}/server_info"),
        "remote-secret",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, 401);

    let (_, listed) = post(
        &format!("{local_url}/api/list_nodes"),
        "local-secret",
        serde_json::json!({}),
    )
    .await;
    assert!(listed.contains("Mini PC"));
    assert!(!listed.contains("remote-secret"));
}

#[tokio::test]
async fn library_commands_accept_the_same_wrapped_bodies_as_the_desktop_app() {
    let (mut state, _tmp) = test_state();
    state.token = Some("admin".into());
    let app = hk_web::router::build_router(state);
    for (path, body) in [
        (
            "/api/review_library_document",
            r#"{"request":{"profile":"00000000-0000-0000-0000-000000000001","path":"SOUL.md","root":"default","action":{"kind":"show_local"}}}"#,
        ),
        (
            "/api/bind_library_profile",
            r#"{"binding":{"profile":"00000000-0000-0000-0000-000000000001","root":"default","native_profile":null}}"#,
        ),
        (
            "/api/edit_library",
            r#"{"edit":{"expected_revision":"x","change":{"kind":"enroll_local"}}}"#,
        ),
        (
            "/api/setup_library",
            r#"{"setup":{"kind":"initialize","name":"Box"}}"#,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post(path)
                    .header("content-type", "application/json")
                    .header("authorization", "Bearer admin")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        // The body must parse; any failure must come from the library, not
        // from a mismatch with what the frontend sends.
        assert_ne!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path} rejected the wrapped body"
        );
    }
}

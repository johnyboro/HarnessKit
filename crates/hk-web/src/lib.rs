mod auth;
mod handlers;
pub mod router;
pub mod state;

use hk_core::{adapter, store::Store};
use parking_lot::Mutex;
use state::WebState;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

pub struct ServeOptions {
    pub port: u16,
    pub host: String,
    pub node_host: Option<IpAddr>,
    pub allow_remote_owner: bool,
    pub node_token: Option<String>,
    pub token: Option<String>,
    pub peer_token: Option<String>,
    /// Optional node label override; falls back to the machine hostname.
    pub name: Option<String>,
}

/// Resolve the display name for this node: the explicit `--name` if given,
/// otherwise the machine hostname (best-effort; "unknown-host" if unavailable).
fn resolve_node_name(name: Option<String>) -> String {
    name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        gethostname::gethostname()
            .into_string()
            .unwrap_or_else(|_| "unknown-host".to_string())
    })
}

/// Non-loopback, non-link-local IPv4 addresses of this machine, used to print
/// reachable URLs when bound to 0.0.0.0 (which itself isn't a usable address).
fn reachable_ipv4_addrs() -> Vec<Ipv4Addr> {
    let Ok(ifaces) = local_ip_address::list_afinet_netifas() else {
        return Vec::new();
    };
    let mut addrs: Vec<Ipv4Addr> = ifaces
        .into_iter()
        .filter_map(|(_, ip)| match ip {
            IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => Some(v4),
            _ => None,
        })
        .collect();
    addrs.sort();
    addrs.dedup();
    addrs
}

fn parse_host(host: &str) -> Result<IpAddr, std::net::AddrParseError> {
    match host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        Some(ipv6) => ipv6.parse().map(IpAddr::V6),
        None => host.parse(),
    }
}

#[test]
fn listen_host_accepts_both_ipv6_spellings() {
    let localhost = IpAddr::from(std::net::Ipv6Addr::LOCALHOST);
    assert_eq!(parse_host("::1").unwrap(), localhost);
    assert_eq!(parse_host("[::1]").unwrap(), localhost);
    assert_eq!(parse_host("127.0.0.1").unwrap(), Ipv4Addr::LOCALHOST);
    assert!(parse_host("[::1").is_err());
    assert!(parse_host("[127.0.0.1]").is_err());
}

pub async fn serve(options: ServeOptions) -> anyhow::Result<()> {
    let addr = SocketAddr::new(parse_host(&options.host)?, options.port);
    if options.allow_remote_owner {
        anyhow::ensure!(
            options.token.as_ref().is_some_and(|t| !t.trim().is_empty())
                && options.node_host.is_none()
                && !addr.ip().is_loopback()
                && !addr.ip().is_unspecified(),
            "--allow-remote-owner requires authentication and a specific private --host address, not a wildcard or loopback"
        );
    }
    if let Some(peer) = &options.peer_token {
        anyhow::ensure!(
            options
                .token
                .as_ref()
                .is_some_and(|admin| !admin.is_empty() && admin != peer),
            "The peer API requires a separate web administration token"
        );
    }
    if let Some(node) = &options.node_token {
        anyhow::ensure!(
            !node.is_empty()
                && options.token.as_ref().is_some_and(|admin| admin != node)
                && options.peer_token.as_ref() != Some(node),
            "Use distinct node, peer and owner tokens"
        );
    }
    let home = hk_core::home_dir();
    let data_dir = home.join(".harnesskit");
    std::fs::create_dir_all(&data_dir)?;
    let store = Store::open(&data_dir.join("metadata.db"))?;

    let node_name = resolve_node_name(options.name.clone());

    let state = WebState {
        store: Arc::new(Mutex::new(store)),
        adapters: Arc::new(adapter::all_adapters()),
        pending_clones: Default::default(),
        token: options.token.clone(),
        node_token: options.node_token.clone(),
        allow_remote_owner: options.allow_remote_owner,
        peer_token: options.peer_token.clone(),
        node_name: node_name.clone(),
        home,
    };

    // Keeps this machine and its peers in step without anyone opening the UI.
    let syncing = state.clone();
    std::thread::spawn(move || {
        let host = hk_core::distributed::Host {
            store: &syncing.store,
            adapters: &syncing.adapters,
        };
        hk_core::distributed::Library::new(syncing.home.join(".harnesskit")).run_sync(
            &host,
            &syncing.node_name,
            std::time::Duration::from_secs(20),
        );
    });

    let app = router::build_router(state);

    // When auth is enabled, embed the token in the URL so the user can paste a
    // single link and be logged in — the frontend reads it and strips it from
    // the address bar. Mirrors Jupyter's `?token=` flow.
    // A remote owner credential must not appear in the service journal.
    let display_token = options
        .token
        .as_deref()
        .filter(|_| !options.allow_remote_owner);
    let token_query = display_token
        .map(|t| format!("/?token={t}"))
        .unwrap_or_default();

    match options.host.as_str() {
        "127.0.0.1" => {
            eprintln!("HarnessKit Web UI [{node_name}] running at http://{addr}{token_query}");
            eprintln!(
                "Access via SSH tunnel: ssh -L {p}:localhost:{p} your-server",
                p = options.port
            );
        }
        // 0.0.0.0 binds every interface but is not itself a reachable address,
        // so don't present it as a clickable URL — print the actual LAN IPs.
        "0.0.0.0" => {
            eprintln!(
                "HarnessKit Web UI [{node_name}] listening on all interfaces (port {})",
                options.port
            );
            let addrs = reachable_ipv4_addrs();
            if addrs.is_empty() {
                eprintln!("Use this machine's LAN IP at port {}", options.port);
            } else {
                for ip in addrs {
                    eprintln!(
                        "Reachable on your network at http://{ip}:{}{token_query}",
                        options.port
                    );
                }
            }
        }
        _ => {
            eprintln!("HarnessKit Web UI [{node_name}] running at http://{addr}{token_query}");
        }
    }
    if let Some(token) = display_token {
        eprintln!("Auth token: {token}");
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    if options.allow_remote_owner {
        let local = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, options.port)).await?;
        tokio::try_join!(
            axum::serve(
                local,
                app.clone()
                    .into_make_service_with_connect_info::<SocketAddr>()
            )
            .into_future(),
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>()
            )
            .into_future()
        )?;
    } else if let Some(ip) = options.node_host {
        anyhow::ensure!(
            options.node_token.is_some()
                && addr.ip().is_loopback()
                && !ip.is_unspecified()
                && !ip.is_loopback(),
            "Use a loopback UI and a specific network IP for nodes"
        );
        let nodes = tokio::net::TcpListener::bind(SocketAddr::new(ip, options.port)).await?;
        let remote = app.clone().layer(axum::Extension(auth::NodeOnly));
        tokio::try_join!(
            axum::serve(
                nodes,
                remote.into_make_service_with_connect_info::<SocketAddr>()
            )
            .into_future(),
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>()
            )
            .into_future()
        )?;
    } else {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await?;
    }
    Ok(())
}

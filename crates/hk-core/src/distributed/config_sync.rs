//! Whole native configuration files (`config.toml`, `config.yaml`,
//! `opencode.json[c]`, Claude Code `settings.json`).
//!
//! A file is never copied verbatim. HarnessKit splits the parsed tree into a
//! *shared projection* and *local-only* values (credentials, environment and
//! header tables, machine-specific absolute paths, and any profile-declared
//! patterns). Only the projection is hashed, published and compared. Deployment
//! edits just the changed projected keys inside the live file, so local-only
//! values and, for TOML and JSONC, comments survive. A deployment is rejected if
//! the local-only part would differ afterwards.

use super::Harness;
use super::native_file::{read_regular, replace};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Format {
    Toml,
    Yaml,
    Jsonc,
}

pub(super) fn is_config_path(harness: Harness, path: &str) -> bool {
    format_of(harness, path).is_some()
}

fn format_of(harness: Harness, path: &str) -> Option<Format> {
    match (harness, path) {
        (Harness::Claude, "settings.json") => Some(Format::Jsonc),
        (Harness::Codex, "config.toml") => Some(Format::Toml),
        (Harness::Hermes, "config.yaml") => Some(Format::Yaml),
        (Harness::Opencode, "opencode.json" | "opencode.jsonc") => Some(Format::Jsonc),
        _ => None,
    }
}

/// A profile-declared local-only pattern such as `projects` or `mcp_servers.*.cwd`.
pub(super) fn validate_pattern(pattern: &str) -> Result<()> {
    let segments: Vec<_> = pattern.split('.').collect();
    ensure!(
        !segments.is_empty()
            && segments.len() <= 8
            && segments.iter().all(|segment| {
                !segment.is_empty()
                    && segment.len() <= 64
                    && segment
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '*'))
            }),
        "Invalid local-only configuration pattern"
    );
    Ok(())
}

fn tokens(key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for c in key.chars() {
        if matches!(c, '_' | '-' | '.' | ' ') {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower && !current.is_empty() {
            out.push(std::mem::take(&mut current));
        }
        previous_lower = c.is_lowercase() || c.is_ascii_digit();
        current.extend(c.to_lowercase());
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

const SECRET_TOKENS: &[&str] = &[
    "key",
    "keys",
    "token",
    "secret",
    "secrets",
    "password",
    "passwd",
    "credential",
    "credentials",
    "auth",
    "authorization",
    "bearer",
    "cookie",
    "cookies",
    "header",
    "headers",
    "env",
    "environment",
    "oauth",
    "apikey",
    "webhook",
    "webhooks",
    "dsn",
    "passphrase",
    "jwt",
    "session",
    "sessions",
    "sid",
    "signature",
    "signatures",
    "certificate",
    "certificates",
    "cert",
    "certs",
    "pem",
];

/// Settings that change which code runs, what is permitted, or where traffic
/// and credentials go. Changes need explicit review on every node.
const SENSITIVE_TOKENS: &[&str] = &[
    "sandbox",
    "approval",
    "approvals",
    "permission",
    "permissions",
    "command",
    "commands",
    "hook",
    "hooks",
    "plugin",
    "plugins",
    "mcp",
    "provider",
    "providers",
    "url",
    "endpoint",
    "proxy",
    "shell",
    "notify",
    "exec",
    "executable",
    "script",
    "scripts",
    "formatter",
    "lsp",
    "bash",
    "tools",
    "toolsets",
    "trust",
    "security",
    "terminal",
    "features",
    "experimental",
    "otel",
    "telemetry",
    "share",
    "autoupdate",
    "marketplace",
    "marketplaces",
    "server",
    "servers",
    "profiles",
];

fn key_matches(key: &str, list: &[&str]) -> bool {
    tokens(key)
        .iter()
        .any(|token| list.contains(&token.as_str()))
}

fn is_absolute_path(text: &str) -> bool {
    let rooted = text.starts_with('/') || text.starts_with("~/") || {
        let bytes = text.as_bytes();
        bytes.len() > 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\')
    };
    rooted
        && !text.contains("://")
        && !text.contains(char::is_whitespace)
        && text.trim_start_matches('/').contains(['/', '\\'])
}

fn pattern_matches(pattern: &str, path: &[String]) -> bool {
    let segments: Vec<_> = pattern.split('.').collect();
    segments.len() <= path.len()
        && segments
            .iter()
            .zip(path)
            .all(|(pattern, segment)| *pattern == "*" || pattern == segment)
}

fn array_is_local(values: &[Value]) -> bool {
    values.iter().any(|value| match value {
        Value::String(text) => is_absolute_path(text),
        Value::Array(inner) => array_is_local(inner),
        Value::Object(map) => map
            .iter()
            .any(|(key, value)| key_matches(key, SECRET_TOKENS) || value_is_path(value)),
        _ => false,
    })
}

fn value_is_path(value: &Value) -> bool {
    match value {
        Value::String(text) => is_absolute_path(text),
        Value::Array(values) => array_is_local(values),
        _ => false,
    }
}

/// Split a tree into its shared projection and the removed local-only fragment.
fn split(
    value: &Value,
    path: &mut Vec<String>,
    extra: &[String],
) -> (Option<Value>, Option<Value>) {
    match value {
        // A launcher whose executable is a machine-specific path (an MCP server
        // run from a local binary) is meaningless without it, so the whole
        // definition stays local instead of leaking half of it.
        Value::Object(map) if !path.is_empty() && map.get("command").is_some_and(value_is_path) => {
            (None, Some(value.clone()))
        }
        Value::Object(map) => {
            let mut shared = Map::new();
            let mut local = Map::new();
            for (key, child) in map {
                path.push(key.clone());
                let forced = key_matches(key, SECRET_TOKENS)
                    || extra.iter().any(|pattern| pattern_matches(pattern, path))
                    || (key == "projects" && path.len() == 1)
                    || value_is_path(child);
                if forced {
                    local.insert(key.clone(), child.clone());
                } else {
                    let (keep, drop) = split(child, path, extra);
                    if let Some(keep) = keep {
                        shared.insert(key.clone(), keep);
                    }
                    if let Some(drop) = drop {
                        local.insert(key.clone(), drop);
                    }
                }
                path.pop();
            }
            (
                Some(Value::Object(shared)),
                (!local.is_empty()).then_some(Value::Object(local)),
            )
        }
        other => (Some(other.clone()), None),
    }
}

/// Empty tables carry no shared information, and are often just what remains
/// once local-only values are moved out, so they are never part of a projection.
fn prune_empty(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter_map(|(key, child)| {
                    let child = prune_empty(child);
                    (!child.as_object().is_some_and(Map::is_empty)).then_some((key, child))
                })
                .collect(),
        ),
        other => other,
    }
}

fn project(tree: &Value, extra: &[String]) -> (Value, Value) {
    let (shared, local) = split(tree, &mut Vec::new(), extra);
    (
        prune_empty(shared.unwrap_or_else(|| Value::Object(Map::new()))),
        local.unwrap_or_else(|| Value::Object(Map::new())),
    )
}

fn parse_tree(format: Format, text: &str) -> Result<Value> {
    let blank = text
        .lines()
        .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#'));
    let value = match format {
        Format::Toml => {
            let value: Value =
                toml::from_str(text).map_err(|_| anyhow::anyhow!("Invalid configuration TOML"))?;
            ensure!(
                !has_datetime(&value),
                "TOML datetime values are not supported in synchronized configuration"
            );
            value
        }
        Format::Yaml if blank => Value::Object(Map::new()),
        Format::Yaml => {
            serde_yaml::from_str(text).map_err(|_| anyhow::anyhow!("Invalid configuration YAML"))?
        }
        Format::Jsonc => jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default())
            .map_err(|_| anyhow::anyhow!("Invalid configuration JSONC"))?,
    };
    ensure!(value.is_object(), "Configuration must be a table or object");
    if format == Format::Jsonc {
        let cst = jsonc_parser::cst::CstRootNode::parse(text, &Default::default())
            .map_err(|_| anyhow::anyhow!("Invalid configuration JSONC"))?;
        let root = cst
            .object_value()
            .context("Configuration must be an object")?;
        let mut names = root
            .properties()
            .iter()
            .filter_map(|property| property.name()?.decoded_value().ok())
            .collect::<Vec<_>>();
        names.sort();
        ensure!(
            names.windows(2).all(|pair| pair[0] != pair[1]),
            "Duplicate configuration key"
        );
    }
    Ok(value)
}

fn has_datetime(value: &Value) -> bool {
    match value {
        Value::Object(map) => {
            map.keys().any(|key| key.starts_with("$__toml")) || map.values().any(has_datetime)
        }
        Value::Array(values) => values.iter().any(has_datetime),
        _ => false,
    }
}

fn render(format: Format, tree: &Value) -> Result<String> {
    Ok(match format {
        Format::Toml => {
            let value: toml::Value = serde_json::from_value(tree.clone())
                .context("This configuration contains values TOML cannot represent")?;
            toml::to_string(&value)?
        }
        Format::Yaml => {
            if tree.as_object().is_some_and(Map::is_empty) {
                String::new()
            } else {
                serde_yaml::to_string(tree)?
            }
        }
        Format::Jsonc => format!("{}\n", serde_json::to_string_pretty(tree)?),
    })
}

/// Validate an incoming or published document and return its canonical text.
/// A shared document must not contain anything that would be local-only.
pub(super) fn normalize(
    harness: Harness,
    relative: &str,
    text: &str,
    extra: &[String],
) -> Result<String> {
    let format = format_of(harness, relative).context("Unsupported configuration path")?;
    let tree = parse_tree(format, text)?;
    let (shared, local) = project(&tree, extra);
    ensure!(
        local.as_object().is_some_and(Map::is_empty),
        "The shared configuration contains local-only values such as credentials, environment tables or absolute paths"
    );
    let rendered = render(format, &shared)?;
    // The canonical text must round-trip, so a hash never hides a different value.
    ensure!(
        parse_tree(format, &rendered)? == shared,
        "Configuration cannot be represented canonically"
    );
    Ok(rendered)
}

fn sensitive_leaves(value: &Value, path: &mut Vec<String>, out: &mut Map<String, Value>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                path.push(key.clone());
                sensitive_leaves(child, path, out);
                path.pop();
            }
        }
        leaf => {
            if path
                .iter()
                .any(|segment| key_matches(segment, SENSITIVE_TOKENS))
            {
                out.insert(path.join("."), leaf.clone());
            }
        }
    }
}

/// Whether a change touches permissions, executable definitions, endpoints or
/// plugins. Standing trust never approves such a change.
pub(super) fn changes_sensitive(
    harness: Harness,
    relative: &str,
    before: Option<&str>,
    after: &str,
) -> Result<bool> {
    let format = format_of(harness, relative).context("Unsupported configuration path")?;
    let collect = |text: Option<&str>| -> Result<Map<String, Value>> {
        let mut out = Map::new();
        if let Some(text) = text {
            sensitive_leaves(&parse_tree(format, text)?, &mut Vec::new(), &mut out);
        }
        Ok(out)
    };
    Ok(collect(before)? != collect(Some(after))?)
}

pub(super) enum Merge {
    Clean(String),
    Conflict,
}

enum Merged {
    Value(Option<Value>),
    Conflict,
}

fn merge_value(base: Option<&Value>, local: Option<&Value>, incoming: Option<&Value>) -> Merged {
    if local == incoming || base == incoming {
        return Merged::Value(local.cloned());
    }
    if base == local {
        return Merged::Value(incoming.cloned());
    }
    let (Some(Value::Object(local)), Some(Value::Object(incoming))) = (local, incoming) else {
        return Merged::Conflict;
    };
    let empty = Map::new();
    let base = base.and_then(Value::as_object).unwrap_or(&empty);
    let mut out = Map::new();
    let keys: std::collections::BTreeSet<_> = local
        .keys()
        .chain(incoming.keys())
        .chain(base.keys())
        .collect();
    for key in keys {
        match merge_value(base.get(key), local.get(key), incoming.get(key)) {
            Merged::Conflict => return Merged::Conflict,
            Merged::Value(Some(value)) => {
                out.insert(key.clone(), value);
            }
            Merged::Value(None) => {}
        }
    }
    Merged::Value(Some(Value::Object(out)))
}

/// Key-level three-way merge of three canonical projections.
pub(super) fn three_way(
    harness: Harness,
    relative: &str,
    base: &str,
    local: &str,
    incoming: &str,
) -> Result<Merge> {
    let format = format_of(harness, relative).context("Unsupported configuration path")?;
    let parse = |text| parse_tree(format, text);
    let (base, local, incoming) = (parse(base)?, parse(local)?, parse(incoming)?);
    match merge_value(Some(&base), Some(&local), Some(&incoming)) {
        Merged::Value(Some(tree)) => Ok(Merge::Clean(render(format, &tree)?)),
        _ => Ok(Merge::Conflict),
    }
}

enum Edit {
    Set(Vec<String>, Value),
    Remove(Vec<String>),
}

fn diff(path: &mut Vec<String>, from: &Value, to: &Value, out: &mut Vec<Edit>) {
    if let (Value::Object(from), Value::Object(to)) = (from, to) {
        for key in from.keys().filter(|key| !to.contains_key(*key)) {
            let mut at = path.clone();
            at.push(key.clone());
            out.push(Edit::Remove(at));
        }
        for (key, value) in to {
            path.push(key.clone());
            match from.get(key) {
                Some(old) => diff(path, old, value, out),
                None => out.push(Edit::Set(path.clone(), value.clone())),
            }
            path.pop();
        }
    } else if from != to {
        out.push(Edit::Set(path.clone(), to.clone()));
    }
}

fn toml_item(value: &Value) -> Result<Item> {
    let value: toml::Value = serde_json::from_value(value.clone())
        .context("This value cannot be represented in TOML")?;
    if let toml::Value::Table(table) = &value {
        let document: DocumentMut = toml::to_string(table)?.parse()?;
        return Ok(Item::Table(document.as_table().clone()));
    }
    let document: DocumentMut = format!("v = {value}").parse()?;
    Ok(document["v"].clone())
}

fn apply_toml(original: &str, edits: &[Edit]) -> Result<String> {
    let mut document: DocumentMut = original
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid configuration TOML"))?;
    for edit in edits {
        let (path, value) = match edit {
            Edit::Set(path, value) => (path, Some(value)),
            Edit::Remove(path) => (path, None),
        };
        let (last, parents) = path.split_last().context("Empty configuration path")?;
        let mut table: &mut dyn toml_edit::TableLike = document.as_table_mut();
        for segment in parents {
            table = table
                .get_mut(segment)
                .and_then(Item::as_table_like_mut)
                .context("Configuration structure differs from the shared projection")?;
        }
        match value {
            Some(value) => {
                let item = toml_item(value)?;
                match table.get_mut(last) {
                    Some(existing) if existing.is_value() && item.is_value() => {
                        let mut item = item;
                        if let (Some(old), Some(new)) = (existing.as_value(), item.as_value_mut()) {
                            *new.decor_mut() = old.decor().clone();
                        }
                        *existing = item;
                    }
                    _ => {
                        table.insert(last, item);
                    }
                }
            }
            None => {
                table.remove(last);
            }
        }
    }
    Ok(document.to_string())
}

fn apply_jsonc(original: &str, edits: &[Edit]) -> Result<String> {
    let cst = jsonc_parser::cst::CstRootNode::parse(original, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid configuration JSONC"))?;
    let root = cst
        .object_value()
        .context("Configuration must be an object")?;
    for edit in edits {
        let (path, value) = match edit {
            Edit::Set(path, value) => (path, Some(value)),
            Edit::Remove(path) => (path, None),
        };
        let (last, parents) = path.split_last().context("Empty configuration path")?;
        let mut object = root.clone();
        for segment in parents {
            object = object
                .object_value(segment)
                .context("Configuration structure differs from the shared projection")?;
        }
        match (object.get(last), value) {
            (Some(property), Some(value)) => {
                property.set_value(crate::deployer::to_cst_input(value));
            }
            (None, Some(value)) => {
                object.append(last, crate::deployer::to_cst_input(value));
            }
            (Some(property), None) => property.remove(),
            (None, None) => {}
        }
    }
    Ok(cst.to_string())
}

fn apply_yaml(original: &str, edits: &[Edit]) -> Result<String> {
    let blank = original
        .lines()
        .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#'));
    let mut root: serde_yaml::Value = if blank {
        serde_yaml::Value::Mapping(Default::default())
    } else {
        serde_yaml::from_str(original).map_err(|_| anyhow::anyhow!("Invalid configuration YAML"))?
    };
    for edit in edits {
        let (path, value) = match edit {
            Edit::Set(path, value) => (path, Some(value)),
            Edit::Remove(path) => (path, None),
        };
        let (last, parents) = path.split_last().context("Empty configuration path")?;
        let mut mapping = root
            .as_mapping_mut()
            .context("Configuration must be a mapping")?;
        for segment in parents {
            mapping = mapping
                .get_mut(segment.as_str())
                .and_then(serde_yaml::Value::as_mapping_mut)
                .context("Configuration structure differs from the shared projection")?;
        }
        match value {
            Some(value) => {
                mapping.insert(last.as_str().into(), serde_yaml::to_value(value)?);
            }
            None => {
                mapping.remove(last.as_str());
            }
        }
    }
    // Header comments survive; comments inside edited YAML cannot be preserved.
    let header: String = original
        .lines()
        .take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect();
    Ok(format!("{header}{}", serde_yaml::to_string(&root)?))
}

pub(super) struct NativeConfig {
    harness: Harness,
    relative: String,
    format: Format,
    path: PathBuf,
    original: Option<String>,
    extra: Vec<String>,
}

impl NativeConfig {
    pub(super) fn read(
        harness: Harness,
        root: &Path,
        relative: &str,
        extra: &[String],
    ) -> Result<Self> {
        let format = format_of(harness, relative).context("Unsupported configuration path")?;
        if harness == Harness::Opencode {
            let other = if relative == "opencode.json" {
                "opencode.jsonc"
            } else {
                "opencode.json"
            };
            ensure!(
                read_regular(&root.join(other))?.is_none(),
                "Both opencode.json and opencode.jsonc exist; resolve the local config precedence first"
            );
        }
        let path = root.join(relative);
        Ok(Self {
            harness,
            relative: relative.into(),
            format,
            original: read_regular(&path)?,
            path,
            extra: extra.to_vec(),
        })
    }

    /// Canonical shared projection of the local file (never local-only values).
    pub(super) fn content(&self) -> Result<Option<String>> {
        self.original
            .as_deref()
            .map(|text| {
                let (shared, _) = project(&parse_tree(self.format, text)?, &self.extra);
                render(self.format, &shared)
            })
            .transpose()
            // A file holding only local values has nothing to compare or
            // publish yet, which lets a fresh node adopt the shared settings.
            .map(|content| content.filter(|text| !matches!(text.trim(), "" | "{}")))
    }

    /// Whether the native file exists at all (even if nothing in it is shareable).
    pub(super) fn exists(&self) -> bool {
        self.original.is_some()
    }

    pub(super) fn deploy(self, target: &str) -> Result<()> {
        let target_text = normalize(self.harness, &self.relative, target, &self.extra)?;
        let target_tree = parse_tree(self.format, &target_text)?;
        let seed = match (&self.original, self.format) {
            (Some(text), _) => text.clone(),
            (None, Format::Jsonc) => "{}".to_owned(),
            (None, _) => String::new(),
        };
        let before = parse_tree(self.format, &seed_for_parse(self.format, &seed))?;
        let (current, local_only) = project(&before, &self.extra);
        let mut edits = Vec::new();
        diff(&mut Vec::new(), &current, &target_tree, &mut edits);
        ensure!(!edits.is_empty(), "No configuration change to apply");
        let rendered = match self.format {
            Format::Toml => apply_toml(&seed, &edits)?,
            Format::Yaml => apply_yaml(&seed, &edits)?,
            Format::Jsonc => apply_jsonc(&seed, &edits)?,
        };
        let after = parse_tree(self.format, &seed_for_parse(self.format, &rendered))
            .context("The updated configuration would be invalid")?;
        let (shared, kept) = project(&after, &self.extra);
        if shared != target_tree {
            bail!("The updated configuration does not match the reviewed shared content");
        }
        ensure!(
            kept == local_only,
            "Applying this change would alter local-only values; resolve it locally"
        );
        replace(&self.path, self.original.as_deref(), &rendered)
    }
}

fn seed_for_parse(format: Format, text: &str) -> String {
    if format == Format::Toml || !text.trim().is_empty() {
        text.to_owned()
    } else {
        "{}".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const CODEX: &str = "# my config\nmodel = \"gpt-5\"\napi_key = \"literal\"\n\n[projects.\"/home/me/work\"]\ntrust_level = \"trusted\"\n\n[mcp_servers.docs]\nurl = \"https://mcp.example.test\"\nbearer_token_env_var = \"DOCS\"\n";

    #[test]
    fn projection_hides_credentials_and_machine_paths() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("config.toml"), CODEX).unwrap();
        let config = NativeConfig::read(Harness::Codex, root.path(), "config.toml", &[]).unwrap();
        let shared = config.content().unwrap().unwrap();
        assert!(shared.contains("model"));
        assert!(!shared.contains("literal") && !shared.contains("trusted"));
        assert!(!shared.contains("DOCS"));
        assert!(shared.contains("mcp.example.test"));
        assert!(normalize(Harness::Codex, "config.toml", CODEX, &[]).is_err());
        assert!(normalize(Harness::Codex, "config.toml", &shared, &[]).is_ok());
    }

    #[test]
    fn a_server_launched_from_a_local_binary_stays_entirely_local() {
        let toml = "model = \"x\"\n[mcp_servers.pw]\ncommand = \"/home/u/bin/pw\"\nargs = [\"--headless\"]\n[mcp_servers.docs]\nurl = \"https://m.example/api\"\n";
        let tree = parse_tree(Format::Toml, toml).unwrap();
        let (shared, local) = project(&tree, &[]);
        assert!(shared["mcp_servers"].get("pw").is_none());
        assert!(local["mcp_servers"]["pw"]["args"].is_array());
        assert_eq!(
            shared["mcp_servers"]["docs"]["url"],
            "https://m.example/api"
        );
        assert_eq!(shared["model"], "x");
    }

    #[test]
    fn a_table_emptied_by_local_only_values_is_not_shared() {
        let tree = parse_tree(
            Format::Toml,
            "model = \"x\"\n[mcp_servers.pw]\ncommand = \"/home/u/bin/pw\"\n",
        )
        .unwrap();
        let (shared, _) = project(&tree, &[]);
        assert!(shared.get("mcp_servers").is_none());
    }

    #[test]
    fn deployment_keeps_local_values_and_comments() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        fs::write(&path, CODEX).unwrap();
        let config = NativeConfig::read(Harness::Codex, root.path(), "config.toml", &[]).unwrap();
        config
            .deploy("model = \"gpt-6\"\nnew_option = true\n\n[mcp_servers.docs]\nurl = \"https://mcp.example.test\"\n")
            .unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.starts_with("# my config"));
        assert!(text.contains("model = \"gpt-6\""));
        assert!(text.contains("api_key = \"literal\""));
        assert!(text.contains("/home/me/work"));
        assert!(text.contains("bearer_token_env_var"));
        assert!(text.contains("new_option = true"));
    }

    #[test]
    fn jsonc_and_yaml_roundtrip_with_local_values() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("opencode.jsonc"),
            "{\n  // keep\n  \"model\": \"a/b\",\n  \"provider\": {\"x\": {\"options\": {\"apiKey\": \"s\"}}}\n}\n",
        )
        .unwrap();
        let config =
            NativeConfig::read(Harness::Opencode, root.path(), "opencode.jsonc", &[]).unwrap();
        config
            .deploy("{\n  \"model\": \"c/d\",\n  \"provider\": {\"x\": {\"options\": {}}}\n}\n")
            .unwrap();
        let text = fs::read_to_string(root.path().join("opencode.jsonc")).unwrap();
        assert!(text.contains("// keep") && text.contains("c/d") && text.contains("apiKey"));

        fs::write(
            root.path().join("config.yaml"),
            "# hermes\nmodel: a\napi_key: secret\nagent:\n  max_turns: 5\n",
        )
        .unwrap();
        let config = NativeConfig::read(Harness::Hermes, root.path(), "config.yaml", &[]).unwrap();
        config.deploy("model: b\nagent:\n  max_turns: 9\n").unwrap();
        let text = fs::read_to_string(root.path().join("config.yaml")).unwrap();
        assert!(text.starts_with("# hermes") && text.contains("api_key: secret"));
        assert!(text.contains("model: b") && text.contains("max_turns: 9"));
    }

    #[test]
    fn claude_settings_keep_credentials_and_commands_local_or_sensitive() {
        let root = tempfile::tempdir().unwrap();
        let live = "{\n  // mine\n  \"model\": \"opus\",\n  \"env\": {\"ANTHROPIC_AUTH_TOKEN\": \"t\"},\n  \"apiKeyHelper\": \"~/bin/key.sh\",\n  \"awsAuthRefresh\": \"aws sso login\",\n  \"awsCredentialExport\": \"x\",\n  \"otelHeadersHelper\": \"/opt/otel/headers.sh\",\n  \"permissions\": {\"allow\": [\"Bash(ls:*)\"]},\n  \"enabledPlugins\": {\"a@b\": true}\n}\n";
        fs::write(root.path().join("settings.json"), live).unwrap();
        let config =
            NativeConfig::read(Harness::Claude, root.path(), "settings.json", &[]).unwrap();
        let shared = config.content().unwrap().unwrap();
        for local in [
            "ANTHROPIC_AUTH_TOKEN",
            "apiKeyHelper",
            "awsAuthRefresh",
            "awsCredentialExport",
            "otelHeadersHelper",
        ] {
            assert!(!shared.contains(local), "{local}");
        }
        assert!(shared.contains("opus") && shared.contains("enabledPlugins"));
        assert!(normalize(Harness::Claude, "settings.json", live, &[]).is_err());
        assert!(normalize(Harness::Claude, "settings.json", &shared, &[]).is_ok());
        assert!(normalize(Harness::Claude, "settings.local.json", &shared, &[]).is_err());
        for change in [
            shared.replace("Bash(ls:*)", "Bash"),
            shared.replace("true", "false"),
            shared.replace("\"model\"", "\"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"echo hi\"}]}]},\n  \"model\""),
            shared.replace("\"model\"", "\"statusLine\": {\"type\": \"command\", \"command\": \"echo hi\"},\n  \"model\""),
        ] {
            assert!(changes_sensitive(Harness::Claude, "settings.json", Some(&shared), &change).unwrap());
        }
        assert!(
            !changes_sensitive(
                Harness::Claude,
                "settings.json",
                Some(&shared),
                &shared.replace("opus", "sonnet")
            )
            .unwrap()
        );
        config.deploy(&shared.replace("opus", "sonnet")).unwrap();
        let text = fs::read_to_string(root.path().join("settings.json")).unwrap();
        assert!(
            text.contains("// mine")
                && text.contains("sonnet")
                && text.contains("ANTHROPIC_AUTH_TOKEN")
                && text.contains("~/bin/key.sh")
        );
    }

    #[test]
    fn more_secret_keys_stay_local_and_ordinary_settings_stay_shared() {
        for key in [
            "webhookUrl",
            "sentry_dsn",
            "ssh_passphrase",
            "jwtSecret",
            "sessionCookie",
            "session_id",
            "sid",
            "requestSignature",
            "tls_certificate",
            "clientCert",
            "client_pem",
        ] {
            assert!(key_matches(key, SECRET_TOKENS), "{key}");
        }
        for key in [
            "model",
            "theme",
            "permissions",
            "hooks",
            "includeCoAuthoredBy",
            "cleanupPeriodDays",
            "approval_policy",
            "sandbox_mode",
            "model_reasoning_effort",
        ] {
            assert!(!key_matches(key, SECRET_TOKENS), "{key}");
        }
    }

    #[test]
    fn custom_patterns_stay_local() {
        let extra = vec!["workspace".to_owned()];
        let tree: Value = serde_json::json!({"model": "a", "workspace": {"name": "x"}});
        let (shared, local) = project(&tree, &extra);
        assert_eq!(shared, serde_json::json!({"model": "a"}));
        assert_eq!(local, serde_json::json!({"workspace": {"name": "x"}}));
    }

    #[test]
    fn key_level_merge_and_sensitive_classification() {
        let merge = three_way(
            Harness::Codex,
            "config.toml",
            "model = \"a\"\ntheme = \"x\"\n",
            "model = \"b\"\ntheme = \"x\"\n",
            "model = \"a\"\ntheme = \"y\"\n",
        )
        .unwrap();
        let Merge::Clean(text) = merge else {
            panic!("expected clean merge")
        };
        assert!(text.contains("model = \"b\"") && text.contains("theme = \"y\""));
        assert!(matches!(
            three_way(
                Harness::Codex,
                "config.toml",
                "model = \"a\"\n",
                "model = \"b\"\n",
                "model = \"c\"\n"
            )
            .unwrap(),
            Merge::Conflict
        ));
        assert!(
            !changes_sensitive(
                Harness::Codex,
                "config.toml",
                Some("model = 'a'\n"),
                "model = 'b'\n"
            )
            .unwrap()
        );
        assert!(
            changes_sensitive(
                Harness::Codex,
                "config.toml",
                Some("model = 'a'\n"),
                "model = 'a'\napproval_policy = 'never'\n"
            )
            .unwrap()
        );
        assert!(
            changes_sensitive(
                Harness::Opencode,
                "opencode.json",
                None,
                "{\"mcp\":{\"x\":{\"url\":\"https://a.test\"}}}"
            )
            .unwrap()
        );
    }

    #[test]
    fn removal_cannot_delete_local_only_values() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("config.toml"),
            "[mcp_servers.docs]\nurl = \"https://a.test\"\nbearer_token_env_var = \"X\"\n",
        )
        .unwrap();
        let config = NativeConfig::read(Harness::Codex, root.path(), "config.toml", &[]).unwrap();
        assert!(config.deploy("model = \"a\"\n").is_err());
    }
}

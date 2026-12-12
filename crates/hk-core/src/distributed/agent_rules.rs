//! What each agent may use, read from and written to the agent's own file in
//! the harness's own format.
//!
//! OpenCode agents carry permission rules for skills and MCP servers. Codex
//! agents can turn skills off; their MCP servers are always the parent's.
//! Claude Code agents can withhold a whole MCP server through `disallowedTools`
//! and have no per-skill rule (the `skills` field only preloads).

use super::Harness;
use super::setups::{FileView, local_roots, parse_setup};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessKind {
    Skill,
    Mcp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Allow,
    Ask,
    Deny,
}

impl Access {
    fn name(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "allow" => Some(Self::Allow),
            "ask" => Some(Self::Ask),
            "deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct AgentRules {
    /// The file's `<setup>:<path>` key.
    pub key: String,
    pub setup: String,
    pub path: String,
    pub name: String,
    pub description: String,
    /// `primary`, `subagent` or `all`.
    pub mode: String,
    /// Rules written in this file, by name; `*` is the default for the rest.
    pub skills: BTreeMap<String, Access>,
    pub mcp: BTreeMap<String, Access>,
}

fn is_agent(path: &str) -> bool {
    path.starts_with("agents/") || path.starts_with("agent/")
}

fn front_matter(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    Some((&rest[..=end], &rest[end + 1..]))
}

fn read_opencode(text: &str, rules: &mut AgentRules) -> Result<()> {
    let fields: Mapping = match front_matter(text) {
        Some((front, _)) => serde_yaml::from_str(front).context("Invalid agent front matter")?,
        None => Mapping::new(),
    };
    let word = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_owned);
    rules.description = word("description").unwrap_or_default();
    rules.mode = word("mode").unwrap_or_else(|| "all".into());
    // The older map form: `permission: { skill: { name: deny } }`.
    if let Some(map) = fields.get("permission").and_then(Value::as_mapping) {
        for (key, value) in map {
            let Some(key) = key.as_str() else { continue };
            if key == "skill" {
                match value {
                    Value::String(effect) => {
                        if let Some(access) = Access::parse(effect) {
                            rules.skills.insert("*".into(), access);
                        }
                    }
                    Value::Mapping(each) => {
                        for (name, effect) in each {
                            if let (Some(name), Some(access)) =
                                (name.as_str(), effect.as_str().and_then(Access::parse))
                            {
                                rules.skills.insert(name.into(), access);
                            }
                        }
                    }
                    _ => {}
                }
            } else if let (Some(server), Some(access)) = (
                key.strip_suffix("_*"),
                value.as_str().and_then(Access::parse),
            ) {
                rules.mcp.insert(server.into(), access);
            }
        }
    }
    // Rule lists apply in order, so a later rule replaces an earlier one.
    if let Some(list) = fields.get("permissions").and_then(Value::as_sequence) {
        for rule in list {
            let field = |name: &str| rule.get(name).and_then(Value::as_str);
            let (Some(action), Some(access)) =
                (field("action"), field("effect").and_then(Access::parse))
            else {
                continue;
            };
            let resource = field("resource").unwrap_or("*");
            if action == "skill" {
                if resource == "*" {
                    rules.skills.clear();
                }
                rules.skills.insert(resource.into(), access);
            } else if let Some(server) = action.strip_suffix("_*")
                && resource == "*"
            {
                rules.mcp.insert(server.into(), access);
            }
        }
    }
    Ok(())
}

/// The entries of a `tools` style field: a comma-separated string or a list.
fn tool_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(text)) => text.split(',').map(|tool| tool.trim().to_owned()).collect(),
        Some(Value::Sequence(list)) => list
            .iter()
            .filter_map(|tool| tool.as_str().map(str::to_owned))
            .collect(),
        _ => vec![],
    }
    .into_iter()
    .filter(|tool| !tool.is_empty())
    .collect()
}

/// The server a `disallowedTools` entry withholds, `mcp__<server>[__*]`.
fn blocked_server(tool: &str) -> Option<&str> {
    let server = tool.strip_prefix("mcp__")?;
    let server = server.strip_suffix("__*").unwrap_or(server);
    // `mcp__srv__tool` withholds one tool, not the server.
    (!server.is_empty() && server != "*" && !server.contains("__")).then_some(server)
}

fn read_claude(text: &str, rules: &mut AgentRules) -> Result<()> {
    let fields: Mapping = match front_matter(text) {
        Some((front, _)) => serde_yaml::from_str(front).context("Invalid agent front matter")?,
        None => Mapping::new(),
    };
    rules.description = fields
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .into();
    rules.mode = "subagent".into();
    for tool in tool_list(fields.get("disallowedTools")) {
        if let Some(server) = blocked_server(&tool) {
            rules.mcp.insert(server.into(), Access::Deny);
        }
    }
    Ok(())
}

fn read_codex(text: &str, rules: &mut AgentRules) -> Result<()> {
    let fields: toml::Table = toml::from_str(text).context("Invalid agent TOML")?;
    rules.description = fields
        .get("description")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .into();
    rules.mode = "subagent".into();
    for entry in fields
        .get("skills")
        .and_then(|skills| skills.get("config"))
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(name), Some(false)) = (
            entry.get("name").and_then(toml::Value::as_str),
            entry.get("enabled").and_then(toml::Value::as_bool),
        ) {
            rules.skills.insert(name.into(), Access::Deny);
        }
    }
    Ok(())
}

/// The rules of every agent file on this machine.
pub(super) fn collect(files: &[FileView]) -> Vec<AgentRules> {
    files
        .iter()
        .filter(|file| is_agent(&file.path))
        .filter_map(|file| {
            let (harness, _) = parse_setup(&file.setup).ok()?;
            let absolute = file.absolute.as_ref()?;
            let text = std::fs::read_to_string(absolute).ok()?;
            let mut rules = AgentRules {
                key: file.key.clone(),
                setup: file.setup.clone(),
                path: file.path.clone(),
                name: absolute.file_stem()?.to_string_lossy().into_owned(),
                ..AgentRules::default()
            };
            match harness {
                Harness::Claude => read_claude(&text, &mut rules).ok()?,
                Harness::Opencode => read_opencode(&text, &mut rules).ok()?,
                Harness::Codex => read_codex(&text, &mut rules).ok()?,
                Harness::Hermes | Harness::Antigravity => return None,
            }
            Some(rules)
        })
        .collect()
}

/// Remove a top-level YAML key and everything nested under it.
fn without_key(front: &str, key: &str) -> String {
    let mut kept = String::new();
    let mut skipping = false;
    for line in front.lines() {
        if skipping && (line.starts_with([' ', '\t', '-']) || line.trim().is_empty()) {
            continue;
        }
        skipping = line
            .strip_prefix(key)
            .is_some_and(|rest| rest.starts_with(':'));
        if !skipping {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

fn write_opencode(
    text: &str,
    kind: AccessKind,
    name: &str,
    access: Option<Access>,
) -> Result<String> {
    let (front, rest) = front_matter(text).context("This agent file has no front matter")?;
    let fields: Mapping = serde_yaml::from_str(front).context("Invalid agent front matter")?;
    let action = match kind {
        AccessKind::Skill => "skill".to_owned(),
        AccessKind::Mcp => format!("{name}_*"),
    };
    let (key, value) = if let Some(map) = fields.get("permission").and_then(Value::as_mapping) {
        let mut map = map.clone();
        match kind {
            AccessKind::Skill => {
                let mut skills = match map.get("skill") {
                    Some(Value::Mapping(each)) => each.clone(),
                    Some(Value::String(effect)) => {
                        Mapping::from_iter([("*".into(), effect.as_str().into())])
                    }
                    _ => Mapping::new(),
                };
                match access {
                    Some(access) => {
                        skills.insert(name.into(), access.name().into());
                    }
                    None => {
                        skills.remove(name);
                    }
                }
                map.insert("skill".into(), Value::Mapping(skills));
            }
            AccessKind::Mcp => match access {
                Some(access) => {
                    map.insert(action.as_str().into(), access.name().into());
                }
                None => {
                    map.remove(action.as_str());
                }
            },
        }
        ("permission", Value::Mapping(map))
    } else {
        let resource = match kind {
            AccessKind::Skill => name,
            AccessKind::Mcp => "*",
        };
        let mut list = fields
            .get("permissions")
            .and_then(Value::as_sequence)
            .cloned()
            .unwrap_or_default();
        list.retain(|rule| {
            !(rule.get("action").and_then(Value::as_str) == Some(action.as_str())
                && rule.get("resource").and_then(Value::as_str).unwrap_or("*") == resource)
        });
        if let Some(access) = access {
            list.push(Value::Mapping(Mapping::from_iter([
                ("action".into(), action.as_str().into()),
                ("resource".into(), resource.into()),
                ("effect".into(), access.name().into()),
            ])));
        }
        ("permissions", Value::Sequence(list))
    };
    let mut front = without_key(front, key);
    let empty = value.as_sequence().is_some_and(Vec::is_empty);
    if !empty {
        let block = Mapping::from_iter([(key.into(), value)]);
        front.push_str(&serde_yaml::to_string(&block)?);
    }
    Ok(format!("---\n{front}{rest}"))
}

fn write_claude(text: &str, name: &str, access: Option<Access>) -> Result<String> {
    ensure!(
        matches!(access, None | Some(Access::Deny)),
        "Claude Code agents can only withhold an MCP server"
    );
    ensure!(
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')),
        "Invalid MCP server name"
    );
    let (front, rest) = front_matter(text).context("This agent file has no front matter")?;
    let fields: Mapping = serde_yaml::from_str(front).context("Invalid agent front matter")?;
    let as_list = matches!(fields.get("disallowedTools"), Some(Value::Sequence(_)));
    let mut tools = tool_list(fields.get("disallowedTools"));
    tools.retain(|tool| blocked_server(tool) != Some(name));
    if access == Some(Access::Deny) {
        tools.push(format!("mcp__{name}"));
    }
    let mut front = without_key(front, "disallowedTools");
    if !tools.is_empty() {
        let value = if as_list {
            Value::Sequence(tools.into_iter().map(Value::String).collect())
        } else {
            Value::String(tools.join(", "))
        };
        front.push_str(&serde_yaml::to_string(&Mapping::from_iter([(
            "disallowedTools".into(),
            value,
        )]))?);
    }
    Ok(format!("---\n{front}{rest}"))
}

fn write_codex(text: &str, name: &str, access: Option<Access>) -> Result<String> {
    ensure!(
        access != Some(Access::Ask),
        "Codex skills can only be on or off"
    );
    let mut document: toml_edit::DocumentMut = text.parse().context("Invalid agent TOML")?;
    let skills = document
        .entry("skills")
        .or_insert_with(|| {
            let mut table = toml_edit::Table::new();
            table.set_implicit(true);
            toml_edit::Item::Table(table)
        })
        .as_table_mut()
        .context("`skills` in this agent file is not a table")?;
    let config = skills
        .entry("config")
        .or_insert_with(|| toml_edit::Item::ArrayOfTables(Default::default()))
        .as_array_of_tables_mut()
        .context("`skills.config` in this agent file has an unexpected form")?;
    config.retain(|entry| entry.get("name").and_then(|value| value.as_str()) != Some(name));
    if access == Some(Access::Deny) {
        let mut entry = toml_edit::Table::new();
        entry.insert("name", toml_edit::value(name));
        entry.insert("enabled", toml_edit::value(false));
        config.push(entry);
    }
    if config.is_empty() {
        skills.remove("config");
        if skills.is_empty() {
            document.remove("skills");
        }
    }
    Ok(document.to_string())
}

fn save(path: &Path, text: &str) -> Result<()> {
    let permissions = std::fs::metadata(path)?.permissions();
    let parent = path.parent().context("Invalid agent file path")?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(text.as_bytes())?;
    staged.as_file().set_permissions(permissions)?;
    staged.persist(path)?;
    Ok(())
}

/// Allow or block one skill or MCP server for one agent; `None` removes the
/// agent's own rule.
pub(super) fn set(
    setup: &str,
    path: &str,
    kind: AccessKind,
    name: &str,
    access: Option<Access>,
) -> Result<()> {
    let (harness, _) = parse_setup(setup)?;
    ensure!(
        is_agent(path),
        "Only agent files have their own permissions"
    );
    super::documents::document_kind(harness, path)?;
    ensure!(
        !name.is_empty() && !name.chars().any(char::is_control),
        "Invalid name"
    );
    let file = local_roots()?
        .get(setup)
        .context("That setup is not on this machine")?
        .path
        .join(path);
    ensure!(
        std::fs::symlink_metadata(&file)?.file_type().is_file(),
        "The agent file is not a regular file"
    );
    let text = std::fs::read_to_string(&file)?;
    let updated = match harness {
        Harness::Claude => {
            ensure!(
                kind == AccessKind::Mcp,
                "Claude Code agents have no per-skill rules"
            );
            write_claude(&text, name, access)?
        }
        Harness::Opencode => write_opencode(&text, kind, name, access)?,
        Harness::Codex => {
            ensure!(
                kind == AccessKind::Skill,
                "Codex agents always use the parent's MCP servers"
            );
            write_codex(&text, name, access)?
        }
        Harness::Hermes => anyhow::bail!("Hermes subagents have no rules of their own"),
        Harness::Antigravity => anyhow::bail!("Antigravity has no custom agents"),
    };
    save(&file, &updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules_of(text: &str, codex: bool) -> AgentRules {
        let mut rules = AgentRules::default();
        if codex {
            read_codex(text, &mut rules).unwrap();
        } else {
            read_opencode(text, &mut rules).unwrap();
        }
        rules
    }

    #[test]
    fn opencode_rules_are_added_and_removed_without_touching_the_rest() {
        let text = "---\n# mine\ndescription: Reviews\nmode: subagent\n---\nBody\n";
        let blocked =
            write_opencode(text, AccessKind::Skill, "deploy", Some(Access::Deny)).unwrap();
        let both = write_opencode(&blocked, AccessKind::Mcp, "search", Some(Access::Ask)).unwrap();
        assert!(both.starts_with("---\n# mine\n") && both.ends_with("---\nBody\n"));
        let rules = rules_of(&both, false);
        assert_eq!(rules.skills["deploy"], Access::Deny);
        assert_eq!(rules.mcp["search"], Access::Ask);
        assert_eq!(rules.mode, "subagent");
        let cleared = write_opencode(&both, AccessKind::Skill, "deploy", None).unwrap();
        let cleared = write_opencode(&cleared, AccessKind::Mcp, "search", None).unwrap();
        assert_eq!(cleared, text);
    }

    #[test]
    fn claude_agents_withhold_whole_mcp_servers() {
        let text = "---\nname: r\ndescription: Reviews # x\n---\nBody\n";
        let blocked = write_claude(text, "search", Some(Access::Deny)).unwrap();
        assert!(
            blocked.contains("disallowedTools: mcp__search") && blocked.ends_with("---\nBody\n")
        );
        let two = write_claude(&blocked, "docs", Some(Access::Deny)).unwrap();
        let mut rules = AgentRules::default();
        read_claude(&two, &mut rules).unwrap();
        assert_eq!(rules.mcp["search"], Access::Deny);
        assert_eq!(rules.mcp["docs"], Access::Deny);
        let listed = "---\ndescription: d\ndisallowedTools:\n  - Bash\n  - mcp__docs__*\n---\n";
        let mut rules = AgentRules::default();
        read_claude(listed, &mut rules).unwrap();
        assert_eq!(rules.mcp["docs"], Access::Deny);
        let cleared = write_claude(listed, "docs", None).unwrap();
        assert!(cleared.contains("- Bash") && !cleared.contains("mcp__"));
        assert_eq!(
            write_claude(&two, "docs", None)
                .and_then(|text| write_claude(&text, "search", None))
                .unwrap(),
            text
        );
        assert!(write_claude(text, "search", Some(Access::Ask)).is_err());
    }

    #[test]
    fn tool_level_rules_do_not_block_the_server() {
        let text =
            "---\ndescription: d\ndisallowedTools: mcp__docs__fetch, mcp__web__*, mcp__srv\n---\n";
        let mut rules = AgentRules::default();
        read_claude(text, &mut rules).unwrap();
        assert!(!rules.mcp.contains_key("docs"));
        assert_eq!(rules.mcp["web"], Access::Deny);
        assert_eq!(rules.mcp["srv"], Access::Deny);
        // Clearing a server keeps the unrelated tool rule.
        let cleared = write_claude(text, "docs", None).unwrap();
        assert!(cleared.contains("mcp__docs__fetch"));
        assert!(write_claude(text, "d\u{e9}j\u{e0}", Some(Access::Deny)).is_err());
    }

    #[test]
    fn codex_skills_are_turned_off_by_name() {
        let text = "name = \"r\" # keep\n";
        let blocked = write_codex(text, "deploy", Some(Access::Deny)).unwrap();
        assert!(blocked.contains("# keep") && blocked.contains("[[skills.config]]"));
        assert_eq!(rules_of(&blocked, true).skills["deploy"], Access::Deny);
        assert_eq!(write_codex(&blocked, "deploy", None).unwrap(), text);
        assert!(write_codex(text, "deploy", Some(Access::Ask)).is_err());
    }
}

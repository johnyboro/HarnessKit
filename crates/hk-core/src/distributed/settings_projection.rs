//! Project small native settings and declarations out of mixed config files.

use super::hermes_yaml;
use super::native_file::{read_regular, replace};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

const AGENT: &str = "agent";
const TURNS: &str = "max_turns";
const PLUGINS: &str = "plugins";
const ENABLED: &str = "enabled";

#[derive(Clone, Copy)]
pub(super) enum Setting<'a> {
    HermesMaxTurns,
    CodexPlugin(&'a str),
}

pub(super) struct LocalSetting {
    path: PathBuf,
    original: Option<String>,
    pub(super) content: Option<String>,
}

impl Setting<'_> {
    pub(super) fn read(self, root: &Path) -> Result<LocalSetting> {
        let filename = match self {
            Self::HermesMaxTurns => "config.yaml",
            Self::CodexPlugin(_) => "config.toml",
        };
        let path = root.join(filename);
        let original = read_regular(&path)?;
        let content = match (self, original.as_deref()) {
            (_, None) => None,
            (Self::HermesMaxTurns, Some(text)) => {
                let doc = hermes_yaml::parse(text)?;
                hermes_yaml::mapping(&doc, AGENT)?
                    .and_then(|agent| agent.get(TURNS))
                    .or_else(|| doc.get(TURNS))
                    .map(turns)
                    .transpose()?
                    .map(render_turns)
            }
            (Self::CodexPlugin(name), Some(text)) => {
                let document = parse_toml(text)?;
                let entry = table(document.get(PLUGINS))?.and_then(|plugins| plugins.get(name));
                table(entry)?
                    .and_then(|entry| entry.get(ENABLED))
                    .map(plugin_enabled)
                    .transpose()?
                    .map(|enabled| render_plugin(name, enabled))
            }
        };
        Ok(LocalSetting {
            path,
            original,
            content,
        })
    }

    pub(super) fn normalize(self, text: &str) -> Result<String> {
        match self {
            Self::HermesMaxTurns => Ok(render_turns(decode_turns(text)?)),
            Self::CodexPlugin(name) => Ok(render_plugin(name, decode_plugin(text, name)?)),
        }
    }

    pub(super) fn deploy(self, local: LocalSetting, text: &str) -> Result<()> {
        let rendered = match self {
            Self::HermesMaxTurns => {
                let turns = decode_turns(text)?;
                let seed = local.original.as_deref().unwrap_or("{}");
                let doc = hermes_yaml::parse(seed)?;
                let legacy = doc.contains_key(TURNS)
                    && hermes_yaml::mapping(&doc, AGENT)?
                        .is_none_or(|agent| !agent.contains_key(TURNS));
                hermes_yaml::set(
                    seed,
                    (!legacy).then_some(AGENT),
                    TURNS,
                    serde_yaml::Value::from(turns),
                    turns,
                )?
            }
            Self::CodexPlugin(name) => {
                let enabled = decode_plugin(text, name)?;
                let mut doc = parse_toml(local.original.as_deref().unwrap_or_default())?;
                let plugins = ensure_table(doc.as_table_mut(), PLUGINS)?;
                let plugin = ensure_table(plugins, name)?;
                let mut value = Value::from(enabled);
                if let Some(old) = plugin.get(ENABLED).and_then(Item::as_value) {
                    *value.decor_mut() = old.decor().clone();
                }
                plugin.insert(ENABLED, Item::Value(value));
                let rendered = doc.to_string();
                let parsed = parse_toml(&rendered)?;
                let plugin = table(parsed.get(PLUGINS))?.and_then(|plugins| plugins.get(name));
                ensure!(
                    table(plugin)?
                        .and_then(|plugin| plugin.get(ENABLED))
                        .map(plugin_enabled)
                        .transpose()?
                        == Some(enabled),
                    "The plugin declaration was not written"
                );
                rendered
            }
        };
        replace(&local.path, local.original.as_deref(), &rendered)
    }
}

fn turns(value: &serde_yaml::Value) -> Result<i64> {
    value
        .as_i64()
        .filter(|value| (1..=1000).contains(value))
        .context("Hermes max_turns must be an integer between 1 and 1000")
}

fn decode_turns(text: &str) -> Result<i64> {
    let doc = hermes_yaml::parse(text)?;
    let agent = hermes_yaml::mapping(&doc, AGENT)?.context("Missing agent mapping")?;
    ensure!(
        doc.len() == 1 && agent.len() == 1,
        "The Hermes fragment must contain only agent.max_turns"
    );
    turns(agent.get(TURNS).context("Missing agent.max_turns")?)
}

fn render_turns(turns: i64) -> String {
    format!("agent:\n  max_turns: {turns}\n")
}

fn parse_toml(text: &str) -> Result<DocumentMut> {
    text.parse()
        .map_err(|_| anyhow::anyhow!("Invalid Codex configuration TOML"))
}

fn table(item: Option<&Item>) -> Result<Option<&dyn TableLike>> {
    item.map(|item| {
        item.as_table_like()
            .context("Expected a Codex plugin configuration table")
    })
    .transpose()
}

fn ensure_table<'a>(parent: &'a mut dyn TableLike, name: &str) -> Result<&'a mut dyn TableLike> {
    if !parent.contains_key(name) {
        parent.insert(name, Item::Table(Table::new()));
    }
    parent
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .context("Expected a Codex plugin configuration table")
}

fn plugin_enabled(item: &Item) -> Result<bool> {
    item.as_bool()
        .context("Codex plugin enabled must be a boolean")
}

fn decode_plugin(text: &str, name: &str) -> Result<bool> {
    let doc = parse_toml(text)?;
    let plugins = table(doc.get(PLUGINS))?.context("Missing plugins table")?;
    let plugin = table(plugins.get(name))?.context("Missing selected plugin")?;
    ensure!(
        doc.len() == 1 && plugins.len() == 1 && plugin.len() == 1,
        "The fragment must contain only the selected plugin enabled declaration"
    );
    plugin_enabled(
        plugin
            .get(ENABLED)
            .context("Missing plugin enabled declaration")?,
    )
}

fn render_plugin(name: &str, enabled: bool) -> String {
    let mut doc = DocumentMut::new();
    doc[PLUGINS][name][ENABLED] = toml_edit::value(enabled);
    doc.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn projects_only_the_native_turn_budget() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.yaml");
        fs::write(
            &path,
            "# Local options\nmax_turns: 50\nagent:\n  other: preserved\n",
        )
        .unwrap();
        let setting = Setting::HermesMaxTurns;
        let local = setting.read(root.path()).unwrap();
        assert_eq!(local.content.as_deref(), Some("agent:\n  max_turns: 50\n"));
        setting.deploy(local, "agent:\n  max_turns: 75\n").unwrap();
        let rendered = fs::read_to_string(path).unwrap();
        assert!(rendered.contains("# Local options\nmax_turns: 75"));
        assert!(rendered.contains("other: preserved"));
        assert!(setting.normalize("agent:\n  max_turns: 0\n").is_err());
        assert!(
            setting
                .normalize("agent:\n  max_turns: 15\n  permission: unsafe\n")
                .is_err()
        );
    }

    #[test]
    fn plugin_declarations_do_not_export_local_configuration() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.toml");
        let original = "# Local config\n[plugins.\"test@local\"]\nenabled = false\n";
        fs::write(&path, format!("{original}local = 'not shared'\n")).unwrap();
        let setting = Setting::CodexPlugin("test@local");
        let local = setting.read(root.path()).unwrap();
        assert!(
            local
                .content
                .as_deref()
                .unwrap()
                .contains("enabled = false")
        );
        assert!(!local.content.as_deref().unwrap().contains("not shared"));
        setting
            .deploy(local, "[plugins.\"test@local\"]\nenabled = true\n")
            .unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            format!(
                "{}local = 'not shared'\n",
                original.replace("false", "true")
            )
        );
        assert!(
            setting
                .normalize("[plugins.\"test@local\"]\nenabled = true\ncommand = 'tool'\n")
                .is_err()
        );
    }
}

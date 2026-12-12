//! Read, edit and prove one remote MCP entry (`mcpServers.<name>`) of a native
//! JSON file that also holds credentials, such as `~/.claude.json` or
//! `mcp_config.json`. Only that entry is ever read or written. A deployment
//! edits it in place and refuses unless the rest of the file is provably
//! unchanged; if the owning program rewrites the file meanwhile, the edit is
//! re-applied to the fresh text a few times before giving up.

use super::native_file::{Changed, read_regular_max, replace_max, write_private_copy};
use anyhow::{Context, Result, ensure};
use jsonc_parser::cst::{CstObject, CstRootNode};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

const SERVERS: &str = "mcpServers";
const ATTEMPTS: u32 = 5;

/// Files that were already copied to the backup folder by this process.
static BACKED_UP: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

/// One harness's credential-free remote entry.
pub(super) trait Remote: Serialize + Sized {
    /// The harness name used in messages.
    const CONFIG: &'static str;
    /// Keys of the entry that must not be duplicated.
    const KEYS: &'static [&'static str];
    fn read(value: Value) -> Result<Self>;
}

fn unique(object: &CstObject, name: &str) -> Result<()> {
    ensure!(
        object
            .properties()
            .iter()
            .filter(|property| {
                property
                    .name()
                    .and_then(|name| name.decoded_value().ok())
                    .as_deref()
                    == Some(name)
            })
            .count()
            <= 1,
        "Duplicate MCP configuration key"
    );
    Ok(())
}

fn tree<R: Remote>(text: &str) -> Result<Value> {
    jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid {} JSON configuration", R::CONFIG))
}

fn parse<R: Remote>(text: &str, name: &str) -> Result<(CstRootNode, Option<Value>)> {
    let cst = CstRootNode::parse(text, &Default::default())
        .map_err(|_| anyhow::anyhow!("Invalid {} JSON configuration", R::CONFIG))?;
    let root = cst
        .object_value()
        .with_context(|| format!("{} configuration must be an object", R::CONFIG))?;
    unique(&root, SERVERS)?;
    if let Some(property) = root.get(SERVERS) {
        let object = property
            .object_value()
            .with_context(|| format!("{} mcpServers must be an object", R::CONFIG))?;
        unique(&object, name)?;
        if let Some(property) = object.get(name) {
            let entry = property
                .object_value()
                .context("MCP entry must be an object")?;
            for key in R::KEYS {
                unique(&entry, key)?;
            }
        }
    }
    let mut value = tree::<R>(text)?;
    let entry = value
        .get_mut(SERVERS)
        .and_then(Value::as_object_mut)
        .and_then(|servers| servers.remove(name));
    Ok((cst, entry))
}

fn fragment<R: Remote>(server: &R, name: &str) -> Result<String> {
    Ok(format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({SERVERS: {(name): server}}))?
    ))
}

fn decode_fragment<R: Remote>(text: &str, name: &str) -> Result<R> {
    let (cst, entry) = parse::<R>(text, name)?;
    let root = cst.object_value().context("Expected an object")?;
    ensure!(
        root.properties().len() == 1
            && root
                .object_value(SERVERS)
                .is_some_and(|servers| servers.properties().len() == 1),
        "MCP fragment must contain only the selected entry"
    );
    R::read(entry.context("MCP fragment is missing the selected entry")?)
}

pub(super) fn normalize<R: Remote>(text: &str, name: &str) -> Result<String> {
    fragment(&decode_fragment::<R>(text, name)?, name)
}

/// The file without the selected entry, for proving that nothing else changed.
fn without_entry<R: Remote>(text: &str, name: &str) -> Result<Value> {
    let mut value = tree::<R>(text)?;
    if let Some(servers) = value.get_mut(SERVERS).and_then(Value::as_object_mut) {
        servers.remove(name);
        if servers.is_empty() {
            value.as_object_mut().map(|root| root.remove(SERVERS));
        }
    }
    Ok(value)
}

/// Set the entry in place and prove that nothing else in the file changed.
fn edit<R: Remote>(original: &str, name: &str, server: &R) -> Result<String> {
    let (cst, _) = parse::<R>(original, name)?;
    let root = cst.object_value().context("Expected an object")?;
    let servers = root.object_value_or_set(SERVERS);
    let value = crate::deployer::to_cst_input(&serde_json::to_value(server)?);
    if let Some(property) = servers.get(name) {
        property.set_value(value);
    } else {
        servers.append(name, value);
    }
    let rendered = cst.to_string();
    let (_, entry) = parse::<R>(&rendered, name)?;
    ensure!(entry.is_some(), "MCP entry was not written");
    prove::<R>(original, &rendered, name)?;
    Ok(rendered)
}

/// Refuse unless the two texts differ only in the selected entry.
fn prove<R: Remote>(original: &str, rendered: &str, name: &str) -> Result<()> {
    ensure!(
        without_entry::<R>(original, name)? == without_entry::<R>(rendered, name)?,
        "Applying this change would alter other {} settings",
        R::CONFIG
    );
    Ok(())
}

pub(super) struct NativeFile<R> {
    path: PathBuf,
    original: Option<String>,
    max: usize,
    backups: Option<PathBuf>,
    pub(super) content: Option<String>,
    remote: PhantomData<R>,
}

impl<R: Remote> NativeFile<R> {
    /// `max` is the largest file accepted; `backups` is where a one-time
    /// private copy is kept before this process first edits an existing file.
    pub(super) fn read(
        path: PathBuf,
        name: &str,
        max: usize,
        backups: Option<PathBuf>,
    ) -> Result<Self> {
        let original = read_regular_max(&path, max)?;
        let (_, entry) = parse::<R>(original.as_deref().unwrap_or("{}"), name)?;
        let content = entry
            .map(|value| fragment(&R::read(value)?, name))
            .transpose()?;
        Ok(Self {
            path,
            original,
            max,
            backups,
            content,
            remote: PhantomData,
        })
    }

    pub(super) fn exists(&self) -> bool {
        self.original.is_some()
    }

    pub(super) fn deploy(self, name: &str, text: &str) -> Result<()> {
        let server = decode_fragment::<R>(text, name)?;
        let mut original = self.original;
        for attempt in 1..=ATTEMPTS {
            let rendered = edit(original.as_deref().unwrap_or("{}"), name, &server)?;
            if let (Some(text), Some(dir)) = (&original, &self.backups) {
                back_up_once(&self.path, dir, text)?;
            }
            match replace_max(&self.path, original.as_deref(), &rendered, self.max) {
                Err(error) if error.is::<Changed>() && attempt < ATTEMPTS => {
                    std::thread::sleep(Duration::from_millis(20 * u64::from(attempt)));
                    original = read_regular_max(&self.path, self.max)?;
                }
                result => return result,
            }
        }
        unreachable!("the last attempt returns")
    }
}

fn back_up_once(path: &Path, dir: &Path, text: &str) -> Result<()> {
    let mut done = BACKED_UP.lock().unwrap_or_else(|e| e.into_inner());
    if !done.contains(path) {
        let stem = path
            .file_name()
            .map_or_else(|| "native".into(), |n| n.to_string_lossy().into_owned());
        write_private_copy(dir, stem.trim_start_matches('.'), text)?;
        done.insert(path.to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize, Serialize)]
    struct Test {
        url: String,
    }

    impl Remote for Test {
        const CONFIG: &'static str = "Test";
        const KEYS: &'static [&'static str] = &["url"];
        fn read(value: Value) -> Result<Self> {
            Ok(serde_json::from_value(value)?)
        }
    }

    #[test]
    fn the_proof_accepts_only_changes_to_the_selected_entry() {
        let original = r#"{"a": 1, "mcpServers": {"x": {"url": "u"}, "y": {"env": {"T": "1"}}}}"#;
        let same = r#"{"a": 1, "mcpServers": {"x": {"url": "v"}, "y": {"env": {"T": "1"}}}}"#;
        assert!(prove::<Test>(original, same, "x").is_ok());
        for bad in [
            r#"{"a": 2, "mcpServers": {"x": {"url": "v"}, "y": {"env": {"T": "1"}}}}"#,
            r#"{"a": 1, "mcpServers": {"x": {"url": "v"}, "y": {"env": {"T": "2"}}}}"#,
            r#"{"a": 1, "mcpServers": {"x": {"url": "v"}}}"#,
            r#"{"a": 1, "b": 1, "mcpServers": {"x": {"url": "v"}, "y": {"env": {"T": "1"}}}}"#,
        ] {
            let error = prove::<Test>(original, bad, "x").unwrap_err().to_string();
            assert_eq!(
                error,
                "Applying this change would alter other Test settings"
            );
        }
    }

    #[test]
    fn a_deployment_keeps_comments_and_other_servers() {
        let original = "{\n // c\n \"mcpServers\": {\"y\": {\"env\": {\"T\": \"1\"}}}\n}";
        let rendered = edit(original, "x", &Test { url: "u".into() }).unwrap();
        assert!(rendered.contains("// c") && rendered.contains("\"T\": \"1\""));
    }
}

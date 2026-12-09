use anyhow::{Context, Result, ensure};
use serde_yaml::{Mapping, Value};
use std::str::FromStr;

pub(super) fn parse(text: &str) -> Result<Mapping> {
    let value: Value = serde_yaml::from_str(text)
        .map_err(|_| anyhow::anyhow!("Invalid Hermes YAML configuration"))?;
    match value {
        Value::Mapping(mapping) => Ok(mapping),
        Value::Null
            if text
                .lines()
                .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#')) =>
        {
            Ok(Mapping::new())
        }
        _ => anyhow::bail!("Hermes configuration must be a mapping"),
    }
}

pub(super) fn mapping<'a>(doc: &'a Mapping, key: &str) -> Result<Option<&'a Mapping>> {
    doc.get(key)
        .map(|value| {
            value
                .as_mapping()
                .with_context(|| format!("Hermes {key} must be a mapping"))
        })
        .transpose()
}

/// Edit a single YAML value without losing comments. Validate the entire
/// result semantically so aliases or formatting quirks cannot alter other fields.
pub(super) fn set(
    seed: &str,
    section: Option<&str>,
    field: &str,
    value: Value,
    syntax: impl yaml_edit::AsYaml,
) -> Result<String> {
    let mut expected = parse(seed)?;
    let yaml_text = if seed
        .lines()
        .all(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
    {
        format!("{seed}\n{{}}\n")
    } else {
        seed.to_owned()
    };
    let yaml = yaml_edit::YamlFile::from_str(&yaml_text)
        .map_err(|_| anyhow::anyhow!("Cannot edit Hermes YAML without changing its formatting"))?;
    let document = yaml
        .documents()
        .next()
        .context("Missing Hermes YAML document")?;
    if let Some(section) = section {
        let expected_section = expected
            .entry(Value::from(section))
            .or_insert_with(|| Value::Mapping(Mapping::new()))
            .as_mapping_mut()
            .with_context(|| format!("Hermes {section} must be a mapping"))?;
        expected_section.insert(Value::from(field), value);
        if document.get_mapping(section).is_none() {
            ensure!(
                document.set(section, yaml_edit::Mapping::new()),
                "Could not create Hermes configuration section"
            );
        }
        document
            .get_mapping(section)
            .context("Could not edit Hermes configuration section")?
            .set(field, syntax);
    } else {
        expected.insert(Value::from(field), value);
        ensure!(
            document.set(field, syntax),
            "Could not edit Hermes configuration"
        );
    }
    let rendered = yaml.to_string();
    ensure!(
        parse(&rendered)? == expected,
        "Refusing an update that changes unrelated Hermes settings"
    );
    Ok(rendered)
}

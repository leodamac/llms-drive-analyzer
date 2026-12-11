use anyhow::{anyhow, Result};
use std::fs;
use std::path::Path;
use toml_edit::{value, Array, DocumentMut, InlineTable, Item, Table};

const SERVER: &str = "llms-drive-analyzer";

pub fn prepare_codex_config(input: &Path, output: &Path) -> Result<()> {
    let original = fs::read_to_string(input)?;
    let executable = std::env::current_exe()?;
    if let Some(updated) = add_server(&original, &executable.to_string_lossy())? {
        fs::write(output, updated)?;
    }
    Ok(())
}

fn add_server(original: &str, executable: &str) -> Result<Option<String>> {
    let (bom, text) = match original.strip_prefix('\u{feff}') {
        Some(text) => ("\u{feff}", text),
        None => ("", original),
    };
    let mut document = text.parse::<DocumentMut>()?;
    let servers = document
        .entry("mcp_servers")
        .or_insert(Item::Table(Table::new()));
    let inline = servers.is_inline_table();
    let servers = servers
        .as_table_like_mut()
        .ok_or_else(|| anyhow!("mcp_servers must be a table"))?;
    if servers.get(SERVER).is_some() {
        return Ok(None);
    }

    let mut arguments = Array::new();
    arguments.push("mcp");
    if inline {
        let mut server = InlineTable::new();
        server.insert("command", executable.into());
        server.insert("args", arguments.into());
        servers.insert(SERVER, value(server));
    } else {
        let mut server = Table::new();
        server.insert("command", value(executable));
        server.insert("args", value(arguments));
        servers.insert(SERVER, Item::Table(server));
    }
    Ok(Some(format!("{bom}{document}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_registration_keeps_existing_settings_and_supports_windows_paths() {
        let executable = r"C:\Program Files\LLMs Drive Analyzer\llms-drive-analyzer.exe";
        for original in [
            "",
            "# Keep this comment\n[mcp_servers.other]\ncommand = 'other'\n",
            "mcp_servers = { other = { command = 'other' } }\n",
        ] {
            let updated = add_server(original, executable).unwrap().unwrap();
            let parsed = updated.parse::<DocumentMut>().unwrap();
            assert_eq!(
                parsed["mcp_servers"][SERVER]["command"].as_str(),
                Some(executable)
            );
            assert_eq!(
                parsed["mcp_servers"][SERVER]["args"]
                    .as_array()
                    .unwrap()
                    .get(0)
                    .and_then(toml_edit::Value::as_str),
                Some("mcp")
            );
            if original.contains("other") {
                assert_eq!(
                    parsed["mcp_servers"]["other"]["command"].as_str(),
                    Some("other")
                );
            }
            if original.starts_with('#') {
                assert!(updated.contains("# Keep this comment"));
            }
            assert!(add_server(&updated, "other executable").unwrap().is_none());
        }
        assert!(add_server("mcp_servers = 'invalid'", executable).is_err());
        assert!(add_server("[broken", executable).is_err());
    }
}

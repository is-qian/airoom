use crate::cli_protocols::{
    codex_app_server, effective_cli_tokens, spawn_ndjson_cli, write_ndjson,
};
use crate::error::{AiRoomError, Result};
use crate::models::{ModelOption, ProviderConfig, ProviderKind};
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, time::Duration};
use tokio_util::sync::CancellationToken;

pub(crate) async fn list(provider: &ProviderConfig, cwd: &Path) -> Result<Vec<ModelOption>> {
    let bin = |default| {
        let configured = provider.base_url.trim();
        if configured.is_empty() {
            default
        } else {
            configured
        }
    };
    let request = async {
        match provider.kind {
            ProviderKind::OpenAiCompatible => openai(provider).await,
            ProviderKind::CodexCli => codex(bin("codex"), provider, cwd).await,
            ProviderKind::ClaudeCli => claude(bin("claude"), cwd).await,
            ProviderKind::AgyCli => agy(bin("agy"), cwd).await,
            ProviderKind::Mock => Ok(vec![option(&provider.default_model, "")]),
        }
    };
    let mut models = tokio::time::timeout(Duration::from_secs(30), request)
        .await
        .map_err(|_| AiRoomError::Other("Model lookup timed out".into()))?
        .map_err(|_| AiRoomError::Other("Model lookup failed".into()))?;
    let mut ids = HashSet::new();
    models.retain(|m| !m.id.is_empty() && ids.insert(m.id.clone()));
    Ok(models)
}

fn option(id: &str, name: &str) -> ModelOption {
    let id = id.trim();
    let name = name.trim();
    ModelOption {
        id: id.into(),
        name: if name.is_empty() { id } else { name }.into(),
    }
}

fn parse_models(data: &Value, id_field: &str, name_field: &str) -> Result<Vec<ModelOption>> {
    let rows = data
        .as_array()
        .ok_or_else(|| AiRoomError::Other("Missing model list".into()))?;
    Ok(rows
        .iter()
        .filter(|row| row["hidden"] != true)
        .filter_map(|row| {
            let id = row[id_field].as_str().or_else(|| row["id"].as_str())?;
            Some(option(id, row[name_field].as_str().unwrap_or_default()))
        })
        .collect())
}

async fn openai(provider: &ProviderConfig) -> Result<Vec<ModelOption>> {
    let base = provider.base_url.trim().trim_end_matches('/');
    let mut request = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .get(format!("{base}/models"));
    if !provider.api_key.trim().is_empty() {
        request = request.bearer_auth(provider.api_key.trim());
    }
    let mut response = request.send().await?.error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err(AiRoomError::Other("Model list too large".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    let data: Value = serde_json::from_slice(&bytes)?;
    parse_models(&data["data"], "id", "name")
}

async fn codex(bin: &str, provider: &ProviderConfig, cwd: &Path) -> Result<Vec<ModelOption>> {
    let cancel = CancellationToken::new();
    let args = effective_cli_tokens(provider, "");
    let (mut proc, _) = codex_app_server::start_server(bin, &args, cwd, &cancel).await?;
    let mut models = Vec::new();
    let mut params = json!({});
    let mut cursors = HashSet::new();
    for id in 2.. {
        write_ndjson(
            &mut proc.stdin,
            &json!({
                "jsonrpc": "2.0", "id": id, "method": "model/list", "params": params,
            }),
        )
        .await?;
        let page = codex_app_server::wait_for_response(&mut proc.stdout_lines, id, &cancel).await?;
        models.extend(parse_models(&page["data"], "model", "displayName")?);
        let Some(cursor) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
            break;
        };
        if !cursors.insert(cursor.to_owned()) {
            break;
        }
        params["cursor"] = json!(cursor);
    }
    Ok(models)
}

async fn claude(bin: &str, cwd: &Path) -> Result<Vec<ModelOption>> {
    let args = [
        "--print",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--no-session-persistence",
    ]
    .map(String::from);
    let mut proc = spawn_ndjson_cli(bin, &args, cwd, false).await?;
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "type": "control_request", "request_id": "models",
            "request": { "subtype": "initialize" }
        }),
    )
    .await?;
    while let Some(line) = proc.stdout_lines.next_line().await? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let response = &message["response"];
        if message["type"] == "control_response" && response["request_id"] == "models" {
            return parse_models(&response["response"]["models"], "value", "displayName");
        }
    }
    Err(AiRoomError::Other(
        "Missing Claude initialize response".into(),
    ))
}

async fn agy(bin: &str, cwd: &Path) -> Result<Vec<ModelOption>> {
    let mut proc = spawn_ndjson_cli(bin, &["models".into()], cwd, false).await?;
    drop(proc.stdin);
    let mut models = Vec::new();
    while let Some(line) = proc.stdout_lines.next_line().await? {
        if let Some((id, name)) = line.split_once('\t') {
            models.push(option(id, name));
        }
    }
    if !proc.child.wait().await?.success() {
        return Err(AiRoomError::Other("Agy models failed".into()));
    }
    Ok(models)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_uses_visible_model_values_and_falls_back_to_id() {
        let rows = json!([
            {"id":"label","model":"small","displayName":"Small"},
            {"model":"internal","hidden":true},
            {"id":"other"},
            {"displayName":"Missing ID"}
        ]);
        assert_eq!(
            parse_models(&rows, "model", "displayName").unwrap(),
            [option("small", "Small"), option("other", "other")]
        );
    }

    #[test]
    fn claude_retains_the_cli_alias_for_custom_display_names() {
        let rows = json!([{"value":"sonnet","displayName":"Custom"}]);
        assert_eq!(
            parse_models(&rows, "value", "displayName").unwrap(),
            [option("sonnet", "Custom")]
        );
        assert!(parse_models(&Value::Null, "value", "displayName").is_err());
    }
}

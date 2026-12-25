use crate::cli_protocols::{
    codex_app_server, effective_cli_tokens, spawn_ndjson_cli, write_ndjson,
};
use crate::error::{AiRoomError, Result};
use crate::models::{ProviderConfig, ProviderKind};
use serde::Serialize;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AccountQuota {
    SignedOut,
    ApiKey,
    Available {
        plan: Option<String>,
        credits: Option<String>,
        windows: Vec<QuotaWindow>,
    },
}

#[derive(Debug, Serialize)]
pub struct QuotaWindow {
    group: String,
    label: String,
    minutes: Option<u64>,
    remaining_percent: f64,
    resets_at: Option<i64>,
}

pub(crate) async fn read(provider: &ProviderConfig, cwd: &Path) -> Result<AccountQuota> {
    let query = async {
        match provider.kind {
            ProviderKind::CodexCli => codex(provider, cwd).await,
            ProviderKind::AgyCli => agy(provider, cwd).await,
            _ => Err(AiRoomError::InvalidInput(
                "Unsupported quota provider".into(),
            )),
        }
    };
    // Raw CLI errors can contain account or configuration details.
    tokio::time::timeout(Duration::from_secs(20), query)
        .await
        .map_err(|_| AiRoomError::Other("Quota lookup timed out".into()))?
        .map_err(|_| AiRoomError::Other("Quota lookup failed".into()))
}

async fn codex(provider: &ProviderConfig, cwd: &Path) -> Result<AccountQuota> {
    let bin = provider.base_url.trim();
    let args = effective_cli_tokens(provider, "");
    let cancel = CancellationToken::new();
    let (mut proc, _) = codex_app_server::start_server(
        if bin.is_empty() { "codex" } else { bin },
        &args,
        cwd,
        &cancel,
    )
    .await?;
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0", "id": 2, "method": "account/read", "params": {"refreshToken": false}
        }),
    )
    .await?;
    let info = codex_app_server::wait_for_response(&mut proc.stdout_lines, 2, &cancel).await?;
    let account = &info["account"];
    if account.is_null() {
        return Ok(AccountQuota::SignedOut);
    }
    if account["type"] == "apiKey" {
        return Ok(AccountQuota::ApiKey);
    }
    write_ndjson(
        &mut proc.stdin,
        &json!({
            "jsonrpc": "2.0", "id": 3, "method": "account/rateLimits/read"
        }),
    )
    .await?;
    let data = codex_app_server::wait_for_response(&mut proc.stdout_lines, 3, &cancel).await?;
    Ok(parse_codex(&data, account))
}

fn parse_codex(data: &Value, account: &Value) -> AccountQuota {
    let mut buckets: Vec<_> = data["rateLimitsByLimitId"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, value)| (id.as_str(), value))
        .collect();
    if buckets.is_empty() {
        let legacy = &data["rateLimits"];
        buckets.push((legacy["limitId"].as_str().unwrap_or("codex"), legacy));
    }
    buckets.sort_by_key(|(id, _)| *id != "codex");
    let mut windows = Vec::new();
    let mut plan = account["planType"].as_str();
    let mut credits = None;
    for (id, bucket) in buckets {
        plan = plan.or_else(|| bucket["planType"].as_str());
        let credit = &bucket["credits"];
        if credit["unlimited"] != true && credit["hasCredits"] == true {
            credits = credits.or_else(|| credit["balance"].as_str());
        }
        let group = bucket["limitName"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        for label in ["primary", "secondary"] {
            let window = &bucket[label];
            let Some(used) = window["usedPercent"].as_f64().filter(|p| *p >= 0.0) else {
                continue;
            };
            windows.push(QuotaWindow {
                group: if group == "codex" { "Codex" } else { group }.into(),
                label: label.into(),
                minutes: window["windowDurationMins"].as_u64().filter(|n| *n > 0),
                remaining_percent: (100.0 - used).max(0.0),
                resets_at: window["resetsAt"].as_i64().filter(|t| *t > 0),
            });
        }
    }
    AccountQuota::Available {
        plan: plan.map(String::from),
        credits: credits.map(String::from),
        windows,
    }
}

async fn agy(provider: &ProviderConfig, cwd: &Path) -> Result<AccountQuota> {
    let bin = provider.base_url.trim();
    let args = ["usage".into(), "--json".into()];
    let mut proc =
        spawn_ndjson_cli(if bin.is_empty() { "agy" } else { bin }, &args, cwd, false).await?;
    drop(proc.stdin);
    let mut stdout = Vec::new();
    proc.stdout_lines
        .into_inner()
        .take(1024 * 1024)
        .read_to_end(&mut stdout)
        .await?;
    if stdout.len() == 1024 * 1024 || !proc.child.wait().await?.success() {
        return Err(AiRoomError::Other("Antigravity usage failed".into()));
    }
    parse_agy(&serde_json::from_slice(&stdout)?)
}

fn parse_agy(data: &Value) -> Result<AccountQuota> {
    let groups = data["command"]["data"]["groups"]
        .as_array()
        .ok_or_else(|| AiRoomError::Other("Missing quota groups".into()))?;
    let mut windows = Vec::new();
    for group in groups {
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            let Some(fraction) = bucket["remaining_fraction"]
                .as_f64()
                .filter(|p| (0.0..=1.0).contains(p))
            else {
                continue;
            };
            windows.push(QuotaWindow {
                group: group["name"].as_str().unwrap_or("Antigravity").into(),
                label: bucket["name"]
                    .as_str()
                    .or_else(|| bucket["window"].as_str())
                    .unwrap_or("")
                    .into(),
                minutes: match bucket["window"].as_str() {
                    Some("weekly") => Some(7 * 24 * 60),
                    Some("5h") => Some(300),
                    _ => None,
                },
                remaining_percent: fraction * 100.0,
                resets_at: bucket["reset_time"]
                    .as_str()
                    .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
                    .map(|t| t.timestamp()),
            });
        }
    }
    Ok(AccountQuota::Available {
        plan: None,
        credits: None,
        windows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_handles_multiple_limits_without_counting_the_legacy_copy() {
        let main = json!({
            "primary":{"usedPercent":30,"windowDurationMins":10080,"resetsAt":123},
            "secondary": null,
            "credits":{"hasCredits":true,"balance":"2.50"}
        });
        let data = json!({
            "rateLimits":main,
            "rateLimitsByLimitId":{"codex":main,"another":{
                "limitName":"Extra", "primary":{"usedPercent":102}, "secondary":{"usedPercent":0}
            }}
        });
        let quota = parse_codex(&data, &json!({"planType":"pro","email":"private"}));
        let result = serde_json::to_value(quota).unwrap();
        assert_eq!(result["status"], "available");
        assert_eq!(result["plan"], "pro");
        assert_eq!(result["credits"], "2.50");
        assert!(!result.to_string().contains("private"));
        let windows = result["windows"].as_array().unwrap();
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[0]["minutes"], 10080);
        assert_eq!(windows[0]["resets_at"], 123);
        assert_eq!(windows[0]["remaining_percent"], 70.0);
        assert_eq!(windows[1]["group"], "Extra");
        assert_eq!(windows[1]["remaining_percent"], 0.0);
        assert_eq!(windows[2]["remaining_percent"], 100.0);
    }

    #[test]
    fn legacy_codex_preserves_missing_values() {
        let data = json!({"rateLimitsByLimitId":{}, "rateLimits":{
            "primary":{"windowDurationMins":300}, "secondary":{"usedPercent":12.5}
        }});
        let AccountQuota::Available { windows, .. } = parse_codex(&data, &Value::Null) else {
            panic!()
        };
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].remaining_percent, 87.5);
        assert_eq!(windows[0].resets_at, None);
        assert_eq!(windows[0].minutes, None);
    }

    #[test]
    fn agy_fraction_is_already_remaining() {
        let data = json!({"command":{"data":{"groups":[{"name":"Models","buckets":[
            {"window":"weekly","remaining_fraction":0.25,"reset_time":"2026-01-01T00:00:00Z"},
            {"window":"5h","remaining_fraction":0},
            {"window":"5h"}
        ]}]}}});
        let AccountQuota::Available { windows, .. } = parse_agy(&data).unwrap() else {
            panic!()
        };
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].remaining_percent, 25.0);
        assert_eq!(windows[0].resets_at, Some(1767225600));
        assert_eq!(windows[1].remaining_percent, 0.0);
        assert_eq!(windows[1].minutes, Some(300));
        assert_eq!(windows[1].resets_at, None);
        assert!(parse_agy(&Value::Null).is_err());
    }
}

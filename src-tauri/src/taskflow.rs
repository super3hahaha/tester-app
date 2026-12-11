use crate::mantis::{MantisCustomField, MantisIssueDetail, MantisIssueSummary};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

const DEFAULT_BASE_URL: &str = "https://console.drojian.dev";
const LIST_PATH: &str = "/api/kpi/consoleAdmin/tm/bug/bug-manage/list";
const INFO_PATH: &str = "/api/kpi/consoleAdmin/tm/bug/bug-manage/info";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskFlowConfig {
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub bearer_token: String,
}

impl Default for TaskFlowConfig {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
            bearer_token: String::new(),
        }
    }
}

fn default_base_url() -> String {
    DEFAULT_BASE_URL.to_string()
}

fn config_path() -> PathBuf {
    dirs::home_dir()
        .unwrap()
        .join(".tester-app")
        .join("taskflow-config.json")
}

#[tauri::command]
pub fn get_taskflow_config() -> TaskFlowConfig {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn save_taskflow_config(config: TaskFlowConfig) -> Result<(), String> {
    let path = config_path();
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let normalized = TaskFlowConfig {
        base_url: normalize_base(&config.base_url),
        bearer_token: normalize_token(&config.bearer_token),
    };
    if normalized.base_url.is_empty() || normalized.bearer_token.is_empty() {
        return Err("中台地址和 Bearer Token 都不能为空".to_string());
    }
    let json = serde_json::to_string_pretty(&normalized).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("设置 Token 配置文件权限失败：{}", e))?;
    }
    Ok(())
}

fn normalize_base(base_url: &str) -> String {
    let trimmed = base_url.trim();
    let scheme_end = trimmed.find("://").map(|i| i + 3).unwrap_or(0);
    match trimmed[scheme_end..].find('/') {
        Some(rel_idx) => trimmed[..scheme_end + rel_idx]
            .trim_end_matches('/')
            .to_string(),
        None => trimmed.trim_end_matches('/').to_string(),
    }
}

fn normalize_token(token: &str) -> String {
    token
        .trim()
        .strip_prefix("Bearer ")
        .unwrap_or(token.trim())
        .trim()
        .to_string()
}

async fn taskflow_get(base_url: &str, token: &str, path_and_query: &str) -> Result<Value, String> {
    let base = normalize_base(base_url);
    let token = normalize_token(token);
    if base.is_empty() || token.is_empty() {
        return Err("请先填写中台地址和 Bearer Token".to_string());
    }
    let url = format!("{}{}", base, path_and_query);
    let response = reqwest::Client::new()
        .get(&url)
        .header("Accept", "application/json, text/plain, */*")
        .header("Authorization", format!("Bearer {}", token))
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Referer", format!("{}/task_flow/bug/index", base))
        .send()
        .await
        .map_err(|e| format!("请求中台 Bug 接口失败：{}", e))?;
    let status = response.status();
    let text = response.text().await.map_err(|e| e.to_string())?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err("中台 Token 已过期或无权访问，请从浏览器重新复制 Bearer Token".to_string());
    }
    if !status.is_success() {
        return Err(format!(
            "中台返回 {}：{}",
            status.as_u16(),
            truncate(&text, 300)
        ));
    }
    let data: Value = serde_json::from_str(&text)
        .map_err(|e| format!("解析中台响应失败：{}（原文：{}）", e, truncate(&text, 300)))?;
    let business_code = data.get("code").and_then(Value::as_i64);
    if matches!(business_code, Some(401 | 403)) {
        return Err("中台 Token 已过期或无权访问，请从浏览器重新复制 Bearer Token".to_string());
    }
    if business_code != Some(200) {
        let msg = as_str(data.get("msg"));
        return Err(if msg.is_empty() {
            "中台接口返回失败".to_string()
        } else {
            msg
        });
    }
    Ok(data)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect::<String>() + "…"
    }
}

fn as_id(v: Option<&Value>) -> Option<i64> {
    let value = v?;
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

fn as_str(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

fn project_name(issue: &Value) -> String {
    let direct = as_str(issue.get("project_name"));
    if !direct.is_empty() {
        return direct;
    }
    issue
        .get("projects")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn project_id(issue: &Value) -> i64 {
    as_id(issue.get("project_id"))
        .or_else(|| {
            issue
                .get("projects")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(|item| as_id(item.get("id")))
        })
        .unwrap_or(0)
}

fn parse_summary(issue: &Value) -> Option<MantisIssueSummary> {
    Some(MantisIssueSummary {
        id: as_id(issue.get("id"))?,
        summary: as_str(issue.get("title")),
        status: as_str(issue.get("status_name")),
        severity: as_str(issue.get("severity_name")),
        priority: as_str(issue.get("priority_name")),
        category: as_str(issue.get("bug_type_name")),
        version: as_str(issue.get("version_name")),
        fixed_in_version: String::new(),
        reporter: as_str(issue.get("reporter_name")),
        handler: as_str(issue.get("current_handler_text")),
        updated_at: as_str(issue.get("updated_at")),
        project_id: project_id(issue),
        project: project_name(issue),
    })
}

/// 中台没有单独提供给当前账号的项目清单接口；列表响应每条都带 projects，故分页
/// 拉全量后由前端按 project_id 分组。单页 200 条，最多 500 页是防御性上限。
#[tauri::command]
pub async fn list_taskflow_issues(
    base_url: String,
    bearer_token: String,
) -> Result<Vec<MantisIssueSummary>, String> {
    let page_size = 200usize;
    let mut collected = Vec::new();
    let mut total = usize::MAX;
    for page in 1..=500usize {
        let path = format!(
            "{}?tab=1&time_type=1&sort_field=created_at&sort_order=desc&page={}&page_size={}",
            LIST_PATH, page, page_size
        );
        let response = taskflow_get(&base_url, &bearer_token, &path).await?;
        if total == usize::MAX {
            total = response.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
        }
        let items = response
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let got = items.len();
        collected.extend(items.iter().filter_map(parse_summary));
        // 不能用 got < page_size 判断结束：服务端可能把请求的 200 静默压到更小
        // 的上限，此时 count 仍然告诉我们后面还有数据。
        if got == 0 || collected.len() >= total {
            return Ok(collected);
        }
    }
    Err(format!(
        "中台 Bug 数量超过分页安全上限（已读取 {} 条），请联系开发调整",
        collected.len()
    ))
}

fn html_to_text(html: &str) -> String {
    let mut output = String::new();
    let mut tag = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' if !in_tag => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let name = tag
                    .trim()
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    name.as_str(),
                    "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4"
                ) && !output.ends_with('\n')
                {
                    output.push('\n');
                }
            }
            _ if in_tag => tag.push(ch),
            _ => output.push(ch),
        }
    }
    let decoded = output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    decoded
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_custom_fields(issue: &Value) -> Vec<MantisCustomField> {
    issue
        .get("custom_fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|field| {
            let name = ["name", "field_name", "label"]
                .iter()
                .find_map(|key| field.get(*key).and_then(Value::as_str))?
                .to_string();
            let value = field
                .get("value")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    other => other.to_string(),
                })
                .unwrap_or_default();
            Some(MantisCustomField { name, value })
        })
        .collect()
}

#[tauri::command]
pub async fn get_taskflow_issue(
    base_url: String,
    bearer_token: String,
    issue_id: i64,
) -> Result<MantisIssueDetail, String> {
    let response = taskflow_get(
        &base_url,
        &bearer_token,
        &format!("{}?id={}", INFO_PATH, issue_id),
    )
    .await?;
    let issue = response
        .get("data")
        .filter(|v| v.is_object())
        .ok_or_else(|| format!("未找到中台 Bug #{}", issue_id))?;
    let handlers = issue
        .get("owners")
        .and_then(Value::as_array)
        .map(|owners| {
            owners
                .iter()
                .filter_map(|o| o.get("name").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("、")
        })
        .unwrap_or_default();
    Ok(MantisIssueDetail {
        id: as_id(issue.get("id")).unwrap_or(issue_id),
        summary: as_str(issue.get("title")),
        description: html_to_text(&as_str(issue.get("description"))),
        steps_to_reproduce: String::new(),
        additional_information: String::new(),
        project: project_name(issue),
        category: as_str(issue.get("bug_type_name")),
        status: as_str(issue.get("status_name")),
        severity: as_str(issue.get("severity_name")),
        priority: as_str(issue.get("priority_name")),
        reproducibility: as_str(issue.get("recurrence_name")),
        version: as_str(issue.get("version_name")),
        fixed_in_version: String::new(),
        reporter: as_str(issue.get("reporter_name")),
        handler: handlers,
        created_at: as_str(issue.get("created_at")),
        updated_at: as_str(issue.get("updated_at")),
        notes: Vec::new(),
        custom_fields: parse_custom_fields(issue),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_bearer_prefix() {
        assert_eq!(normalize_token(" Bearer abc.def "), "abc.def");
    }

    #[test]
    fn converts_description_html_to_lines() {
        assert_eq!(
            html_to_text("<p>操作步骤：</p><p>A &amp; B<br>结果</p>"),
            "操作步骤：\nA & B\n结果"
        );
    }

    #[test]
    fn parses_list_item_project_and_version() {
        let value: Value = serde_json::json!({
            "id": 20285,
            "title": "示例",
            "projects": [{"id": 406, "name": "Video to MP3"}],
            "version_name": "2.2.9",
            "status_name": "待解决"
        });
        let parsed = parse_summary(&value).unwrap();
        assert_eq!(parsed.project_id, 406);
        assert_eq!(parsed.project, "Video to MP3");
        assert_eq!(parsed.version, "2.2.9");
    }
}

//! OpenAI 兼容端点接入（设置页「AI 模型」分区用）。
//!
//! 设计约束：
//! - 请求全部走 Rust 侧 reqwest，不经 WebView fetch：避开自建/本地端点的 CORS 限制，
//!   并复用「常规」分区设置的网络代理（proxyRules）。
//! - 只做「拉取模型列表 / 最小调用测试」两件事，不在此处发真实业务请求、
//!   更不上传本机照片——照片始终不出本机。
//! - 密钥只放进 Authorization 头，绝不写进日志或错误信息（friendly_http_error 不回显响应体）。

use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// 请求超时：拉模型列表与最小测试都不该长时间卡住界面
const TIMEOUT: Duration = Duration::from_secs(30);

/// 规范化用户填的 API 基地址：只放行 http/https，去掉尾部斜杠，拒绝带认证信息的 URL。
/// 例如 `https://api.openai.com/v1/` → `https://api.openai.com/v1`。
pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请填写 API 地址（如 https://api.openai.com/v1）".into());
    }
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| {
        "API 地址格式不正确，请填完整地址，如 https://api.openai.com/v1".to_string()
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("API 地址只支持 http 或 https".into());
    }
    if parsed.host_str().is_none_or(|h| h.is_empty()) {
        return Err("API 地址缺少主机名".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("API 地址不要带账号密码，密钥请填在下方「API 密钥」里".into());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("API 地址不要带查询参数或锚点，请只填到 /v1 这一层".into());
    }
    let base = trimmed.trim_end_matches('/');
    Ok(base.to_string())
}

/// 拼接端点：基地址已去掉尾部斜杠，这里只补一段路径
pub fn join_endpoint(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// 解析 OpenAI 兼容的 `/models` 响应 `{ "data": [ { "id": "..." } ] }`。
/// 返回去重、排序后的模型 id 列表；排序让界面稳定，不随服务端返回顺序抖动。
pub fn parse_models_response(body: &Value) -> Vec<String> {
    let Some(data) = body.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut models: Vec<String> = data
        .iter()
        .filter_map(|item| {
            item.get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .collect();
    models.sort();
    models.dedup();
    models
}

/// 最小调用测试请求体：一个 token 就够验证鉴权、模型名与端点是否可用。
pub fn build_chat_payload(model: &str) -> Value {
    json!({
        "model": model,
        "messages": [{ "role": "user", "content": "ping" }],
        "max_tokens": 1,
        "stream": false
    })
}

/// 把网络 / HTTP 状态翻成可操作的中文提示；绝不回显响应体或请求头（可能含密钥）。
pub fn friendly_error(raw: &str, status: Option<u16>) -> String {
    if let Some(code) = status {
        return match code {
            400 => "请求被拒绝（400）：请检查 API 地址是否填到了 /v1，以及模型名是否正确。".into(),
            401 => "鉴权失败（401）：API 密钥无效或已过期，请核对后重试。".into(),
            403 => "无权限（403）：该密钥没有调用此模型或端点的权限。".into(),
            404 => {
                "接口不存在（404）：API 地址不对，通常应填到 /v1（如 https://api.openai.com/v1）。"
                    .into()
            }
            429 => "触发限流或余额不足（429）：请稍后再试，或检查服务商配额。".into(),
            500..=599 => format!("服务端错误（{code}）：服务商暂时不可用，请稍后重试。"),
            _ => format!("请求失败（HTTP {code}），请检查地址、密钥与模型名。"),
        };
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        return "请求超时：检查地址是否正确，或「常规」里设置的代理是否可用。".into();
    }
    if lower.contains("dns")
        || lower.contains("connection")
        || lower.contains("connect")
        || lower.contains("network")
        || lower.contains("error sending request")
    {
        return "连不上该地址：请检查网络、代理设置，以及服务是否已启动。".into();
    }
    if lower.contains("tls") || lower.contains("certificate") || lower.contains("ssl") {
        return "TLS 证书校验失败：请确认使用 https 且证书有效，自签名证书暂不支持。".into();
    }
    // 未知错误一律给通用提示，绝不回显原始报文（可能带请求头或密钥）
    "请求失败，请检查地址、密钥与网络设置。".into()
}

/// 按「常规」分区的代理规则构造 HTTP 客户端；空规则跟随系统默认代理。
fn build_client(proxy_rules: &str) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(TIMEOUT);
    let trimmed = proxy_rules.trim();
    if !trimmed.is_empty() {
        let proxy_url = format!("http://{trimmed}");
        let proxy = reqwest::Proxy::all(&proxy_url).map_err(|e| format!("代理地址无效：{e}"))?;
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|e| format!("创建网络客户端失败：{e}"))
}

/// 拉取模型列表：GET `{base}/models`，密钥非空时才带 Bearer（兼容 Ollama 等免鉴权本地服务）。
pub async fn fetch_models(
    base: &str,
    api_key: &str,
    proxy_rules: &str,
) -> Result<Vec<String>, String> {
    let base = normalize_base_url(base)?;
    let client = build_client(proxy_rules)?;
    let url = join_endpoint(&base, "models");
    let mut req = client.get(&url);
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| friendly_error(&e.to_string(), None))?;
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(friendly_error("", Some(status)));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| friendly_error(&e.to_string(), None))?;
    Ok(parse_models_response(&body))
}

/// 最小调用测试：POST `{base}/chat/completions`，成功返回耗时（毫秒）。
pub async fn test_api(
    base: &str,
    api_key: &str,
    model: &str,
    proxy_rules: &str,
) -> Result<u64, String> {
    let base = normalize_base_url(base)?;
    let model = model.trim();
    if model.is_empty() {
        return Err("请先选择或填写模型名".into());
    }
    let client = build_client(proxy_rules)?;
    let url = join_endpoint(&base, "chat/completions");
    let mut req = client.post(&url).json(&build_chat_payload(model));
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }
    let started = Instant::now();
    let resp = req
        .send()
        .await
        .map_err(|e| friendly_error(&e.to_string(), None))?;
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        return Err(friendly_error("", Some(status)));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| friendly_error(&e.to_string(), None))?;
    // 兼容部分网关只回 text/plain 或非标准结构：只要 200 且是合法 JSON 就认为调用成功
    if body.get("error").is_some() {
        return Err("接口返回了 error 字段，请检查密钥、模型名与服务商状态。".into());
    }
    Ok(started.elapsed().as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_base_url_accepts_http_and_https_and_trims_slash() {
        assert_eq!(
            normalize_base_url("  https://api.openai.com/v1/  ").unwrap(),
            "https://api.openai.com/v1"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:11434/v1").unwrap(),
            "http://127.0.0.1:11434/v1"
        );
    }

    #[test]
    fn normalize_base_url_rejects_empty_bad_scheme_and_embedded_credentials() {
        assert!(normalize_base_url("").is_err());
        assert!(normalize_base_url("ftp://example.com/v1").is_err());
        assert!(normalize_base_url("https://u:p@example.com/v1").is_err());
        assert!(normalize_base_url("https://api.openai.com/v1?x=1").is_err());
        assert!(normalize_base_url("not-a-url").is_err());
    }

    #[test]
    fn join_endpoint_avoids_double_slash() {
        assert_eq!(
            join_endpoint("https://a.com/v1/", "/models"),
            "https://a.com/v1/models"
        );
    }

    #[test]
    fn parse_models_response_dedups_sorts_and_ignores_bad_entries() {
        let body = json!({
            "object": "list",
            "data": [
                { "id": "gpt-4o" },
                { "id": "gpt-4o" },
                { "id": "  " },
                { "id": "gpt-4o-mini" },
                { "name": "no-id" }
            ]
        });
        assert_eq!(parse_models_response(&body), vec!["gpt-4o", "gpt-4o-mini"]);
        assert!(parse_models_response(&json!({})).is_empty());
    }

    #[test]
    fn build_chat_payload_is_minimal() {
        let body = build_chat_payload("gpt-4o-mini");
        assert_eq!(body["model"], "gpt-4o-mini");
        assert_eq!(body["max_tokens"], 1);
        assert_eq!(body["messages"][0]["role"], "user");
    }

    #[test]
    fn friendly_error_covers_status_codes_without_leaking_secrets() {
        assert!(friendly_error("", Some(401)).contains("密钥"));
        assert!(friendly_error("", Some(404)).contains("/v1"));
        assert!(friendly_error("error sending request", None).contains("连不上"));
        assert!(!friendly_error("sk-secret-123456", None).contains("sk-secret-123456"));
    }
}

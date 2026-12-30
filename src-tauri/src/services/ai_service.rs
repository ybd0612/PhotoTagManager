//! OpenAI 兼容端点接入（设置页「AI 模型」全局配置 + 「标签管理」自动打标签）。
//!
//! 设计约束：
//! - 请求全部走 Rust 侧 reqwest，不经 WebView fetch：避开自建/本地端点的 CORS 限制，
//!   并复用「常规」分区设置的网络代理（proxyRules）。
//! - 「AI 模型」分区只做「拉取模型列表 / 最小调用测试」；「标签管理」的 AI 自动打标签
//!   会把当前图片缩放成 JPEG data URL 发给视觉模型，结果仅返回前端**确认后才写 XMP**。
//! - 密钥只放进 Authorization 头，绝不写进日志或错误信息（friendly_http_error 不回显响应体）。

use std::path::Path;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde_json::{json, Value};

use super::thumbnail_service::{apply_orientation, decode_limited, read_orientation};

/// 文本请求超时：拉模型列表与最小测试都不该长时间卡住界面
const TIMEOUT: Duration = Duration::from_secs(30);
/// 视觉打标签超时：图片上传 + 推理比纯文本慢，给足余量但仍避免界面永久转圈
const VISION_TIMEOUT: Duration = Duration::from_secs(90);
/// 发给视觉模型的图片最长边：兼顾文字清晰度与 token/流量开销（OpenAI high detail 档为 1568）
const VISION_MAX_EDGE: u32 = 1568;
const VISION_JPEG_QUALITY: u8 = 82;
/// 一次打标签最多保留的标签数（与提示词「1～5 个」一致）
pub const MAX_TAGS: usize = 5;

/// 固定系统提示词（不可编辑）：把最终输出钉死成程序可稳定解析的格式。
/// 用户可编辑的提示词放在 user message 里，两者叠加后无论用户怎么写，
/// 最终都按「英文逗号分隔、只输出标签」回传，避免模型夹带解释把解析打挂。
pub const SYSTEM_TAG_PROMPT: &str = "你是图片标签提取器。必须严格遵守输出格式：只输出标签本身，1～5 个，用英文逗号分隔；只保留强相关、高置信度的短名词或名词短语，不强行凑数；按显著性与置信度从高到低稳定排序、固定选取最典型的一组，使同一张图片多次提取的结果保持一致。禁止输出任何解释、编号、分类标题、引号、代码块、Markdown 或其他文字；若无法识别，输出空字符串。";

/// 用户可在「标签管理」文本域里修改的提示词默认值。
/// 只放「怎么挑标签」的语义规则与参考风格；输出格式/数量/禁止解释由 SYSTEM_TAG_PROMPT 固定负责，
/// 两者分工不重叠，用户怎么改提示词都不会破坏程序解析。
pub const DEFAULT_USER_TAG_PROMPT: &str = r#"按以下语义规则为图片提取标签：
1. 优先级：场景载体 > 核心主体 > 类别 > 行为。
2. 粒度：优先大类；禁止颜色、人名、时间、细碎细节、形容词。
3. 相关性弱、可有可无的内容，不要作为标签。
参考风格：
群聊截图 → 工作记录,群聊截图,空压机,MQTT,调试
展品照片 → 博物馆,展柜,手工艺品,展品,相框
车内人像 → 公交车,人像,合影,乘客,车内"#;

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
fn build_client_with_timeout(
    proxy_rules: &str,
    timeout: Duration,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(timeout);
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

fn build_client(proxy_rules: &str) -> Result<reqwest::Client, String> {
    build_client_with_timeout(proxy_rules, TIMEOUT)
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

/// 计算「先缩后转正」时视觉编码的缩放目标 (pre_w, pre_h)。
/// 与缩略图同一思路：先按旋转后的宽高把最长边压到 VISION_MAX_EDGE，再换回旋转前的宽高，
/// 保证最终尺寸与「先转正再等比缩放」一致，且避免全图先旋转带来的一次大图内存拷贝。
fn plan_vision_dims(w: u32, h: u32, orientation: u32) -> (u32, u32) {
    let rotates = matches!(orientation, 5..=8);
    let (rot_w, rot_h) = if rotates { (h, w) } else { (w, h) };
    let (dst_w, dst_h) = if rot_w.max(rot_h) > VISION_MAX_EDGE {
        let scale = VISION_MAX_EDGE as f64 / rot_w.max(rot_h) as f64;
        (
            ((rot_w as f64 * scale).round() as u32).max(1),
            ((rot_h as f64 * scale).round() as u32).max(1),
        )
    } else {
        (rot_w, rot_h)
    };
    if rotates {
        (dst_h, dst_w)
    } else {
        (dst_w, dst_h)
    }
}

/// 把本机图片编码成 OpenAI vision 的 `data:image/jpeg;base64,...`。
/// 受限解码 → EXIF 转正 → 长边压到 VISION_MAX_EDGE → JPEG 82，避免把几十 MB 原图直接上传。
pub fn encode_vision_image(abs_path: &str) -> Result<String, String> {
    let path = Path::new(abs_path);
    let ext = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let orientation = if matches!(ext.as_str(), "jpg" | "jpeg") {
        read_orientation(path).unwrap_or(1)
    } else {
        1
    };
    let img = decode_limited(path)
        .ok_or_else(|| "无法解码该图片，可能文件已损坏或格式不受支持".to_string())?;
    let (pre_w, pre_h) = plan_vision_dims(img.width(), img.height(), orientation);
    let rgb = img.into_rgb8();
    let scaled: image::RgbImage = if (rgb.width(), rgb.height()) != (pre_w, pre_h) {
        image::imageops::thumbnail(&rgb, pre_w, pre_h)
    } else {
        rgb
    };
    let scaled = apply_orientation(image::DynamicImage::ImageRgb8(scaled), orientation).into_rgb8();
    let mut out: Vec<u8> = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, VISION_JPEG_QUALITY);
    enc.encode(
        scaled.as_raw(),
        scaled.width(),
        scaled.height(),
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| format!("编码图片失败：{e}"))?;
    Ok(format!("data:image/jpeg;base64,{}", BASE64.encode(&out)))
}

/// 构造视觉打标签的 chat/completions 请求体：系统提示词钉死输出格式，用户提示词承载业务规则，
/// 图片走标准 OpenAI `image_url` data URL（兼容 Ollama / vLLM / DeepSeek 等）。
pub fn build_vision_payload(model: &str, user_prompt: &str, image_data_url: &str) -> Value {
    let user_text = if user_prompt.trim().is_empty() {
        DEFAULT_USER_TAG_PROMPT
    } else {
        user_prompt.trim()
    };
    json!({
        "model": model,
        "messages": [
            { "role": "system", "content": SYSTEM_TAG_PROMPT },
            { "role": "user", "content": [
                { "type": "text", "text": user_text },
                { "type": "image_url", "image_url": { "url": image_data_url } }
            ]}
        ],
        "temperature": 0,
        "top_p": 1,
        "max_tokens": 200,
        "stream": false
    })
}

/// 从 `/chat/completions` 响应里取 `choices[0].message.content`；兼容字符串与数组块两种形态。
fn extract_message_content(body: &Value) -> Option<String> {
    let content = body
        .get("choices")?
        .as_array()?
        .first()?
        .get("message")?
        .get("content")?;
    match content {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(""),
        ),
        _ => None,
    }
}

/// 清洗单个标签：去掉编号前缀、包裹引号、代码块围栏与尾部标点，过滤过长片段。
fn clean_tag(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_start_matches('`').trim();
    // 去掉 "1. " / "1、" / "- " 这类编号或列表符
    if let Some(rest) = s.strip_prefix("- ") {
        s = rest.trim();
    } else {
        let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let rest = &s[digits.len()..];
            for sep in [". ", "、", ".", "）", ")"] {
                if let Some(after) = rest.strip_prefix(sep) {
                    s = after.trim();
                    break;
                }
            }
        }
    }
    s = s.trim_matches(|c| {
        matches!(
            c,
            '`' | '"' | '\'' | '「' | '」' | '。' | '.' | '；' | ';' | ' '
        )
    });
    if s.is_empty() || s.chars().count() > 32 {
        return None;
    }
    // 夹带解释或标题的整句不当标签
    if s.contains('：') || s.contains(':') || s.contains('，') || s.contains(',') {
        return None;
    }
    Some(s.to_string())
}

/// 解析模型返回的标签串：兼容中英文逗号/换行/分号分隔、代码块、编号列表，去重保序，最多 5 个。
pub fn parse_tag_response(body: &Value) -> Vec<String> {
    let Some(content) = extract_message_content(body) else {
        return Vec::new();
    };
    let mut tags: Vec<String> = Vec::new();
    for part in content.split([',', '，', '、', '\n', '\r', ';']) {
        if let Some(tag) = clean_tag(part) {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
            if tags.len() >= MAX_TAGS {
                break;
            }
        }
    }
    tags
}

/// 归一化 AI 建议标签：去重保序、最多保留 5 个（与提示词「1～5 个」一致）。
/// IPC 入参来自前端，不能假设已清洗，这里兜底防止一次塞进过多标签。
pub fn normalize_suggested(suggested: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in suggested {
        let tag = raw.trim();
        if tag.is_empty() || tag.chars().count() > 32 {
            continue;
        }
        if !out.iter().any(|t| t == tag) {
            out.push(tag.to_string());
        }
        if out.len() >= MAX_TAGS {
            break;
        }
    }
    out
}

/// 计算 AI 标签「替换式」差量：
/// - `remove` = 上一次 AI 写入、当前仍存在、且本次不再建议的标签（只删 AI 自己的，不碰人工标签；
///   本次仍建议的标签保持原样，避免删了又不补回导致丢失）；
/// - `add` = 本次建议里当前还没有的标签。
///
/// 二者交给 `xmp_service::write_tags` 做差量写，最终标签 = 人工标签 ∪ 本次 AI 建议。
pub fn plan_ai_tag_replace(
    current: &[String],
    old_ai: &[String],
    suggested: &[String],
) -> (Vec<String>, Vec<String>) {
    let suggested = normalize_suggested(suggested);
    let remove: Vec<String> = old_ai
        .iter()
        .filter(|t| current.contains(t) && !suggested.contains(t))
        .cloned()
        .collect();
    let add: Vec<String> = suggested
        .iter()
        .filter(|t| !current.contains(t))
        .cloned()
        .collect();
    (add, remove)
}

/// AI 自动打标签：读本机图片 → 缩放编码 → POST `{base}/chat/completions` → 解析标签列表。
/// 只返回建议标签给前端确认，绝不在此处写 XMP（写入由用户确认后走 ai_tags_apply）。
pub async fn generate_tags(
    base: &str,
    api_key: &str,
    model: &str,
    proxy_rules: &str,
    abs_path: &str,
    user_prompt: &str,
) -> Result<Vec<String>, String> {
    let base = normalize_base_url(base)?;
    let model = model.trim();
    if model.is_empty() {
        return Err("请先在「AI 模型」中选择或填写模型名".into());
    }
    // 编码是纯 CPU / 磁盘操作，放到阻塞线程池，别占住 async runtime
    let image_data_url = {
        let path = abs_path.to_string();
        tauri::async_runtime::spawn_blocking(move || encode_vision_image(&path))
            .await
            .map_err(|e| format!("图片处理失败：{e}"))??
    };
    let client = build_client_with_timeout(proxy_rules, VISION_TIMEOUT)?;
    let url = join_endpoint(&base, "chat/completions");
    let payload = build_vision_payload(model, user_prompt, &image_data_url);
    let mut req = client.post(&url).json(&payload);
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }
    let resp = req
        .send()
        .await
        .map_err(|e| friendly_error(&e.to_string(), None))?;
    let status = resp.status().as_u16();
    if !resp.status().is_success() {
        if status == 400 {
            return Err("请求被拒绝（400）：当前模型可能不支持图片识别，请在「AI 模型」中换用视觉模型（如 gpt-4o、qwen-vl），并确认地址填到 /v1。".into());
        }
        return Err(friendly_error("", Some(status)));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| friendly_error(&e.to_string(), None))?;
    if body.get("error").is_some() {
        return Err("接口返回了 error 字段，请检查密钥、模型名与服务商状态。".into());
    }
    let tags = parse_tag_response(&body);
    if tags.is_empty() {
        return Err("模型没有返回可识别的标签，请换一张图片或调整提示词后重试。".into());
    }
    Ok(tags)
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

    #[test]
    fn plan_vision_dims_scales_longest_edge_and_respects_orientation() {
        // 横图 4000x3000 → 1568x1176
        assert_eq!(plan_vision_dims(4000, 3000, 1), (1568, 1176));
        // 旋转类 orientation=6：先按转正后 3000x4000 缩放得 1176x1568，再换回 (1568, 1176)
        assert_eq!(plan_vision_dims(4000, 3000, 6), (1568, 1176));
        // 小图不放大
        assert_eq!(plan_vision_dims(800, 600, 1), (800, 600));
    }

    #[test]
    fn build_vision_payload_pins_system_prompt_and_uses_data_url() {
        let body = build_vision_payload("gpt-4o", "自定义提示词", "data:image/jpeg;base64,AAAA");
        assert_eq!(body["model"], "gpt-4o");
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], SYSTEM_TAG_PROMPT);
        let user = &body["messages"][1]["content"];
        assert_eq!(user[0]["type"], "text");
        assert_eq!(user[0]["text"], "自定义提示词");
        assert_eq!(user[1]["type"], "image_url");
        assert_eq!(user[1]["image_url"]["url"], "data:image/jpeg;base64,AAAA");
        // 用户提示词留空时兜底到默认提示词，避免模型自由发挥
        let fallback = build_vision_payload("gpt-4o", "   ", "data:image/jpeg;base64,AAAA");
        assert_eq!(
            fallback["messages"][1]["content"][0]["text"],
            DEFAULT_USER_TAG_PROMPT
        );
    }

    #[test]
    fn system_and_user_prompts_do_not_overlap_on_output_format() {
        // 系统提示词独占输出格式契约，用户提示词只管语义规则与参考风格；
        // 一旦把格式/数量约束写进用户提示词，用户改写时就会与固定系统提示词打架。
        assert!(SYSTEM_TAG_PROMPT.contains("英文逗号分隔"));
        assert!(SYSTEM_TAG_PROMPT.contains("1～5 个"));
        assert!(DEFAULT_USER_TAG_PROMPT.contains("优先级"));
        assert!(DEFAULT_USER_TAG_PROMPT.contains("参考风格"));
        for format_clause in [
            "你是图片标签提取器",
            "英文逗号分隔",
            "1～5 个",
            "禁止输出解释",
        ] {
            assert!(
                !DEFAULT_USER_TAG_PROMPT.contains(format_clause),
                "用户提示词不该重复系统提示词的格式约束：{format_clause}"
            );
        }
    }

    #[test]
    fn parse_tag_response_cleans_formats_dedups_and_caps_at_five() {
        let body = json!({
            "choices": [{ "message": { "content": "```\n1. 工作记录, 群聊截图、空压机，MQTT;调试\n2. 工作记录\n「相框」\n```" } }]
        });
        assert_eq!(
            parse_tag_response(&body),
            vec!["工作记录", "群聊截图", "空压机", "MQTT", "调试"]
        );
        // 数组形态的 content（部分网关）
        let array_body = json!({
            "choices": [{ "message": { "content": [{ "type": "text", "text": "博物馆,展柜,展品" }] } }]
        });
        assert_eq!(
            parse_tag_response(&array_body),
            vec!["博物馆", "展柜", "展品"]
        );
        // 空响应不含标签
        assert!(
            parse_tag_response(&json!({ "choices": [{ "message": { "content": "" } }] }))
                .is_empty()
        );
        assert!(parse_tag_response(&json!({})).is_empty());
    }

    #[test]
    fn clean_tag_rejects_explanatory_sentences() {
        assert_eq!(clean_tag("  空压机  "), Some("空压机".into()));
        assert_eq!(clean_tag("「群聊截图」"), Some("群聊截图".into()));
        assert_eq!(clean_tag("说明：这是截图"), None);
        assert_eq!(clean_tag(""), None);
    }

    #[test]
    fn build_vision_payload_uses_deterministic_sampling() {
        let body = build_vision_payload("gpt-4o", "提示", "data:image/jpeg;base64,AAAA");
        assert_eq!(body["temperature"], json!(0));
        assert_eq!(body["top_p"], json!(1));
    }

    #[test]
    fn normalize_suggested_dedups_and_caps_at_five() {
        let raw: Vec<String> = ["甲", " 乙 ", "甲", "丙", "丁", "戊", "己"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            normalize_suggested(&raw),
            vec!["甲", "乙", "丙", "丁", "戊"]
        );
    }

    #[test]
    fn plan_ai_tag_replace_keeps_manual_tags_and_only_swaps_old_ai_tags() {
        // 当前标签：人工「空压机」+ 上次 AI「工作记录,群聊截图」
        let current: Vec<String> = ["空压机", "工作记录", "群聊截图"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let old_ai: Vec<String> = ["工作记录", "群聊截图"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        // 本次 AI 建议：「工作记录,调试」
        let suggested: Vec<String> = ["工作记录", "调试"].iter().map(|s| s.to_string()).collect();
        let (add, remove) = plan_ai_tag_replace(&current, &old_ai, &suggested);
        assert_eq!(add, vec!["调试"]);
        assert_eq!(remove, vec!["群聊截图"]);
        // 模拟写盘后的最终标签：人工标签未动，AI 部分被替换
        let mut final_tags: Vec<String> = current
            .iter()
            .filter(|t| !remove.contains(t))
            .cloned()
            .collect();
        final_tags.extend(add);
        assert_eq!(final_tags, vec!["空压机", "工作记录", "调试"]);

        // 用户手动删掉旧 AI 标签后，remove 不应复活它
        let current2: Vec<String> = ["空压机", "工作记录"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (add2, remove2) = plan_ai_tag_replace(&current2, &old_ai, &suggested);
        assert_eq!(add2, vec!["调试"]);
        assert_eq!(remove2, Vec::<String>::new());

        // 首次 AI 写入（old_ai 为空）时是纯追加，绝不删人工标签
        let (add3, remove3) = plan_ai_tag_replace(&["空压机".into()], &[], &suggested);
        assert_eq!(add3, vec!["工作记录", "调试"]);
        assert!(remove3.is_empty());
    }
}

//! 与 `shared/types.ts` 严格对齐的数据传输结构。
//! 字段名、语义、枚举取值都必须与前端一致 —— 前端 store、组件、测试都直接依赖这些形状，
//! 改一处必须同步改前端，否则就是"读着对、存着错"的隐性故障。

use serde::{Deserialize, Serialize};

/// IPC 统一响应信封，**序列化必须与前端 `IpcResult<T>` 完全一致**：
/// `{ ok: true, data }` / `{ ok: false, error: { code, message } }`。
/// derive 的 externally-tagged 形态是 `{"Ok":...}`，前端不认，所以手写 Serialize。
#[derive(Debug)]
pub enum IpcResult<T> {
    Ok(T),
    Err { code: String, message: String },
}

impl<T: serde::Serialize> serde::Serialize for IpcResult<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("IpcResult", 2)?;
        match self {
            IpcResult::Ok(data) => {
                s.serialize_field("ok", &true)?;
                s.serialize_field("data", data)?;
            }
            IpcResult::Err { code, message } => {
                s.serialize_field("ok", &false)?;
                s.serialize_field(
                    "error",
                    &serde_json::json!({ "code": code, "message": message }),
                )?;
            }
        }
        s.end()
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ImageFile {
    /// sha1(absPath) 前 16 位，全局唯一（与 Electron 扫描器同一算法）
    pub id: String,
    pub abs_path: String,
    /// 相对根目录路径，统一用 '/' 分隔
    pub rel_path: String,
    pub name: String,
    /// 小写扩展名，如 .jpg
    pub ext: String,
    pub size: u64,
    pub mtime_ms: u64,
    /// 所在目录相对路径（'' 表示根目录直接文件）
    pub dir_rel_path: String,
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FolderNode {
    /// '' 为根；子目录如 '2024/01'
    pub rel_path: String,
    pub name: String,
    pub direct_count: u32,
    /// 递归包含的图片总数（含全部后代）
    pub total_count: u32,
    pub hidden: bool,
    pub children_loaded: bool,
    pub children: Vec<FolderNode>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RootEntry {
    /// sha1(path) 前 8 位，稳定唯一
    pub id: String,
    pub path: String,
    /// 别名（默认目录名，可改）
    pub alias: String,
    pub added_at: u64,
    #[serde(default)]
    pub sort_order: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScanStats {
    /// 已扫描文件数（含非图片）
    pub scanned_files: u64,
    pub image_count: u64,
    pub total_files: u64,
    pub done: bool,
}

/// 扫描增量批（与前端 ScanBatch 一致；Rust 侧只发数据，不承载空字符串的 rootId）
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScanBatch {
    pub root_id: String,
    pub scan_id: String,
    #[serde(rename = "kind")]
    pub batch_kind: BatchKind,
    pub batch_index: u32,
    pub folders: Vec<FolderNode>,
    pub images: Vec<ImageFile>,
    pub stats: ScanStats,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BatchKind {
    Data,
    Progress,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HiddenFolderRecord {
    pub root_id: String,
    pub rel_path: String,
    pub hidden_at: u64,
}

/// XMP 标签读取结果
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TagInfo {
    pub abs_path: String,
    /// dc:subject 去重合并
    pub subjects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TagWriteRequest {
    pub abs_path: String,
    #[serde(default)]
    pub add: Vec<String>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set_label: Option<String>,
}

/// AI 标签替换写入请求：前端只传建议标签，由后端读旧 ai_tags 算差量，
/// 只替换上一次 AI 写入的标签、保留人工标签，并同步索引里的 ai_tags。
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AiTagApplyRequest {
    pub abs_path: String,
    #[serde(default)]
    pub suggested: Vec<String>,
}

/// 缩略图结果：Step 3 起只返回落盘路径（禁止 Base64 过 IPC）
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailResult {
    pub abs_path: String,
    /// 缓存目录下的 JPEG 绝对路径，前端经 convertFileSrc 加载
    pub file_path: String,
    pub width: u32,
    pub height: u32,
    pub source: ThumbSource,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThumbSource {
    Cache,
    Native,
    ExifTool,
    Placeholder,
}

/// 图片基本信息（与 shared/types.ts ImageInfo 对齐，含 2026-10-20 的 EXIF 面板扩展字段）
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImageInfo {
    pub abs_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_time_original: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    // ── 信息面板扩展字段：只给有值的键（界面靠"键存在与否"决定是否显示该行）──
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_time_original_with_offset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_modified: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub software: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focal_length: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shutter_speed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aperture: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_program: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metering_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exposure_compensation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_space: Option<String>,
}

/// 事件载荷：scan:start 的回执（与 Electron 返回 { rootId, rootPath, scanId } 一致）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScanStartPayload {
    pub root_id: String,
    pub root_path: String,
    pub scan_id: String,
}

/// 事件载荷：scan:done（worker 侧取消/异常不会有这条，由 service 合成）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScanDonePayload {
    pub root_id: String,
    pub root_path: String,
    pub scan_id: String,
    pub stats: ScanStats,
}

/// 事件载荷：scan:error
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ScanErrorPayload {
    pub code: String,
    pub message: String,
    pub root_id: String,
    pub scan_id: String,
}

/// 事件载荷：tags:batch-progress（{ done, total }）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BatchProgress {
    pub done: usize,
    pub total: usize,
}

/// tags:write-batch 返回值
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct BatchWriteResult {
    pub ok_count: u32,
    pub fail_count: u32,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub state: UpdateState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    Available,
    NotAvailable,
    Downloading,
    Downloaded,
    Error,
    DevMode,
}

/// OpenAI 兼容端点配置（settings.json 的 ai 段；与 UiPrefs 分开，避免偏好白名单混淆）
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

/// AI 自动标签化配置（settings.json 的 aiTag 段）。
/// `system_prompt` 与 `default_user_prompt` 由程序固定，随 IPC 返回给界面只读展示/恢复默认，
/// 不落盘、也不接受前端覆盖，保证界面看到的与实际发给模型的是同一份。
#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AiTagSettings {
    pub user_prompt: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system_prompt: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default_user_prompt: String,
}

/// 最小调用测试的返回结果
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AiTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub message: String,
}

/// 视图偏好（settings.json 的 ui 段）
/// `#[serde(default)]`：老配置缺新字段时按默认值补齐，不整段丢弃
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct UiPrefs {
    pub sort_key: String,
    pub sort_dir: String,
    pub thumb_size: String,
    pub proxy_rules: String,
    pub tree_collapsed: bool,
    pub filter_bar_visible: bool,
    pub exif_panel_expanded: bool,
}

/// 与 shared/types.ts 的 DEFAULT_UI_PREFS 逐项对齐（filterBarVisible/exifPanelExpanded 是 true）
impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            sort_key: "name".into(),
            sort_dir: "asc".into(),
            thumb_size: "small".into(),
            proxy_rules: String::new(),
            tree_collapsed: false,
            filter_bar_visible: true,
            exif_panel_expanded: true,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TrashResult {
    pub trashed: Vec<String>,
    pub failed: Vec<TrashFailure>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TrashFailure {
    pub abs_path: String,
    pub reason: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RenameFileRequest {
    pub abs_path: String,
    /// 新文件名主体（不含扩展名）
    pub new_stem: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RenameFileResult {
    pub id: String,
    pub abs_path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime_ms: u64,
}

#[cfg(test)]
mod tests {
    use super::AiTagSettings;

    #[test]
    fn ai_tag_settings_serialize_full_for_ipc_but_skip_empty_for_disk() {
        // IPC 返回带固定提示词：三个字段都要给前端，否则前端 .trim() 会崩
        let full = AiTagSettings {
            user_prompt: "自定义".into(),
            system_prompt: "固定系统提示词".into(),
            default_user_prompt: "默认用户提示词".into(),
        };
        let v = serde_json::to_value(&full).unwrap();
        assert_eq!(v["userPrompt"], "自定义");
        assert_eq!(v["systemPrompt"], "固定系统提示词");
        assert_eq!(v["defaultUserPrompt"], "默认用户提示词");

        // 落盘时 system/default 为空串：跳过，不写进 settings.json
        let disk = AiTagSettings {
            user_prompt: "自定义".into(),
            system_prompt: String::new(),
            default_user_prompt: String::new(),
        };
        let v = serde_json::to_value(&disk).unwrap();
        assert_eq!(v["userPrompt"], "自定义");
        assert!(v.get("systemPrompt").is_none());
        assert!(v.get("defaultUserPrompt").is_none());
    }
}

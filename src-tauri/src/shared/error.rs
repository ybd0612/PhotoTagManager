//! 统一错误类型。`#[tauri::command]` 的返回值一律经 `IpcResult` 信封，
//! 不让异常穿透到前端；`kind()` 用于把错误归类，保持与前端 `shared/updateError.ts` 相同的分类口径。

use thiserror::Error;

#[derive(Debug, Error)]
#[allow(dead_code)] // Update / ScanCancelled 为后续错误归类预留，保留与前端错误码口径一致
pub enum PtmError {
    #[error("{0}")]
    Io(#[from] std::io::Error),

    #[error("{0}")]
    Json(#[from] serde_json::Error),

    #[error("文件不存在：{0}")]
    NotFound(String),

    #[error("文件只读，无法写入：{0}")]
    ReadOnly(String),

    #[error("不支持的格式：{0}")]
    UnsupportedFormat(String),

    #[error("{0}")]
    InvalidInput(String),

    #[error("路径不在已添加的根目录内：{0}")]
    OutsideRoot(String),

    #[error("{0}")]
    Xmp(String),

    #[error("{0}")]
    Update(String),

    #[error("扫描线程已取消")]
    ScanCancelled,
}

/// 映射到与前端一致的错误码，便于前端做分支与提示。
pub fn to_code(err: &PtmError) -> &'static str {
    match err {
        PtmError::NotFound(_) => "FILE_NOT_FOUND",
        PtmError::ReadOnly(_) => "READONLY_FILE",
        PtmError::UnsupportedFormat(_) => "UNSUPPORTED_FORMAT",
        PtmError::OutsideRoot(_) => "OUTSIDE_ROOT",
        PtmError::ScanCancelled => "SCAN_CANCELLED",
        _ => "IPC_ERROR",
    }
}

pub type PtmResult<T> = Result<T, PtmError>;

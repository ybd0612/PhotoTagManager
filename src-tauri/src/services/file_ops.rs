//! 文件操作（替代 electron 的 file:trash / file:rename / clipboard:*）。
//! - 写操作一律先过路径守卫（is_inside_root）
//! - 重命名只改文件名主体、扩展名沿用原文件；仅大小写变体走两步改名（Windows 大小写不敏感）
//! - 回收站用 trash crate（失败即报错，不退化为永久删除）
//! - 剪贴板：复制文件用标准 CF_HDROP（含 DROPFILES 头），复制文本用 CF_UNICODETEXT

use std::fs;
use std::path::PathBuf;

use crate::shared::error::{PtmError, PtmResult};
use crate::shared::guards::is_inside_root;
use crate::shared::types::{RenameFileRequest, RenameFileResult, TrashFailure, TrashResult};

/// 校验路径在根内；不在则拒绝
fn guard(abs_path: &str, root_paths: &[String]) -> PtmResult<PathBuf> {
    if !is_inside_root(abs_path, root_paths) {
        return Err(PtmError::OutsideRoot(abs_path.to_string()));
    }
    Ok(PathBuf::from(abs_path))
}

/// 送回收站（逐张收集失败项，不中断整批）
pub fn trash(abs_paths: &[String], root_paths: &[String]) -> TrashResult {
    let mut trashed: Vec<String> = Vec::new();
    let mut failed: Vec<TrashFailure> = Vec::new();
    for abs in abs_paths {
        match guard(abs, root_paths).and_then(|p| {
            if !p.exists() {
                return Err(PtmError::NotFound(abs.clone()));
            }
            trash::delete(&p).map_err(|e| PtmError::InvalidInput(e.to_string()))
        }) {
            Ok(()) => trashed.push(abs.clone()),
            Err(e) => failed.push(TrashFailure {
                abs_path: abs.clone(),
                reason: e.to_string(),
            }),
        }
    }
    TrashResult { trashed, failed }
}

/// 复制文件到剪贴板（CF_HDROP，可在资源管理器直接粘贴）
pub fn copy_files(abs_paths: &[String], root_paths: &[String]) -> PtmResult<usize> {
    let valid: Vec<PathBuf> = abs_paths
        .iter()
        .filter_map(|p| guard(p, root_paths).ok().filter(|pb| pb.exists()))
        .collect();
    if valid.is_empty() {
        return Ok(0);
    }
    clipboard_set_files(&valid)?;
    Ok(valid.len())
}

/// 复制纯文本到剪贴板（状态栏复制目录路径）
pub fn copy_text(text: &str) -> PtmResult<()> {
    if text.is_empty() {
        return Err(PtmError::InvalidInput("text 不能为空".into()));
    }
    clipboard_set_text(text)
}

/// 重命名单个图片文件：保留原扩展名；仅大小写变体走两步改名。
pub fn rename_file(req: &RenameFileRequest, root_paths: &[String]) -> PtmResult<RenameFileResult> {
    let path = guard(&req.abs_path, root_paths)?;
    if !path.exists() {
        return Err(PtmError::NotFound(req.abs_path.clone()));
    }
    let st = fs::metadata(&path)?;
    if st.permissions().readonly() {
        return Err(PtmError::ReadOnly(req.abs_path.clone()));
    }
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let raw = strip_known_ext(&req.new_stem, &ext);
    let stem = validate_file_stem(&raw, &ext)?;
    let new_name = format!("{stem}{ext}");
    let dir = path
        .parent()
        .ok_or_else(|| PtmError::InvalidInput("无父目录".into()))?;
    let new_path = dir.join(&new_name);

    let same_exact = path == new_path;
    let same_ci = path.to_string_lossy().to_ascii_lowercase()
        == new_path.to_string_lossy().to_ascii_lowercase();
    if !same_exact {
        if same_ci {
            // 仅大小写变体：Windows 上直接 rename 同名会失败，走两步
            let tmp = dir.join(format!(
                ".ptm-rename-{}-{}{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos())
                    .unwrap_or(0),
                ext
            ));
            fs::rename(&path, &tmp)?;
            if let Err(e) = fs::rename(&tmp, &new_path) {
                // 第二段失败把文件挪回原名，别丢在临时名上
                let _ = fs::rename(&tmp, &path);
                return Err(PtmError::Io(e));
            }
        } else {
            if new_path.exists() {
                return Err(PtmError::InvalidInput(format!(
                    "同名文件已存在：{new_name}"
                )));
            }
            fs::rename(&path, &new_path)?;
        }
    }

    let st2 = fs::metadata(&new_path)?;
    let mtime_ms = st2
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let abs_str = new_path.to_string_lossy().into_owned();
    Ok(RenameFileResult {
        id: crate::services::scan_service::image_id(&abs_str),
        abs_path: abs_str,
        name: new_name,
        ext: ext.to_ascii_lowercase(),
        size: st2.len(),
        mtime_ms,
    })
}

/// 剥掉用户连扩展名一起输入的部分（只剥原扩展名这一种）
fn strip_known_ext(input: &str, ext: &str) -> String {
    let text = input.trim();
    let suffix = ext.trim();
    if suffix.is_empty() {
        return text.to_string();
    }
    if text
        .to_ascii_lowercase()
        .ends_with(&suffix.to_ascii_lowercase())
    {
        text[..text.len() - suffix.len()].to_string()
    } else {
        text.to_string()
    }
}

/// 移植 shared/renameValidation.ts 的校验口径
fn validate_file_stem(raw_stem: &str, ext: &str) -> PtmResult<String> {
    let value = raw_stem.trim();
    if value.is_empty() {
        return Err(PtmError::InvalidInput("文件名不能为空".into()));
    }
    if value == "." || value == ".." {
        return Err(PtmError::InvalidInput("文件名不能是 . 或 ..".into()));
    }
    if value.chars().any(|c| {
        matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 0x20
    }) {
        return Err(PtmError::InvalidInput(
            "文件名不能包含 \\ / : * ? \" < > | 这些字符".into(),
        ));
    }
    let lower = value.to_ascii_lowercase();
    let reserved = matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || is_reserved_numbered(&lower, "com")
        || is_reserved_numbered(&lower, "lpt");
    if reserved {
        return Err(PtmError::InvalidInput(format!(
            "「{value}」是 Windows 保留名，换一个"
        )));
    }
    let total = value.encode_utf16().count() + ext.len();
    if total > 255 {
        return Err(PtmError::InvalidInput(
            "文件名太长（含扩展名最多 255 个字符）".into(),
        ));
    }
    Ok(value.to_string())
}

fn is_reserved_numbered(lower: &str, prefix: &str) -> bool {
    lower
        .strip_prefix(prefix)
        .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
}

// ───────────────────────────── 剪贴板（Windows） ─────────────────────────────

#[cfg(windows)]
fn clipboard_set_files(paths: &[PathBuf]) -> PtmResult<()> {
    use windows::Win32::System::Ole::CF_HDROP;

    // DROPFILES 头（20 字节）+ 双空结尾的 UTF-16 路径列表
    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt_x: u32,
        pt_y: u32,
        f_nc: i32,
        f_wide: i32,
    }
    let header_size = std::mem::size_of::<DropFiles>() as u32;
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.to_string_lossy().encode_utf16());
        wide.push(0);
    }
    wide.push(0);

    let mut bytes: Vec<u8> = Vec::with_capacity(header_size as usize + wide.len() * 2);
    let df = DropFiles {
        p_files: header_size,
        pt_x: 0,
        pt_y: 0,
        f_nc: 0,
        f_wide: 1,
    };
    // 安全：DropFiles 是 #[repr(C)] 纯整数结构，按字节拷贝不会读到未初始化内存
    let df_bytes = unsafe {
        std::slice::from_raw_parts(&df as *const DropFiles as *const u8, header_size as usize)
    };
    bytes.extend_from_slice(df_bytes);
    for w in &wide {
        bytes.extend_from_slice(&w.to_ne_bytes());
    }
    set_clipboard_bytes(CF_HDROP.0 as u32, &bytes)
}

#[cfg(windows)]
fn clipboard_set_text(text: &str) -> PtmResult<()> {
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let mut bytes: Vec<u8> = Vec::with_capacity(wide.len() * 2);
    for w in &wide {
        bytes.extend_from_slice(&w.to_ne_bytes());
    }
    set_clipboard_bytes(CF_UNICODETEXT.0 as u32, &bytes)
}

/// 分配 HGLOBAL 并写入剪贴板。成功之后内存所有权归系统（不再 free）；
/// 失败路径会泄漏这一小块可弃内存（windows 0.62 未导出 GlobalFree），桌面端几十字节可接受。
#[cfg(windows)]
fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> PtmResult<()> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
    };
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len())
            .map_err(|e| PtmError::InvalidInput(format!("分配剪贴板内存失败：{e}")))?;
        let base = GlobalLock(h) as *mut u8;
        if base.is_null() {
            return Err(PtmError::InvalidInput("锁定剪贴板内存失败".into()));
        }
        // 安全：bytes.len() 由 GlobalAlloc 分配的大小保证，base 非空已检查
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len());
        let _ = GlobalUnlock(h);

        OpenClipboard(None)
            .map_err(|_| PtmError::InvalidInput("剪贴板被其他程序占用，稍后再试".into()))?;
        let result = {
            let _ = EmptyClipboard();
            SetClipboardData(format, Some(HANDLE(h.0)))
                .map(|_| ())
                .map_err(|e| PtmError::InvalidInput(format!("写入剪贴板失败：{e}")))
        };
        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn clipboard_set_files(_paths: &[PathBuf]) -> PtmResult<()> {
    Err(PtmError::UnsupportedFormat(
        "当前平台不支持复制文件到剪贴板".into(),
    ))
}

#[cfg(not(windows))]
fn clipboard_set_text(_text: &str) -> PtmResult<()> {
    Err(PtmError::UnsupportedFormat(
        "当前平台不支持写入剪贴板".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stem_validation_matches_legacy_rules() {
        assert!(validate_file_stem("照片", ".jpg").is_ok());
        assert!(validate_file_stem("", ".jpg").is_err());
        assert!(validate_file_stem("con", ".jpg").is_err());
        assert!(validate_file_stem("COM1", ".jpg").is_err());
        assert!(validate_file_stem("a/b", ".jpg").is_err());
        // 用户连扩展名一起输入时只剥原扩展名（`2024.01.01 照片` 里的点照旧保留）
        assert_eq!(strip_known_ext("abc.JPG", ".jpg"), "abc");
        assert_eq!(
            strip_known_ext("2024.01.01 照片", ".jpg"),
            "2024.01.01 照片"
        );
    }
}

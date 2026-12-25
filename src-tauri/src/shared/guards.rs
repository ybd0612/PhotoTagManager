//! 路径守卫与图片扩展名判定，语义与 `shared/pathGuard.ts` / `shared/imageExt.ts` 一致。
//! 删除、重命名这类写操作的输入来自前端，必须先过守卫。

/// 与前端一致的图片扩展名白名单
pub const IMAGE_EXTENSIONS: &[&str] = &[
    ".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".heic", ".heif", ".raw",
    ".cr2", ".cr3", ".nef", ".arw", ".dng", ".orf", ".rw2",
];

pub fn is_image_file(name: &str) -> bool {
    match name.rfind('.') {
        Some(dot) if dot > 0 => {
            IMAGE_EXTENSIONS.contains(&name[dot..].to_ascii_lowercase().as_str())
        }
        _ => false,
    }
}

/// 统一成分隔符为 /、去掉尾部斜杠、小写（Windows 大小写不敏感）
fn normalize(p: &str) -> String {
    p.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn is_absolute(p: &str) -> bool {
    p.starts_with('/')
        || p.len() >= 2 && p.as_bytes()[1] == b':' && p.as_bytes()[0].is_ascii_alphabetic()
}

/// target 是否在任一 root 之内。
/// 注意：① `C:/PhotosEvil` 以 `C:/Photos` 开头但不是它里面的路径，必须比到分隔符；
/// ② root 自身不算"在里面"。
pub fn is_inside_root(target: &str, root_paths: &[String]) -> bool {
    let t = normalize(target);
    if t.is_empty() || !is_absolute(&t) {
        return false;
    }
    root_paths.iter().any(|raw| {
        let root = normalize(raw);
        !root.is_empty() && is_absolute(&root) && t.starts_with(&format!("{}/", root))
    })
}

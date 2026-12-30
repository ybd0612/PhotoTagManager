//! XMP 标签读写（替代 exiftool-vendored 的常驻 Perl 子进程）。
//!
//! 选型：读 EXIF 用 kamadak-exif；XMP 写回自己做容器层 packet 定位与定点改写。
//! 避开 rexiv2（GPL，传染性许可）与 adobe XMP SDK（拖 C++ 工具链，Windows 构建直接崩）。
//!
//! 存储语义与 `electron/services/xmpService.ts` 逐字节对齐（这是硬约束：老库里的标签必须还能读）：
//! - 标签写在自定义命名空间 `ptm:Tags`，值为 **JSON 数组字符串**（URI：https://phototagmanager.local/ptm/1.0/）
//! - 读：`ptm:Tags` 优先，回退 `dc:subject`（迁移前打的标签仍可见）；`xmp:Label` 单独保留
//! - 写：更新 `ptm:Tags` + **删除 dc:subject**（Windows 属性面板"标记"来源），保留 Label 与其他未知字段
//! - 写后校验 mtime，对不上用 filetime 改回（打标签不该让备份系统以为照片被改过）
//! - 错误码沿用原映射：READONLY_FILE / FILE_NOT_FOUND / UNSUPPORTED_FORMAT / EXIF_TOOL_ERROR

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::shared::error::{PtmError, PtmResult};
use crate::shared::types::{ImageInfo, TagInfo, TagWriteRequest};

pub const PTM_NS: &str = "https://phototagmanager.local/ptm/1.0/";
const XMP_NS_PREFIX: &[u8] = b"http://ns.adobe.com/xap/1.0/\x00";
const MTIME_TOLERANCE_MS: u64 = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Container {
    Jpeg,
    Png,
    Webp,
    Tiff,
    Other,
}

fn detect(path: &Path, buf: &[u8]) -> Container {
    // 先认魔数：扩展名改名不影响判断
    if buf.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Container::Jpeg;
    }
    if buf.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Container::Png;
    }
    if buf.starts_with(b"RIFF") && buf.get(8..12) == Some(b"WEBP") {
        return Container::Webp;
    }
    if buf.starts_with(b"II*\x00") || buf.starts_with(b"MM\x00*") {
        return Container::Tiff;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => Container::Jpeg,
        "png" => Container::Png,
        "webp" => Container::Webp,
        "tif" | "tiff" | "dng" | "cr2" | "nef" | "arw" | "orf" | "rw2" => Container::Tiff,
        _ => Container::Other,
    }
}

// ────────────────────────────── 读 ──────────────────────────────

/// 读取单张图片标签。
/// 读路径不解析容器：直接扫描文件里的 `<x:xmpmeta>` 段，JPEG/PNG/WebP/TIFF 通用。
pub fn read_tags(abs_path: &str) -> TagInfo {
    match read_packet(abs_path) {
        Ok(Some(packet)) => {
            let (subjects, label) = parse_packet(&packet);
            TagInfo {
                abs_path: abs_path.to_string(),
                subjects,
                label,
                ok: true,
                error: None,
            }
        }
        // 没有 XMP 段 = 干净文件，返回空标签而不是报错（与原实现一致）
        Ok(None) => TagInfo {
            abs_path: abs_path.to_string(),
            subjects: vec![],
            label: None,
            ok: true,
            error: None,
        },
        Err(err) => TagInfo {
            abs_path: abs_path.to_string(),
            subjects: vec![],
            label: None,
            ok: false,
            error: Some(map_error(&err)),
        },
    }
}

#[allow(dead_code)]
pub fn read_tags_bulk(abs_paths: &[String]) -> Vec<TagInfo> {
    abs_paths.iter().map(|p| read_tags(p)).collect()
}

/// 定向探测窗口大小：XMP packet 一般仅几百字节，本程序写 JPEG 时把 packet 放 SOI 后的 APP1
/// （文件头）、写 PNG 时放 IEND 前的 iTXt（文件尾）。只读头/尾两个窗口即可覆盖几乎所有图片，
/// 避免把几 MB~几十 MB 的像素数据整文件读进内存——这是 4000+ 张图启动读标签的主要 IO 来源。
const PROBE_BYTES: u64 = 256 * 1024;

/// 在文件字节里定位 XMP packet（返回字符串形式）。
/// 只探头部与尾部窗口；两窗口都无 `<x:xmpmeta` 起始标记时直接判定无 XMP，不读全文件。
/// 仅当出现起始标记但 packet 跨窗口未闭合时，才回退整文件读取兜底。
fn read_packet(abs_path: &str) -> PtmResult<Option<String>> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = fs::File::open(abs_path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            PtmError::NotFound(abs_path.to_string())
        } else {
            PtmError::Io(e)
        }
    })?;
    let len = file.metadata().map_err(PtmError::Io)?.len();
    let probe = len.min(PROBE_BYTES);

    let mut head = Vec::with_capacity(probe as usize);
    (&mut file)
        .take(probe)
        .read_to_end(&mut head)
        .map_err(PtmError::Io)?;
    if let Some(packet) = extract_packet(&head) {
        return Ok(Some(packet));
    }

    // PNG 的 iTXt 在 IEND 之前（文件尾）；小文件已被 head 完整覆盖，只有大文件才需再探尾。
    let mut tail: Vec<u8> = Vec::new();
    if len > probe {
        file.seek(SeekFrom::End(-(probe as i64)))
            .map_err(PtmError::Io)?;
        tail.reserve(probe as usize);
        (&mut file)
            .take(probe)
            .read_to_end(&mut tail)
            .map_err(PtmError::Io)?;
        if let Some(packet) = extract_packet(&tail) {
            return Ok(Some(packet));
        }
    }

    const START: &[u8] = b"<x:xmpmeta";
    let has_start = find_subslice(&head, START).is_some() || find_subslice(&tail, START).is_some();
    if !has_start {
        return Ok(None);
    }
    // 极端情况：packet 起始在窗口内但超过窗口仍未闭合，整文件读兜底
    let buf = fs::read(abs_path).map_err(PtmError::Io)?;
    Ok(extract_packet(&buf))
}

fn extract_packet(buf: &[u8]) -> Option<String> {
    const START: &[u8] = b"<x:xmpmeta";
    const END: &[u8] = b"</x:xmpmeta>";
    let start = find_subslice(buf, START)?;
    let end = find_subslice(&buf[start..], END)? + start + END.len();
    String::from_utf8_lossy(&buf[start..end])
        .into_owned()
        .into()
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// 从 packet 里抽 ptm:Tags（JSON 数组字符串属性）/ dc:subject / xmp:Label。
/// 手写定点解析（不引 XML 库）：XMP 属性形态固定，异常数据走兜底分支。
fn parse_packet(packet: &str) -> (Vec<String>, Option<String>) {
    let label = attr(packet, "xmp:Label").or_else(|| attr(packet, "Label"));

    // ① 本项目主存储：ptm:Tags="[&quot;a&quot;,&quot;b&quot;]"
    if let Some(raw) = attr(packet, "ptm:Tags")
        .or_else(|| attr(packet, "Tags"))
        .filter(|s| !s.trim().is_empty())
    {
        if let Ok(parsed) = serde_json::from_str::<Vec<serde_json::Value>>(&raw) {
            let out = dedup(
                parsed
                    .iter()
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect(),
            );
            if !out.is_empty() {
                return (out, label.filter(|l| !l.is_empty()));
            }
        }
        // 非 JSON：按分隔符兜底（历史脏数据）
        let out = dedup(
            raw.split(',')
                .map(|s| s.trim().trim_matches('"').to_string())
                .filter(|s| !s.is_empty())
                .collect(),
        );
        if !out.is_empty() {
            return (out, label.filter(|l| !l.is_empty()));
        }
    }

    // ② 回退旧 dc:subject（渐进迁移，迁移前打的标签仍可见）
    let subjects = li_items(packet, "dc:subject");
    (subjects, label.filter(|l| !l.is_empty()))
}

/// 取 `<rdf:Description ... 名称="值">` 属性（作用于第一个 Description 元素）。
/// 兼容双引号与单引号：ExifTool 等外部工具写 XMP 常用单引号（真实样本已验证）。
fn attr(packet: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let key = format!("{name}={quote}");
        if let Some(pos) = packet.find(&key) {
            let rest = &packet[pos + key.len()..];
            if let Some(close) = rest.find(quote) {
                return Some(unescape_xml(&rest[..close]));
            }
        }
    }
    None
}

/// 取 `<dc:subject><rdf:Bag><rdf:li>…</rdf:li></rdf:Bag></dc:subject>` 里的条目
fn li_items(packet: &str, container: &str) -> Vec<String> {
    let open = format!("<{container}>");
    let Some(start) = packet.find(&open) else {
        // 属性形态的单值 dc:subject 也要认（exiftool 有时写成 dc:subject="x"）
        if container == "dc:subject" {
            return attr(packet, "dc:subject")
                .map(|v| dedup(v.split(',').map(|s| s.trim().to_string()).collect()))
                .unwrap_or_default();
        }
        return vec![];
    };
    let Some(end) = packet[start..].find(&format!("</{container}>")) else {
        return vec![];
    };
    let inner = &packet[start..start + end];
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = inner[cursor..].find("<rdf:li") {
        let tag_start = cursor + rel;
        let Some(gt) = inner[tag_start..].find('>') else {
            break;
        };
        let body_start = tag_start + gt + 1;
        let Some(close) = inner[body_start..].find("</rdf:li>") else {
            break;
        };
        let text = unescape_xml(&inner[body_start..body_start + close]);
        let text = text.trim().to_string();
        if !text.is_empty() {
            out.push(text);
        }
        cursor = body_start + close;
    }
    dedup(out)
}

fn dedup(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect()
}

fn unescape_xml(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&") // 最后解，避免把 &amp;lt; 二次解坏
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// ────────────────────────────── 写 ──────────────────────────────

/// 写回标签：读当前 → 差量应用 → 改写 packet → 容器落盘 → 校验并恢复 mtime。
pub fn write_tags(req: &TagWriteRequest) -> TagInfo {
    match write_tags_inner(req) {
        Ok(info) => info,
        Err(err) => TagInfo {
            abs_path: req.abs_path.clone(),
            subjects: vec![],
            label: None,
            ok: false,
            error: Some(map_error(&err)),
        },
    }
}

fn write_tags_inner(req: &TagWriteRequest) -> PtmResult<TagInfo> {
    let path = Path::new(&req.abs_path);
    if !path.exists() {
        return Err(PtmError::NotFound(req.abs_path.clone()));
    }
    let meta = fs::metadata(path)?;
    if meta.permissions().readonly() {
        return Err(PtmError::ReadOnly(req.abs_path.clone()));
    }
    // mtime 两道保险之一：写前记下（atime 一起存，utimes 要成对给）
    let before_modified = meta.modified().ok();
    let before_accessed = meta.accessed().ok();

    let buf = fs::read(path)?;
    let container = detect(path, &buf);
    let current_packet = extract_packet(&buf);

    let (cur_subjects, cur_label) = current_packet
        .as_deref()
        .map(parse_packet)
        .unwrap_or_else(|| (vec![], None));

    let next_subjects = dedup({
        let mut v: Vec<String> = cur_subjects
            .iter()
            .filter(|s| !req.remove.iter().any(|r| r == *s))
            .cloned()
            .collect();
        v.extend(req.add.iter().cloned());
        v
    });
    let next_label = match &req.set_label {
        Some(l) => Some(l.clone()),
        None => cur_label.clone(),
    };

    let packet = match current_packet.as_deref() {
        Some(existing) => patch_packet(existing, &next_subjects, next_label.as_deref()),
        None => build_packet(&next_subjects, next_label.as_deref()),
    };

    let out = rewrite_container(container, &buf, packet.as_bytes())?;
    atomic_write(path, &out)?;

    // 两道保险之二：写完校验 mtime，对不上改回去。
    // 不能只依赖"我们没改 mtime"——写临时文件再替换这个动作本身会刷新 mtime。
    if let (Some(m), Some(a)) = (before_modified, before_accessed) {
        if let Ok(after) = fs::metadata(path) {
            let after_ms = to_ms(after.modified().unwrap_or(m));
            if after_ms.abs_diff(to_ms(m)) > MTIME_TOLERANCE_MS {
                let _ = filetime::set_file_mtime(path, filetime::FileTime::from_system_time(m));
                let _ = filetime::set_file_atime(path, filetime::FileTime::from_system_time(a));
            }
        }
    }

    Ok(TagInfo {
        abs_path: req.abs_path.clone(),
        subjects: next_subjects,
        label: next_label.filter(|l| !l.is_empty()),
        ok: true,
        error: None,
    })
}

fn to_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 先写同目录临时文件再 rename：中途断电/被杀不会留下半截图片
fn atomic_write(path: &Path, bytes: &[u8]) -> PtmResult<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(".{}.ptm-tmp", file_name(path)));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string())
}

/// 在已有 packet 上定点改写：保留所有未知字段（其他软件写的 XMP 不能被我抹掉）。
fn patch_packet(existing: &str, subjects: &[String], label: Option<&str>) -> String {
    let tags_json = serde_json::to_string(subjects).unwrap_or_else(|_| "[]".into());
    let tags_attr = format!("ptm:Tags=\"{}\"", escape_xml(&tags_json));
    let label_attr = label
        .filter(|l| !l.is_empty())
        .map(|l| format!("xmp:Label=\"{}\"", escape_xml(l)));

    let mut out = existing.to_string();

    // ① 删除 dc:subject（含 Bag 形态与属性形态）——Windows"标记"来源，渐进迁移
    out = remove_element(&out, "dc:subject");
    out = remove_attr(&out, "dc:subject");

    // ② 定位第一个 rdf:Description 开标签，改写属性。
    // 必须跳过引号内的 '>'（属性值可能含 >），并保留开标签的 '>' —— 否则每写一次
    // 就啃掉一个 '>'，packet 逐步畸形，最终 parse_packet 读不到标签导致「清掉只留最后」。
    if let Some(open_start) = out.find("<rdf:Description") {
        let after = &out[open_start..];
        if let Some(rel_gt) = find_tag_end(after) {
            let open_end = open_start + rel_gt; // '>' 的下标
            let head = &out[open_start..open_end];
            // 开标签内部不该出现 '<'：若出现说明历史写入已啃坏 XML（如残留
            // <ptm:Tags[…]</ptm:Tags 碎片），此时放弃定点修补，整段重建洗净，
            // 保证标签不丢、结构自愈，好过继续在畸形文本上叠加。
            if head["<rdf:Description".len()..].contains('<') {
                return build_packet(subjects, label);
            }
            let mut new_head = remove_attr_in(head, "ptm:Tags");
            new_head = remove_attr_in(&new_head, "xmp:Label");
            // 去掉开标签末尾可能残留的 "/"（自闭合写法），统一补回 '>'
            let trimmed = new_head.trim_end_matches(['/', ' ', '\n', '\t']);
            new_head = trimmed.to_string();
            // 追加 ptm 命名空间声明（没有才加，重复声明会让解析器只认第一个）
            if !new_head.contains("xmlns:ptm=") {
                new_head.push_str(&format!(" xmlns:ptm=\"{PTM_NS}\""));
            }
            new_head.push(' ');
            new_head.push_str(&tags_attr);
            if let Some(la) = &label_attr {
                new_head.push(' ');
                new_head.push_str(la);
            }
            new_head.push('>');
            out.replace_range(open_start..=open_end, &new_head);
            return out;
        }
    }
    // 找不到 Description（畸形 packet）：整段重建，好过写坏
    build_packet(subjects, label)
}

/// 找 XML 开标签的结束 '>' 下标：跳过单/双引号内的 '>'，避免被属性值里的 '>' 截断。
fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (i, b) in s.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'>' => return Some(i),
                _ => {}
            },
        }
    }
    None
}

fn remove_element(s: &str, name: &str) -> String {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    match (s.find(&open), s.find(&close)) {
        (Some(a), Some(b)) if b >= a => {
            let mut out = String::with_capacity(s.len());
            out.push_str(&s[..a]);
            out.push_str(&s[b + close.len()..]);
            out
        }
        _ => s.to_string(),
    }
}

/// 删除某个属性值（兼容单/双引号），连带前面的空白，避免留下 "  >"。
fn remove_attr(s: &str, name: &str) -> String {
    for quote in ['"', '\''] {
        let key = format!("{name}={quote}");
        if let Some(at) = s.find(&key) {
            if let Some(close) = s[at + key.len()..].find(quote) {
                let end = at + key.len() + close + 1;
                let mut start = at;
                while start > 0
                    && (s.as_bytes()[start - 1] == b' '
                        || s.as_bytes()[start - 1] == b'\n'
                        || s.as_bytes()[start - 1] == b'\t')
                {
                    start -= 1;
                }
                let mut out = String::with_capacity(s.len());
                out.push_str(&s[..start]);
                out.push_str(&s[end..]);
                return out;
            }
        }
    }
    s.to_string()
}

/// 删掉所有同名属性（历史畸形 packet 可能残留多份 ptm:Tags，需清干净再写）
fn remove_attr_in(s: &str, name: &str) -> String {
    let mut out = s.to_string();
    loop {
        let next = remove_attr(&out, name);
        if next == out {
            return out;
        }
        out = next;
    }
}

/// 全新 packet：exiftool 的写法形态（xpacket 包裹 + 单 Description）
fn build_packet(subjects: &[String], label: Option<&str>) -> String {
    let tags_json = serde_json::to_string(subjects).unwrap_or_else(|_| "[]".into());
    let mut out = String::new();
    out.push_str("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    out.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"PhotoTagManager\">\n");
    out.push_str("<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    out.push_str(&format!(
        "<rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:ptm=\"{PTM_NS}\" ptm:Tags=\"{}\"",
        escape_xml(&tags_json)
    ));
    if let Some(l) = label.filter(|l| !l.is_empty()) {
        out.push_str(&format!(" xmp:Label=\"{}\"", escape_xml(l)));
    }
    out.push_str("/>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>");
    out
}

/// 容器级替换/插入 XMP packet。JPEG 走 APP1，PNG 走 iTXt；WebP/TIFF 暂不支持写。
fn rewrite_container(container: Container, buf: &[u8], packet: &[u8]) -> PtmResult<Vec<u8>> {
    match container {
        Container::Jpeg => rewrite_jpeg(buf, packet),
        Container::Png => rewrite_png(buf, packet),
        Container::Webp => Err(PtmError::UnsupportedFormat(
            "WebP 写 XMP 需重写 RIFF 长度，尚未实现".into(),
        )),
        Container::Tiff => Err(PtmError::UnsupportedFormat(
            "TIFF/RAW 写 XMP 需重写 IFD，尚未实现".into(),
        )),
        Container::Other => Err(PtmError::UnsupportedFormat("该格式不支持写入标签".into())),
    }
}

fn rewrite_jpeg(buf: &[u8], packet: &[u8]) -> PtmResult<Vec<u8>> {
    if buf.len() < 4 || buf[0] != 0xFF || buf[1] != 0xD8 {
        return Err(PtmError::InvalidInput("不是合法 JPEG".into()));
    }
    let payload_len = XMP_NS_PREFIX.len() + packet.len();
    if payload_len + 2 > 65535 {
        // 写不下：ExtendedXMP 需要额外的 APP1 + guid 引用，本版本明确拒绝而不是静默截断
        return Err(PtmError::Xmp(format!(
            "XMP 数据 {} 字节，超过 JPEG APP1 段上限，请减少标签",
            payload_len
        )));
    }
    let mut seg: Vec<u8> = Vec::with_capacity(4 + payload_len);
    seg.extend_from_slice(&[0xFF, 0xE1]);
    let total = (payload_len + 2) as u16;
    seg.extend_from_slice(&total.to_be_bytes());
    seg.extend_from_slice(XMP_NS_PREFIX);
    seg.extend_from_slice(packet);

    // 扫描段链：已有 XMP APP1 就整段替换，没有就插在 SOI 之后
    let mut off = 2usize;
    while off + 4 <= buf.len() {
        if buf[off] != 0xFF {
            break;
        }
        let marker = buf[off + 1];
        // SOS(0xDA)/EOI(0xD9) 之后是熵数据，不能再按段扫描
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        // 0xD0–0xD9 是独立标记（无长度字段）
        if (0xD0..=0xD9).contains(&marker) && marker != 0xD8 {
            off += 2;
            continue;
        }
        let len = u16::from_be_bytes([buf[off + 2], buf[off + 3]]) as usize;
        if len < 2 || off + 2 + len > buf.len() {
            break;
        }
        let body = &buf[off + 4..off + 2 + len];
        if marker == 0xE1 && body.starts_with(XMP_NS_PREFIX) {
            let mut out = Vec::with_capacity(buf.len() - (2 + len) + seg.len());
            out.extend_from_slice(&buf[..off]);
            out.extend_from_slice(&seg);
            out.extend_from_slice(&buf[off + 2 + len..]);
            return Ok(out);
        }
        off += 2 + len;
    }

    let mut out = Vec::with_capacity(buf.len() + seg.len());
    out.extend_from_slice(&buf[..2]);
    out.extend_from_slice(&seg);
    out.extend_from_slice(&buf[2..]);
    Ok(out)
}

fn rewrite_png(buf: &[u8], packet: &[u8]) -> PtmResult<Vec<u8>> {
    const SIG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if !buf.starts_with(SIG) {
        return Err(PtmError::InvalidInput("不是合法 PNG".into()));
    }
    // iTXt: keyword\0 compFlag(0) compMethod(0) lang\0 transKeyword\0 text
    let mut data: Vec<u8> = Vec::new();
    data.extend_from_slice(b"XML:com.adobe.xmp\x00\x00\x00\x00\x00");
    data.extend_from_slice(packet);
    let mut chunk: Vec<u8> = Vec::with_capacity(12 + data.len());
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(b"iTXt");
    chunk.extend_from_slice(&data);
    let mut crc = crc32fast::Hasher::new();
    crc.update(b"iTXt");
    crc.update(&data);
    chunk.extend_from_slice(&crc.finalize().to_be_bytes());

    let mut off = SIG.len();
    let mut iend_at = buf.len();
    while off + 8 <= buf.len() {
        let len = u32::from_be_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) as usize;
        let ty = &buf[off + 4..off + 8];
        let next = off + 8 + len + 4;
        if next > buf.len() {
            return Err(PtmError::InvalidInput(
                "PNG 块长度字段损坏，拒绝写入".into(),
            ));
        }
        if ty == b"iTXt" && buf[off + 8..].starts_with(b"XML:com.adobe.xmp\x00") {
            let mut out = Vec::with_capacity(buf.len() - (next - off) + chunk.len());
            out.extend_from_slice(&buf[..off]);
            out.extend_from_slice(&chunk);
            out.extend_from_slice(&buf[next..]);
            return Ok(out);
        }
        if ty == b"IEND" {
            iend_at = off;
            break;
        }
        off = next;
    }
    // 插到 IEND 之前（PNG 规范要求关键块顺序，iTXt 属于辅助块）
    let mut out = Vec::with_capacity(buf.len() + chunk.len());
    out.extend_from_slice(&buf[..iend_at]);
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&buf[iend_at..]);
    Ok(out)
}

/// 批量写入：逐张处理并推进度（对齐 tags:batch-progress）。
/// `on_written` 回传每张成功结果，供调用方 write-through 同步标签索引，避免再读一次文件。
pub fn write_tags_batch(
    reqs: &[TagWriteRequest],
    mut on_progress: impl FnMut(usize, usize),
    mut on_written: impl FnMut(&TagInfo),
) -> (u32, u32) {
    let mut ok_count = 0u32;
    let mut fail_count = 0u32;
    for (i, req) in reqs.iter().enumerate() {
        let info = write_tags(req);
        if info.ok {
            ok_count += 1;
            on_written(&info);
        } else {
            fail_count += 1;
        }
        on_progress(i + 1, reqs.len());
    }
    (ok_count, fail_count)
}

/// 标签重命名/合并：对全量已扫描图片读改写，返回改动张数。
/// from→to 撞车时合并（to 已存在则丢弃 from），与 Electron 侧语义一致。
pub fn rename_tag(from: &str, to: &str, abs_paths: &[String]) -> u32 {
    let from = from.trim();
    let to = to.trim();
    if from.is_empty() || to.is_empty() || from == to {
        return 0;
    }
    let mut renamed = 0u32;
    for abs_path in abs_paths {
        let info = read_tags(abs_path);
        if !info.ok || !info.subjects.iter().any(|s| s == from) {
            continue;
        }
        let next: Vec<String> = dedup(
            info.subjects
                .iter()
                .map(|s| if s == from { to.to_string() } else { s.clone() })
                .collect(),
        );
        let req = TagWriteRequest {
            abs_path: abs_path.clone(),
            add: next,
            remove: info.subjects.clone(),
            set_label: None,
        };
        if write_tags(&req).ok {
            renamed += 1;
        }
    }
    renamed
}

/// 错误码映射（沿用原实现口径，前端按 code 分支）
fn map_error(err: &PtmError) -> String {
    match err {
        PtmError::NotFound(_) => "FILE_NOT_FOUND".into(),
        PtmError::ReadOnly(_) => "READONLY_FILE".into(),
        PtmError::UnsupportedFormat(_) => "UNSUPPORTED_FORMAT".into(),
        _ => "EXIF_TOOL_ERROR".into(),
    }
}

// ──────────────────────────── 图片信息 ────────────────────────────

/// 读取图片基本信息（EXIF 面板全套，换算规则移植自 electron/services/exifFields.ts）
pub fn read_image_info(abs_path: &str) -> ImageInfo {
    match read_image_info_inner(abs_path) {
        Ok(info) => info,
        Err(err) => ImageInfo {
            abs_path: abs_path.to_string(),
            ok: false,
            error: Some(err.to_string()),
            ..empty_info()
        },
    }
}

fn empty_info() -> ImageInfo {
    ImageInfo {
        abs_path: String::new(),
        width: None,
        height: None,
        size_bytes: None,
        date_time_original: None,
        make: None,
        model: None,
        ok: true,
        error: None,
        file_name: None,
        date_time_original_with_offset: None,
        file_modified: None,
        software: None,
        flash: None,
        focal_length: None,
        shutter_speed: None,
        aperture: None,
        iso: None,
        exposure_program: None,
        metering_mode: None,
        exposure_compensation: None,
        file_type: None,
        color_space: None,
    }
}

fn read_image_info_inner(abs_path: &str) -> PtmResult<ImageInfo> {
    use exif::{In, Reader, Tag, Value};

    let path = Path::new(abs_path);
    let file = fs::File::open(path)?;
    let meta = fs::metadata(path)?;
    let mut reader = std::io::BufReader::new(file);
    let exif = Reader::new()
        .read_from_container(&mut reader)
        .map_err(|e| PtmError::Xmp(e.to_string()))?;

    let get_str = |tag: Tag, ifd: In| -> Option<String> {
        let f = exif.get_field(tag, ifd)?;
        match &f.value {
            Value::Ascii(v) => v
                .first()
                .map(|s| String::from_utf8_lossy(s).trim().to_string())
                .filter(|s| !s.is_empty()),
            other => Some(other.display_as(tag).to_string()),
        }
    };
    let get_num = |tag: Tag, ifd: In| -> Option<f64> {
        let f = exif.get_field(tag, ifd)?;
        match &f.value {
            Value::Rational(v) => v
                .first()
                .filter(|r| r.denom != 0)
                .map(|r| r.num as f64 / r.denom as f64),
            Value::SRational(v) => v
                .first()
                .filter(|r| r.denom != 0)
                .map(|r| r.num as f64 / r.denom as f64),
            Value::Long(v) => v.first().map(|x| *x as f64),
            Value::Short(v) => v.first().map(|x| *x as f64),
            _ => None,
        }
    };

    // 说明：kamadak-exif 把主图 Exif IFD 的条目按与父 IFD 相同的 ifd_num 存放，
    // 主图一律用 In::PRIMARY（没有 In::EXIF / In::IFD0 这种命名）。
    let width = get_num(Tag::PixelXDimension, In::PRIMARY)
        .or_else(|| get_num(Tag::ImageWidth, In::PRIMARY))
        .map(|v| v as u32);
    let height = get_num(Tag::PixelYDimension, In::PRIMARY)
        .or_else(|| get_num(Tag::ImageLength, In::PRIMARY))
        .map(|v| v as u32);

    let dto_raw = get_str(Tag::DateTimeOriginal, In::PRIMARY);

    let mut info = ImageInfo {
        abs_path: abs_path.to_string(),
        width,
        height,
        size_bytes: Some(meta.len()),
        date_time_original: dto_raw.clone(),
        make: get_str(Tag::Make, In::PRIMARY),
        model: get_str(Tag::Model, In::PRIMARY),
        ok: true,
        error: None,
        file_name: Some(file_name(path)),
        date_time_original_with_offset: dto_raw.as_deref().map(format_shoot_time),
        file_modified: meta.modified().ok().map(|t| format_file_time_ms(to_ms(t))),
        software: get_str(Tag::Software, In::PRIMARY),
        flash: get_str(Tag::Flash, In::PRIMARY),
        focal_length: fmt_focal(
            get_num(Tag::FocalLength, In::PRIMARY),
            get_num(Tag::FocalLengthIn35mmFilm, In::PRIMARY),
        ),
        shutter_speed: fmt_shutter(get_num(Tag::ExposureTime, In::PRIMARY)),
        aperture: get_num(Tag::FNumber, In::PRIMARY).map(|n| format!("f/{n:.1}")),
        iso: get_num(Tag::PhotographicSensitivity, In::PRIMARY).map(|n| n.round().to_string()),
        exposure_program: get_str(Tag::ExposureProgram, In::PRIMARY),
        metering_mode: get_str(Tag::MeteringMode, In::PRIMARY),
        exposure_compensation: get_num(Tag::ExposureBiasValue, In::PRIMARY).and_then(fmt_ev),
        file_type: guess_file_type(path),
        color_space: get_str(Tag::ColorSpace, In::PRIMARY),
    };
    // 空串归零：界面靠"键存在"决定行存在，空值不给键
    clean(&mut info);
    Ok(info)
}

fn clean(i: &mut ImageInfo) {
    let wipe = |s: &mut Option<String>| {
        if s.as_deref().map(str::trim).unwrap_or_default().is_empty() {
            *s = None
        }
    };
    for slot in [
        &mut i.make,
        &mut i.model,
        &mut i.software,
        &mut i.flash,
        &mut i.focal_length,
        &mut i.shutter_speed,
        &mut i.aperture,
        &mut i.iso,
        &mut i.exposure_program,
        &mut i.metering_mode,
        &mut i.exposure_compensation,
        &mut i.file_type,
        &mut i.color_space,
        &mut i.date_time_original,
        &mut i.date_time_original_with_offset,
        &mut i.file_modified,
    ] {
        wipe(slot);
    }
}

/// `2023:09:23 09:50:48.488+08:00` → `2023/09/23 09:50:48`
/// 去掉时区偏移是刻意的：EXIF 带的是拍摄地墙上时间，与本机文件时间混排会让人以为照片被改过。
fn format_shoot_time(raw: &str) -> String {
    match format_ts_head(raw) {
        Some(s) => s,
        None => raw.to_string(),
    }
}

fn format_file_time_ms(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    // 手动 UTC+8 拆分（避免引 chrono；本应用只跑国内，与原实现的本地时区口径一致）
    let secs = secs + 8 * 3600;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}/{m:02}/{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 抓 `YYYY:MM:DD HH:MM:SS`（含 - / T 变体）→ `YYYY/MM/DD HH:MM:SS`
fn format_ts_head(raw: &str) -> Option<String> {
    let b = raw.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let digits = |i: usize| b[i].is_ascii_digit();
    let sep_ok = |i: usize| matches!(b[i], b':' | b'-');
    if !(digits(0)
        && digits(1)
        && digits(2)
        && digits(3)
        && sep_ok(4)
        && digits(5)
        && digits(6)
        && sep_ok(7)
        && digits(8)
        && digits(9)
        && (b[10] == b' ' || b[10] == b'T')
        && digits(11)
        && digits(12)
        && b[13] == b':'
        && digits(14)
        && digits(15)
        && b[16] == b':'
        && digits(17)
        && digits(18))
    {
        return None;
    }
    Some(format!(
        "{}/{}/{} {}",
        &raw[0..4],
        &raw[5..7],
        &raw[8..10],
        &raw[11..19]
    ))
}

/// 焦距：数值比较而非字符串比较（`46.0` 与 `46` 是同一焦距，按字符串比会白多一句误导人的等效说明）
fn fmt_focal(focal: Option<f64>, equiv: Option<f64>) -> Option<String> {
    let f = focal?;
    let clean = trim_zero(f);
    match equiv {
        Some(e) if (f - e).abs() >= 0.01 => {
            Some(format!("{clean}mm（等效 35mm：{}mm）", trim_zero(e)))
        }
        _ => Some(format!("{clean}mm")),
    }
}

fn trim_zero(v: f64) -> String {
    if (v - v.round()).abs() < 0.001 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v}")
    }
}

/// 快门：`1/160` 之外再补一个小数秒，三位小数够读，再多是噪声
fn fmt_shutter(sec: Option<f64>) -> Option<String> {
    let s = sec?;
    if s <= 0.0 {
        return None;
    }
    if s >= 1.0 {
        return Some(format!("{}s", trim_zero(s)));
    }
    let denom = 1.0 / s;
    let whole = denom.round();
    let text = format!("{s:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    if (denom - whole).abs() < 0.02 && whole >= 2.0 {
        Some(format!("{text}s (1/{whole:.0})"))
    } else {
        Some(format!("{text}s"))
    }
}

/// 曝光补偿：0 是"没补偿"而不是"补偿了 0"，显示出来会让人以为有值
fn fmt_ev(v: f64) -> Option<String> {
    if v.abs() < 0.05 {
        return None;
    }
    Some(format!("{}{:.1} EV", if v > 0.0 { "+" } else { "" }, v))
}

fn guess_file_type(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_uppercase();
    let mapped = match ext.as_str() {
        "JPG" | "JPEG" => "JPEG",
        "PNG" => "PNG",
        "WEBP" => "WebP",
        "GIF" => "GIF",
        "BMP" => "BMP",
        "TIF" | "TIFF" => "TIFF",
        "HEIC" => "HEIC",
        "HEIF" => "HEIF",
        other => return Some(other.to_string()),
    };
    Some(mapped.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PK: &str = r#"<?xpacket begin=""?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999-02-22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:ptm="https://phototagmanager.local/ptm/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" ptm:Tags="[&quot;猫&quot;,&quot;客厅&quot;]" xmp:Label="Green">
</rdf:Description>
</rdf:RDF>
</x:xmpmeta>"#;

    #[test]
    fn reads_ptm_tags_and_label() {
        let (s, l) = parse_packet(PK);
        assert_eq!(s, vec!["猫".to_string(), "客厅".to_string()]);
        assert_eq!(l.as_deref(), Some("Green"));
    }

    #[test]
    fn falls_back_to_dc_subject() {
        let p = r#"<rdf:Description rdf:about=""><dc:subject><rdf:Bag><rdf:li>a</rdf:li><rdf:li>b</rdf:li></rdf:Bag></dc:subject></rdf:Description>"#;
        let (s, _) = parse_packet(p);
        assert_eq!(s, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn patch_preserves_unknown_fields_and_clears_dc_subject() {
        let with_subject = r#"<rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" dc:subject="old"Creator="me"><dc:subject><rdf:Bag><rdf:li>x</rdf:li></rdf:Bag></dc:subject></rdf:Description>"#;
        let out = patch_packet(with_subject, &["新".into()], None);
        assert!(
            out.contains("ptm:Tags=\"[&quot;新&quot;]\""),
            "标签必须写入：{out}"
        );
        assert!(!out.contains("dc:subject"), "dc:subject 必须清空：{out}");
        assert!(out.contains("Creator=\"me\""), "未知字段必须保留：{out}");
        assert!(out.contains("xmlns:ptm="), "命名空间必须声明：{out}");
    }

    #[test]
    fn json_quotes_roundtrip() {
        let tags = vec!["含\"引号\"".to_string(), "含&amp;号".to_string()];
        let p = build_packet(&tags, None);
        let (back, _) = parse_packet(&p);
        assert_eq!(back, tags, "特殊字符标签必须原样往返");
    }

    #[test]
    fn jpeg_segment_replace_and_insert() {
        // 无 XMP：插到 SOI 后
        let raw = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x02, 0x00, 0x00, 0xFF, 0xD9];
        let out = rewrite_jpeg(&raw, b"<x:xmpmeta></x:xmpmeta>").unwrap();
        assert_eq!(&out[0..2], &[0xFF, 0xD8]);
        assert_eq!(&out[2..4], &[0xFF, 0xE1]);
        assert!(out.starts_with(&[0xFF, 0xD8, 0xFF, 0xE1]));
        assert!(extract_packet(&out).is_some(), "写入后必须能读回");
        // 已有 XMP：替换而非重复插入
        let again = rewrite_jpeg(&out, b"<x:xmpmeta>2</x:xmpmeta>").unwrap();
        assert!(again.len() < out.len() + 4, "不应重复堆叠 APP1");
        assert_eq!(again.windows(2).filter(|w| *w == [0xFF, 0xE1]).count(), 1);
        assert!(String::from_utf8_lossy(&again).contains(">2<"));
    }

    #[test]
    fn png_chunk_insert_before_iend() {
        let sig: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut raw = sig.clone();
        // 一个空 IHDR 与 IEND
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'H', b'D', b'R']);
        raw.extend_from_slice(&[0, 0, 0, 0]);
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D']);
        raw.extend_from_slice(&[0, 0, 0, 0]);
        let out = rewrite_png(&raw, b"<x:xmpmeta></x:xmpmeta>").unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("XML:com.adobe.xmp"));
        assert!(
            s.find("iTXt").unwrap() < s.find("IEND").unwrap(),
            "iTXt 必须在 IEND 之前"
        );
        assert!(extract_packet(&out).is_some());
    }

    #[test]
    fn repeated_adds_keep_previous_tags_on_png() {
        let path =
            std::env::temp_dir().join(format!("ptm-xmp-repeated-add-{}.png", std::process::id()));
        let mut raw: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'H', b'D', b'R', 0, 0, 0, 0]);
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0, 0, 0, 0]);
        fs::write(&path, &raw).unwrap();
        let p = path.to_string_lossy().into_owned();

        // 模拟 AI 打标签：add 5 个
        let ai = write_tags(&TagWriteRequest {
            abs_path: p.clone(),
            add: ["工作群聊", "聊天截图", "工业设备", "空压机", "压力控制"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            remove: vec![],
            set_label: None,
        });
        assert!(ai.ok, "AI 写入失败：{:?}", ai.error);
        assert_eq!(ai.subjects.len(), 5);

        // 模拟「点其他图、关闭、再点回第一张图」期间可能发生的读回
        let mid_read = read_tags(&p);
        assert_eq!(
            mid_read.subjects.len(),
            5,
            "中途读回不该丢：{:?}",
            mid_read.subjects
        );

        // 模拟手动输入一个标签：只传 add，不传 remove
        let manual = write_tags(&TagWriteRequest {
            abs_path: p.clone(),
            add: vec!["手动标签".into()],
            remove: vec![],
            set_label: None,
        });
        assert!(manual.ok, "手动写入失败：{:?}", manual.error);
        assert_eq!(
            manual.subjects.len(),
            6,
            "手动加标签不该清掉 AI 标签：{:?}",
            manual.subjects
        );
        let readback = read_tags(&p);
        assert_eq!(
            readback.subjects.len(),
            6,
            "读回不该丢标签：{:?}",
            readback.subjects
        );
        // 再手动输入第二个标签
        let manual2 = write_tags(&TagWriteRequest {
            abs_path: p.clone(),
            add: vec!["手动标签2".into()],
            remove: vec![],
            set_label: None,
        });
        assert_eq!(
            manual2.subjects.len(),
            7,
            "连续手动加标签不该清掉：{:?}",
            manual2.subjects
        );
        assert_eq!(read_tags(&p).subjects.len(), 7, "连续写入后读回不该丢");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn healed_packet_from_real_exiftool_sample() {
        // 真实图片 PixPin_2025-07-16_17-08-03.png 抓到的已被啃坏的 XMP：
        // 混有 <ptm:Tags[&quot;111&quot;]</ptm:Tags 畸形碎片 + 单引号属性 + 双引号 ptm:Tags
        let real = "<x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='Image::ExifTool 13.59'>\n<rdf:RDF xmlns:rdf='http://www.w3.org/1999-02-22-rdf-syntax-ns#'>\n\n <rdf:Description rdf:about=''\n  xmlns:ptm='https://phototagmanager.local/ptm/1.0/'\n  <ptm:Tags[&quot;111&quot;]</ptm:Tags ptm:Tags=\"[&quot;工作群聊&quot;,&quot;聊天截图&quot;,&quot;工业设备&quot;,&quot;空压机&quot;,&quot;压力控制&quot;,&quot;5&quot;,&quot;1&quot;]\"\n </rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>";
        let (before, _) = parse_packet(real);
        assert_eq!(
            before.len(),
            7,
            "畸形 packet 也应读出全部标签：{:?}",
            before
        );

        let s = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // 基于此畸形 packet 写入新标签，应整段重建自愈，标签一个不少
        let patched = patch_packet(
            real,
            &s(&[
                "工作群聊",
                "聊天截图",
                "工业设备",
                "空压机",
                "压力控制",
                "5",
                "1",
                "新标签",
            ]),
            None,
        );
        assert!(
            !patched.contains("<ptm:Tags["),
            "畸形碎片必须被洗净：{patched}"
        );
        let (after, _) = parse_packet(&patched);
        assert_eq!(after.len(), 8, "自愈后应保留全部标签：{:?}", after);
        // 再改一次仍稳定
        let patched2 = patch_packet(
            &patched,
            &s(&[
                "工作群聊",
                "聊天截图",
                "工业设备",
                "空压机",
                "压力控制",
                "5",
                "1",
                "新标签",
                "再一个",
            ]),
            None,
        );
        let (after2, _) = parse_packet(&patched2);
        assert_eq!(after2.len(), 9, "二次 patch 后仍稳定：{:?}", after2);
    }

    #[test]
    fn exiftool_single_quote_packet_survives_repeated_adds() {
        // 真实图片里 ExifTool 写的单引号 XMP（x:xmptk='Image::ExifTool 13.59'）
        let path =
            std::env::temp_dir().join(format!("ptm-xmp-exiftool-{}.png", std::process::id()));
        let mut raw: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'H', b'D', b'R', 0, 0, 0, 0]);
        let packet = "<x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='Image::ExifTool 13.59'>\n<rdf:RDF xmlns:rdf='http://www.w3.org/1999-02-22-rdf-syntax-ns#'>\n <rdf:Description rdf:about=''\n  xmlns:ptm='https://phototagmanager.local/ptm/1.0/'\n  ptm:Tags='[&quot;工作群聊&quot;,&quot;聊天截图&quot;,&quot;工业设备&quot;,&quot;空压机&quot;,&quot;压力控制&quot;]'\n />\n</rdf:RDF>\n</x:xmpmeta>";
        // iTXt 形态放 IEND 前
        let mut data = b"XML:com.adobe.xmp\x00\x00\x00\x00\x00".to_vec();
        data.extend_from_slice(packet.as_bytes());
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(b"iTXt");
        chunk.extend_from_slice(&data);
        let mut crc = crc32fast::Hasher::new();
        crc.update(b"iTXt");
        crc.update(&data);
        chunk.extend_from_slice(&crc.finalize().to_be_bytes());
        raw.extend_from_slice(&chunk);
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0, 0, 0, 0]);
        fs::write(&path, &raw).unwrap();
        let p = path.to_string_lossy().into_owned();

        let before = read_tags(&p);
        assert_eq!(
            before.subjects.len(),
            5,
            "单引号 XMP 应读出 5 个标签：{:?}",
            before.subjects
        );

        // AI 打标签：add 5 个
        let ai = write_tags(&TagWriteRequest {
            abs_path: p.clone(),
            add: ["工作群聊", "聊天截图", "工业设备", "空压机", "压力控制"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            remove: vec![],
            set_label: None,
        });
        assert!(ai.ok, "AI 写入失败：{:?}", ai.error);
        let ai_rb = read_tags(&p);
        assert_eq!(
            ai_rb.subjects.len(),
            5,
            "AI 写后读回应保留 5 个标签：{:?}",
            ai_rb.subjects
        );

        // 手动输入两个标签，每次只发 add
        for i in 1..=2 {
            let r = write_tags(&TagWriteRequest {
                abs_path: p.clone(),
                add: vec![format!("手动{i}")],
                remove: vec![],
                set_label: None,
            });
            assert!(r.ok, "第 {i} 次手动写入失败：{:?}", r.error);
            assert!(
                r.subjects.len() >= 5 + i,
                "第 {i} 次手动写入后不该清掉 AI 标签：{:?}",
                r.subjects
            );
            let rb = read_tags(&p);
            assert!(
                rb.subjects.len() >= 5 + i,
                "第 {i} 次手动写后读回不该清掉 AI 标签：{:?}",
                rb.subjects
            );
        }
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn concurrent_adds_do_not_wipe_tags() {
        let path =
            std::env::temp_dir().join(format!("ptm-xmp-concurrent-{}.png", std::process::id()));
        let mut raw: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'H', b'D', b'R', 0, 0, 0, 0]);
        raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0, 0, 0, 0]);
        fs::write(&path, &raw).unwrap();
        let p = path.to_string_lossy().into_owned();

        // 先写入 AI 的 5 个标签
        let ai = write_tags(&TagWriteRequest {
            abs_path: p.clone(),
            add: ["工作群聊", "聊天截图", "工业设备", "空压机", "压力控制"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            remove: vec![],
            set_label: None,
        });
        assert!(ai.ok && ai.subjects.len() == 5);

        // 连续快速输入两个标签：两次写并发
        let p1 = p.clone();
        let p2 = p.clone();
        let t1 = std::thread::spawn(move || {
            write_tags(&TagWriteRequest {
                abs_path: p1,
                add: vec!["手动1".into()],
                remove: vec![],
                set_label: None,
            })
        });
        let t2 = std::thread::spawn(move || {
            write_tags(&TagWriteRequest {
                abs_path: p2,
                add: vec!["手动2".into()],
                remove: vec![],
                set_label: None,
            })
        });
        let _ = t1.join().unwrap();
        let _ = t2.join().unwrap();
        let final_tags = read_tags(&p).subjects;
        assert!(
            final_tags.len() >= 5,
            "并发写不该清掉 AI 标签：{:?}",
            final_tags
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn error_codes_match_legacy() {
        assert_eq!(map_error(&PtmError::NotFound("x".into())), "FILE_NOT_FOUND");
        assert_eq!(map_error(&PtmError::ReadOnly("x".into())), "READONLY_FILE");
        assert_eq!(
            map_error(&PtmError::UnsupportedFormat("x".into())),
            "UNSUPPORTED_FORMAT"
        );
    }

    /// 定向读必须覆盖：JPEG 头部 APP1、PNG 尾部 iTXt、无 XMP 大文件、超长 packet 兜底。
    fn with_temp_image(name: &str, build: impl FnOnce(&std::path::Path)) {
        let path = std::env::temp_dir().join(format!("ptm-xmp-{}-{}", std::process::id(), name));
        build(&path);
        let info = read_tags(&path.to_string_lossy());
        let _ = fs::remove_file(&path);
        assert!(info.ok, "read_tags 不应报错：{:?}", info.error);
        assert_eq!(info.subjects, vec!["猫".to_string(), "客厅".to_string()]);
    }

    #[test]
    fn probe_reads_jpeg_header_without_whole_file() {
        with_temp_image("jpeg.jpg", |path| {
            let packet = build_packet(&["猫".into(), "客厅".into()], None);
            // SOI + XMP APP1 + 远超 PROBE_BYTES 的「像素」填充
            let jpeg = rewrite_jpeg(&[0xFF, 0xD8, 0xFF, 0xD9], packet.as_bytes()).unwrap();
            let mut all = jpeg;
            all.resize((PROBE_BYTES * 2) as usize, 0x55);
            fs::write(path, all).unwrap();
        });
    }

    #[test]
    fn probe_reads_png_tail_itxt() {
        with_temp_image("png.png", |path| {
            let packet = build_packet(&["猫".into(), "客厅".into()], None);
            let mut raw: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
            raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'H', b'D', b'R', 0, 0, 0, 0]);
            // 一个超过探测窗口的合法 IDAT chunk，确保 XMP 只能从尾部窗口命中
            let payload_len = (PROBE_BYTES * 2) as u32;
            raw.extend_from_slice(&payload_len.to_be_bytes());
            raw.extend_from_slice(b"IDAT");
            raw.resize(raw.len() + payload_len as usize, 0x33);
            raw.extend_from_slice(&[0, 0, 0, 0]); // CRC（rewrite_png 不校验已有块）
            raw.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0, 0, 0, 0]);
            let out = rewrite_png(&raw, packet.as_bytes()).unwrap();
            fs::write(path, out).unwrap();
        });
    }

    #[test]
    fn probe_falls_back_when_packet_exceeds_window() {
        with_temp_image("long.jpg", |path| {
            // 构造一个起始在头部、闭合在探测窗口之外的超长 packet
            let filler = "x".repeat((PROBE_BYTES * 2) as usize);
            let text = format!(
                "<x:xmpmeta xmlns:ptm=\"{filler}\" ptm:Tags=\"[&quot;猫&quot;,&quot;客厅&quot;]\"></x:xmpmeta>"
            );
            fs::write(path, text.as_bytes()).unwrap();
        });
    }

    #[test]
    fn probe_returns_empty_for_large_image_without_xmp() {
        let path = std::env::temp_dir().join(format!("ptm-xmp-noxmp-{}.jpg", std::process::id()));
        fs::write(&path, vec![0x55u8; (PROBE_BYTES * 2) as usize]).unwrap();
        let info = read_tags(&path.to_string_lossy());
        let _ = fs::remove_file(&path);
        assert!(info.ok);
        assert!(info.subjects.is_empty());
    }
}

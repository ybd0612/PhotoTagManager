//! 中文友好的目录名排序（对齐前端 `localeCompare(name, 'zh-Hans-CN')`）。
//! Windows 走 NLS `CompareStringEx("zh-Hans-CN")`（与 ICU 同源数据，结果最接近前端）；
//! 其它平台退回不区分大小写的字典序。

use std::cmp::Ordering;

pub fn zh_cmp(a: &str, b: &str) -> Ordering {
    #[cfg(windows)]
    {
        imp::cmp(a, b)
    }
    #[cfg(not(windows))]
    {
        fallback(a, b)
    }
}

fn fallback(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

#[cfg(windows)]
mod imp {
    use std::cmp::Ordering;
    use windows::core::PCWSTR;
    use windows::Win32::Globalization::{CompareStringEx, NORM_IGNORECASE};

    pub fn cmp(a: &str, b: &str) -> Ordering {
        let wa: Vec<u16> = a.encode_utf16().collect();
        let wb: Vec<u16> = b.encode_utf16().collect();
        // CompareStringEx 的 locale 需以 NUL 结尾的宽字符串
        let locale: Vec<u16> = "zh-Hans-CN"
            .encode_utf16()
            .chain(std::iter::once(0u16))
            .collect();
        let res = unsafe {
            CompareStringEx(
                PCWSTR(locale.as_ptr()),
                NORM_IGNORECASE,
                &wa,
                &wb,
                None,
                None,
                None,
            )
        };
        // 返回 1 / 2 / 3 = less / equal / greater；0 表示失败，退回兜底比较
        match res.0 {
            1 => Ordering::Less,
            2 => Ordering::Equal,
            3 => Ordering::Greater,
            _ => super::fallback(a, b),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_ascii_case_insensitively() {
        let mut names = ["b", "A", "c", "a"];
        names.sort_by(|x, y| zh_cmp(x, y));
        assert_eq!(names[0].to_ascii_lowercase(), "a");
        assert_eq!(names[3], "c");
    }

    #[test]
    fn sorting_is_deterministic_and_total() {
        let mut names = vec!["2024", "2023", "截图", "照片", "test", "照片2"];
        names.sort_by(|x, y| zh_cmp(x, y));
        assert_eq!(names.len(), 6);
        // 再排一遍顺序不变（全序，避免树抖动）
        let first = names.clone();
        names.sort_by(|x, y| zh_cmp(x, y));
        assert_eq!(first, names);
    }
}

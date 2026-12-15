//! 码表与自定义短语的动态宏词条展开：
//! 支持 `{重复上屏}`/`{repeat}`、`{日期}`/`{date}`、`{日期中文}`/`{date_cn}`、
//! `{时间}`/`{time}`、`{短时间}`/`{time_short}`、`{日期时间}`/`{datetime}`、`{星期}`/`{weekday}`。

/// 本地日期时间快照（`weekday`：0=周日 .. 6=周六，与 Win32 `SYSTEMTIME::wDayOfWeek` 一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LocalDateTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub weekday: u16,
}

#[cfg(windows)]
pub(super) fn now_local() -> LocalDateTime {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    LocalDateTime {
        year: st.wYear,
        month: st.wMonth,
        day: st.wDay,
        hour: st.wHour,
        minute: st.wMinute,
        second: st.wSecond,
        weekday: st.wDayOfWeek,
    }
}

#[cfg(not(windows))]
pub(super) fn now_local() -> LocalDateTime {
    LocalDateTime {
        year: 1970,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
        weekday: 4,
    }
}

/// 词条本身是不是纯「重复上屏」宏，避免记录 `{重复上屏}` 覆盖上一次真实文本。
pub(super) fn is_repeat_macro(text: &str) -> bool {
    matches!(text.trim(), "{重复上屏}" | "{repeat}")
}

/// 按当前时间与最近一次上屏文本展开动态宏；无 `{` 零分配快速返回。
pub(super) fn expand_macros(text: &str, last_committed: Option<&str>) -> String {
    if !text.contains('{') {
        return text.to_owned();
    }
    expand_macros_at(text, last_committed, now_local())
}

pub(super) fn expand_macros_at(
    text: &str,
    last_committed: Option<&str>,
    now: LocalDateTime,
) -> String {
    if !text.contains('{') {
        return text.to_owned();
    }
    const WEEKDAYS: [&str; 7] = [
        "星期日",
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
    ];
    let repeat = last_committed.unwrap_or_default();
    let date = format!("{:04}-{:02}-{:02}", now.year, now.month, now.day);
    let date_cn = format!("{}年{}月{}日", now.year, now.month, now.day);
    let time = format!("{:02}:{:02}:{:02}", now.hour, now.minute, now.second);
    let time_short = format!("{:02}:{:02}", now.hour, now.minute);
    let datetime = format!("{date} {time}");
    let weekday = WEEKDAYS[(now.weekday as usize) % 7];

    let mut out = text.to_owned();
    for (needle, value) in [
        ("{重复上屏}", repeat),
        ("{repeat}", repeat),
        ("{日期时间}", datetime.as_str()),
        ("{datetime}", datetime.as_str()),
        ("{日期中文}", date_cn.as_str()),
        ("{date_cn}", date_cn.as_str()),
        ("{日期}", date.as_str()),
        ("{date}", date.as_str()),
        ("{短时间}", time_short.as_str()),
        ("{time_short}", time_short.as_str()),
        ("{时间}", time.as_str()),
        ("{time}", time.as_str()),
        ("{星期}", weekday),
        ("{weekday}", weekday),
    ] {
        if out.contains(needle) {
            out = out.replace(needle, value);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_time() -> LocalDateTime {
        LocalDateTime {
            year: 2026,
            month: 12,
            day: 13,
            hour: 9,
            minute: 5,
            second: 7,
            weekday: 0,
        }
    }

    #[test]
    fn plain_text_passes_through_untouched() {
        assert_eq!(
            expand_macros_at("你好，世界", Some("上次"), sample_time()),
            "你好，世界"
        );
    }

    #[test]
    fn expands_date_time_weekday_and_repeat_macros() {
        let now = sample_time();
        assert_eq!(expand_macros_at("{日期}", None, now), "2026-12-13");
        assert_eq!(expand_macros_at("{date}", None, now), "2026-12-13");
        assert_eq!(expand_macros_at("{日期中文}", None, now), "2026年12月13日");
        assert_eq!(expand_macros_at("{时间}", None, now), "09:05:07");
        assert_eq!(expand_macros_at("{短时间}", None, now), "09:05");
        assert_eq!(
            expand_macros_at("{日期时间} {星期}", None, now),
            "2026-12-13 09:05:07 星期日"
        );
        assert_eq!(
            expand_macros_at("{重复上屏}", Some("逸码输入法"), now),
            "逸码输入法"
        );
        assert_eq!(expand_macros_at("{repeat}", None, now), "");
        assert!(is_repeat_macro("{重复上屏}"));
        assert!(!is_repeat_macro("{日期}"));
    }
}

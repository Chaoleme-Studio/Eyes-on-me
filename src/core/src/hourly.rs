//! Interval-union hourly aggregation and deterministic fallback summary
//! (ported from Work-Review `analysis/hourly.rs`).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HourlyActivitySlice {
    pub app_name: String,
    pub start_epoch_secs: i64,
    pub end_epoch_secs: i64,
    pub browser_domain: Option<String>,
    pub ocr_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HourlyStatsSummary {
    pub total_covered_secs: i64,
    pub activity_count: usize,
    pub main_apps: Vec<String>,
    pub domains: Vec<String>,
    pub keywords: Vec<String>,
    pub summary: String,
}

/// Computes non-overlapping covered wall seconds via interval union.
pub fn covered_duration_secs(intervals: &[(i64, i64)]) -> i64 {
    let mut valid: Vec<(i64, i64)> = intervals
        .iter()
        .copied()
        .filter(|(start, end)| end > start)
        .collect();
    if valid.is_empty() {
        return 0;
    }
    valid.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut total = 0i64;
    let (mut cur_start, mut cur_end) = valid[0];
    for (start, end) in valid.into_iter().skip(1) {
        if start <= cur_end {
            cur_end = cur_end.max(end);
        } else {
            total = total.saturating_add(cur_end - cur_start);
            cur_start = start;
            cur_end = end;
        }
    }
    total.saturating_add(cur_end - cur_start)
}

pub fn build_hourly_summary(slices: &[HourlyActivitySlice]) -> HourlyStatsSummary {
    if slices.is_empty() {
        return HourlyStatsSummary {
            total_covered_secs: 0,
            activity_count: 0,
            main_apps: Vec::new(),
            domains: Vec::new(),
            keywords: Vec::new(),
            summary: "无活动记录".to_string(),
        };
    }

    let mut app_durations: HashMap<String, i64> = HashMap::new();
    let mut intervals = Vec::with_capacity(slices.len());
    let mut domains = Vec::new();
    let mut seen_domains = HashSet::new();
    let mut keywords = Vec::new();
    let mut seen_keywords = HashSet::new();

    for slice in slices {
        let dur = (slice.end_epoch_secs - slice.start_epoch_secs).max(0);
        if dur > 0 {
            intervals.push((slice.start_epoch_secs, slice.end_epoch_secs));
            *app_durations.entry(slice.app_name.clone()).or_insert(0) += dur;
        }
        if let Some(domain) = slice.browser_domain.as_deref().map(str::trim)
            && !domain.is_empty()
            && seen_domains.insert(domain.to_lowercase())
        {
            domains.push(domain.to_string());
        }
        if let Some(ocr) = slice.ocr_text.as_deref() {
            for word in ocr.split(|c: char| !c.is_alphanumeric() && c != '-') {
                let word = word.trim();
                let len = word.chars().count();
                if (2..=20).contains(&len)
                    && word.chars().all(|c| c.is_alphabetic() || c >= '\u{4e00}')
                    && seen_keywords.insert(word.to_lowercase())
                {
                    keywords.push(word.to_string());
                    if keywords.len() >= 12 {
                        break;
                    }
                }
            }
        }
    }

    let total_covered_secs = covered_duration_secs(&intervals);
    let mut apps: Vec<(String, i64)> = app_durations.into_iter().collect();
    apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let main_apps: Vec<String> = apps.into_iter().take(5).map(|(name, _)| name).collect();

    let mins = (total_covered_secs + 30) / 60;
    let mut summary = format!("使用 {} 等应用 {} 分钟", main_apps.join("、"), mins);
    if !domains.is_empty() {
        if domains.len() > 1 {
            summary.push_str(&format!("，访问 {} 等 {} 个域名", domains[0], domains.len()));
        } else {
            summary.push_str(&format!("，访问 {}", domains[0]));
        }
    }
    if !keywords.is_empty() {
        let preview = keywords.iter().take(5).cloned().collect::<Vec<_>>().join("、");
        summary.push_str(&format!("，涉及: {preview}"));
    }

    HourlyStatsSummary {
        total_covered_secs,
        activity_count: slices.len(),
        main_apps,
        domains,
        keywords,
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_overlapping_intervals_without_double_counting() {
        assert_eq!(covered_duration_secs(&[(0, 60), (30, 90), (120, 150)]), 120);
        let s = build_hourly_summary(&[
            HourlyActivitySlice {
                app_name: "Cursor".into(),
                start_epoch_secs: 0,
                end_epoch_secs: 600,
                browser_domain: None,
                ocr_text: Some("重构 EyesOnMe 模块".into()),
            },
            HourlyActivitySlice {
                app_name: "Chrome".into(),
                start_epoch_secs: 300,
                end_epoch_secs: 900,
                browser_domain: Some("github.com".into()),
                ocr_text: None,
            },
        ]);
        assert_eq!(s.total_covered_secs, 900);
        assert!(s.summary.contains("15 分钟"));
        assert!(s.summary.contains("github.com"));
    }
}

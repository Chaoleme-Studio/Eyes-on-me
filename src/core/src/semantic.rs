//! Semantic activity classifier (ported from Work-Review `activity_classifier.rs`).
//! Refines coarse app categories into fine-grained intent signals with confidence and evidence.

use std::collections::HashMap;

use eyes_on_me_shared::ActivityEvent;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticClassification {
    pub base_category: String,
    pub key: String,
    pub label: String,
    pub confidence: u8,
    pub evidence: Vec<String>,
}

pub fn classify_event_semantic(event: &ActivityEvent, base_category: &str) -> SemanticClassification {
    let url = event.browser.as_ref().and_then(|b| b.url.as_deref());
    let title = event.window_title.as_deref().unwrap_or("");
    classify_semantic(&event.app.name, title, url, base_category)
}

pub fn classify_semantic(
    app_name: &str,
    window_title: &str,
    browser_url: Option<&str>,
    base_category: &str,
) -> SemanticClassification {
    let app_lower = app_name.trim().to_lowercase();
    let title_lower = window_title.trim().to_lowercase();
    let url_lower = browser_url.unwrap_or_default().trim().to_lowercase();
    let base_key = base_category.trim().to_lowercase();

    let mut scores: HashMap<&str, i32> = HashMap::new();
    let mut evidence: HashMap<&str, Vec<&'static str>> = HashMap::new();

    let mut add = |key: &'static str, score: i32, reason: &'static str| {
        *scores.entry(key).or_insert(0) += score;
        evidence.entry(key).or_default().push(reason);
    };

    match base_key.as_str() {
        "development" => add("coding", 28, "base category matched development"),
        "communication" => add("chat", 16, "base category matched communication"),
        "productivity" | "office" => add("writing", 12, "base category matched productivity"),
        "design" => add("design", 24, "base category matched design"),
        "browser" => add("reading", 16, "base category matched browser"),
        "entertainment" => add("entertainment", 8, "base category matched entertainment"),
        _ => {}
    }

    if contains_any(
        &app_lower,
        &[
            "cursor", "code", "visual studio", "idea", "pycharm", "webstorm", "goland",
            "xcode", "terminal", "iterm", "powershell", "warp", "wezterm", "alacritty",
            "docker", "postman", "insomnia", "dbeaver", "zed", "neovim",
        ],
    ) {
        add("coding", 48, "app matched engineering tool");
    }

    if contains_any(
        &title_lower,
        &[
            ".rs", ".ts", ".tsx", ".js", ".jsx", ".vue", ".py", ".go", ".java", ".kt", ".sql",
            "cargo", "npm", "pnpm", "git", "commit", "branch",
        ],
    ) {
        add("coding", 24, "title matched code or build signal");
    }

    if contains_any(
        &title_lower,
        &[
            "pull request", "merge request", "code review", "review comments", "changed files",
            "diff",
        ],
    ) || contains_any(&url_lower, &["/pull/", "/merge_requests/"])
    {
        add("code_review", 62, "matched pull request or diff signal");
    }

    if contains_any(
        &url_lower,
        &[
            "chatgpt.com", "chat.openai.com", "openai.com/chatgpt", "claude.ai",
            "chat.deepseek.com", "kimi.moonshot.cn", "gemini.google.com",
            "yuanbao.tencent.com", "tongyi.aliyun.com", "doubao.com",
        ],
    ) {
        add("ai_collab", 58, "url matched AI assistant");
    }
    if contains_any(
        &title_lower,
        &["chatgpt", "claude", "deepseek", "kimi", "gemini", "提示词", "prompt", "大模型"],
    ) {
        add("ai_collab", 24, "title matched AI collaboration term");
    }

    if contains_any(
        &app_lower,
        &["word", "typora", "obsidian", "notion", "飞书文档", "wps", "onenote"],
    ) {
        add("writing", 36, "app matched writing tool");
    }
    if contains_any(
        &url_lower,
        &[
            "docs.google.com/document", "docs.google.com/spreadsheets", "docs.feishu.cn",
            "shimo.im/docs", "yuque.com", "notion.so", "notion.site", "kdocs.cn",
        ],
    ) {
        add("writing", 56, "url matched collaborative document");
    }
    if contains_any(
        &title_lower,
        &["日报", "周报", "方案", "需求", "prd", "复盘", "邮件", "memo", "草稿"],
    ) {
        add("writing", 28, "title matched writing keyword");
    }

    if contains_any(&app_lower, &["preview", "reader", "pdf", "kindle", "zotero"]) {
        add("reading", 24, "app matched reading tool");
    }
    if contains_any(
        &url_lower,
        &["docs.", "/docs", "readme", "wiki", "developer.", "tauri.app", "doc.rust-lang.org"],
    ) {
        add("reading", 42, "url matched documentation site");
    }
    if contains_any(&title_lower, &["文档", "readme", "docs", "guide", "manual", "wiki", "教程"]) {
        add("reading", 30, "title matched documentation keyword");
    }

    if contains_any(
        &url_lower,
        &["google.com/search", "bing.com/search", "baidu.com/s", "sogou.com/web", "so.com/s"],
    ) {
        add("research", 52, "url matched search results");
    }
    if contains_any(
        &title_lower,
        &["搜索", "search", "对比", "最佳实践", "怎么实现", "如何", "方案选择"],
    ) {
        add("research", 26, "title matched research keyword");
    }
    if contains_any(
        &url_lower,
        &["stackoverflow.com", "zhihu.com", "juejin.cn", "segmentfault.com"],
    ) {
        add("research", 18, "url matched technical Q&A site");
    }

    if contains_any(&app_lower, &["zoom", "teams", "meeting", "meet", "腾讯会议", "飞书会议"]) {
        add("meeting", 64, "app matched meeting client");
    }
    if contains_any(
        &title_lower,
        &["会议", "例会", "meeting", "huddle", "共享屏幕", "语音通话", "视频会议"],
    ) {
        add("meeting", 30, "title matched meeting signal");
    }

    if contains_any(
        &app_lower,
        &[
            "slack", "discord", "wechat", "微信", "wecom", "企业微信", "telegram", "qq",
            "飞书", "lark", "dingtalk", "钉钉",
        ],
    ) {
        add("chat", 36, "app matched messaging client");
    }
    if contains_any(&title_lower, &["群聊", "频道", "聊天", "消息", "联系人", "讨论组"]) {
        add("chat", 18, "title matched chat keyword");
    }

    if contains_any(&app_lower, &["jira", "linear", "trello", "asana", "clickup", "todoist"]) {
        add("planning", 50, "app matched issue tracker");
    }
    if contains_any(
        &url_lower,
        &[
            "linear.app", "atlassian.net", "trello.com", "clickup.com", "asana.com",
            "github.com/issues", "github.com/projects",
        ],
    ) {
        add("planning", 46, "url matched project board");
    }
    if contains_any(
        &title_lower,
        &["待办", "迭代", "排期", "看板", "里程碑", "backlog", "sprint"],
    ) {
        add("planning", 26, "title matched planning keyword");
    }

    if contains_any(
        &app_lower,
        &["figma", "sketch", "photoshop", "illustrator", "canva", "affinity", "blender"],
    ) {
        add("design", 56, "app matched design tool");
    }
    if contains_any(&title_lower, &["画板", "组件", "原型", "设计稿", "frame"]) {
        add("design", 20, "title matched design keyword");
    }

    if contains_any(
        &app_lower,
        &["spotify", "music", "网易云", "qqmusic", "apple music", "podcast"],
    ) {
        add("audio", 54, "app matched audio player");
    }
    if contains_any(
        &app_lower,
        &["youtube", "bilibili", "爱奇艺", "腾讯视频", "netflix", "vlc", "iina"],
    ) {
        add("video", 52, "app matched video player");
    }
    if contains_any(
        &url_lower,
        &[
            "youtube.com/watch", "youtube.com/playlist", "bilibili.com/video",
            "v.qq.com", "iqiyi.com", "youku.com", "netflix.com/watch",
        ],
    ) {
        add("video", 42, "url matched video page");
    }

    if contains_any(
        &app_lower,
        &["steam", "weibo", "微博", "douyin", "抖音", "小红书", "rednote", "reddit"],
    ) {
        add("entertainment", 48, "app matched entertainment");
    }
    if contains_any(
        &url_lower,
        &[
            "weibo.com", "x.com", "twitter.com", "xiaohongshu.com", "douyin.com",
            "reddit.com", "tieba.baidu.com", "hupu.com",
        ],
    ) {
        add("entertainment", 64, "url matched social or entertainment feed");
    }

    let (best_key, best_score) = scores
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
        .unwrap_or(("other", 0));

    let total_confidence = best_score.clamp(0, 100) as u8;
    let reasons = evidence
        .remove(best_key)
        .unwrap_or_default()
        .into_iter()
        .map(str::to_string)
        .collect();

    SemanticClassification {
        base_category: if base_key.is_empty() {
            "other".to_string()
        } else {
            base_key
        },
        key: best_key.to_string(),
        label: semantic_label(best_key).to_string(),
        confidence: total_confidence,
        evidence: reasons,
    }
}

pub fn semantic_label(key: &str) -> &'static str {
    match key {
        "coding" => "编码开发",
        "code_review" => "代码评审",
        "ai_collab" => "AI 协作",
        "writing" => "内容撰写",
        "reading" => "资料阅读",
        "research" => "资料调研",
        "meeting" => "会议沟通",
        "chat" => "即时聊天",
        "planning" => "任务规划",
        "design" => "设计创作",
        "audio" => "音乐音频",
        "video" => "视频内容",
        "entertainment" => "休息娱乐",
        _ => "其他活动",
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    !haystack.is_empty() && needles.iter().any(|needle| haystack.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_code_review_and_ai_collab() {
        let pr = classify_semantic(
            "Google Chrome",
            "feat: refactor core · Pull Request #42",
            Some("https://github.com/org/repo/pull/42"),
            "development",
        );
        assert_eq!(pr.key, "code_review");
        assert!(pr.confidence >= 60);

        let ai = classify_semantic(
            "Google Chrome",
            "Claude",
            Some("https://claude.ai/chat/123"),
            "browser",
        );
        assert_eq!(ai.key, "ai_collab");
    }
}

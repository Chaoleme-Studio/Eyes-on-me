//! Built-in domain and app categorization knowledge base (ported from Work-Review).
//! User-defined rules always take precedence over this fallback table.

/// Domain suffix -> `(base_category_key, semantic_label)`.
/// Matches exact domain or `.suffix` subdomain; longest matching suffix wins.
const DOMAIN_TABLE: &[(&str, &str, &str)] = &[
    // Development
    ("github.com", "development", "编码开发"),
    ("gitlab.com", "development", "编码开发"),
    ("gitee.com", "development", "编码开发"),
    ("bitbucket.org", "development", "编码开发"),
    ("stackoverflow.com", "development", "编码开发"),
    ("stackexchange.com", "development", "资料调研"),
    ("npmjs.com", "development", "编码开发"),
    ("pypi.org", "development", "编码开发"),
    ("crates.io", "development", "编码开发"),
    ("docs.rs", "development", "编码开发"),
    ("rust-lang.org", "development", "资料阅读"),
    ("developer.mozilla.org", "development", "资料阅读"),
    ("developer.apple.com", "development", "资料阅读"),
    ("developer.android.com", "development", "资料阅读"),
    ("learn.microsoft.com", "development", "资料阅读"),
    ("devdocs.io", "development", "资料阅读"),
    ("juejin.cn", "development", "资料阅读"),
    ("csdn.net", "development", "资料阅读"),
    ("segmentfault.com", "development", "资料阅读"),
    ("cnblogs.com", "development", "资料阅读"),
    ("oschina.net", "development", "资料阅读"),
    ("v2ex.com", "development", "资料阅读"),
    ("leetcode.com", "development", "编码开发"),
    ("leetcode.cn", "development", "编码开发"),
    ("kaggle.com", "development", "编码开发"),
    ("huggingface.co", "development", "编码开发"),
    ("vercel.com", "development", "编码开发"),
    ("netlify.com", "development", "编码开发"),
    ("cloudflare.com", "development", "编码开发"),
    ("console.aliyun.com", "development", "编码开发"),
    ("cloud.tencent.com", "development", "编码开发"),
    ("console.cloud.google.com", "development", "编码开发"),
    ("portal.azure.com", "development", "编码开发"),
    ("aws.amazon.com", "development", "编码开发"),
    ("jsfiddle.net", "development", "编码开发"),
    ("codepen.io", "development", "编码开发"),
    ("codesandbox.io", "development", "编码开发"),
    ("regex101.com", "development", "编码开发"),
    ("dockerhub.com", "development", "编码开发"),
    ("hub.docker.com", "development", "编码开发"),
    // AI assistants / productivity
    ("chatgpt.com", "productivity", "AI 协作"),
    ("chat.openai.com", "productivity", "AI 协作"),
    ("claude.ai", "productivity", "AI 协作"),
    ("gemini.google.com", "productivity", "AI 协作"),
    ("poe.com", "productivity", "AI 协作"),
    ("perplexity.ai", "productivity", "AI 协作"),
    ("kimi.moonshot.cn", "productivity", "AI 协作"),
    ("kimi.com", "productivity", "AI 协作"),
    ("chat.deepseek.com", "productivity", "AI 协作"),
    ("tongyi.aliyun.com", "productivity", "AI 协作"),
    ("yiyan.baidu.com", "productivity", "AI 协作"),
    ("doubao.com", "productivity", "AI 协作"),
    ("chatglm.cn", "productivity", "AI 协作"),
    // Docs / notes / task management
    ("docs.google.com", "productivity", "内容撰写"),
    ("drive.google.com", "productivity", "内容撰写"),
    ("notion.so", "productivity", "内容撰写"),
    ("notion.site", "productivity", "资料阅读"),
    ("yuque.com", "productivity", "内容撰写"),
    ("docs.qq.com", "productivity", "内容撰写"),
    ("shimo.im", "productivity", "内容撰写"),
    ("wolai.com", "productivity", "内容撰写"),
    ("atlassian.net", "productivity", "任务规划"),
    ("trello.com", "productivity", "任务规划"),
    ("asana.com", "productivity", "任务规划"),
    ("linear.app", "productivity", "任务规划"),
    ("teambition.com", "productivity", "任务规划"),
    ("tower.im", "productivity", "任务规划"),
    ("todoist.com", "productivity", "任务规划"),
    ("overleaf.com", "productivity", "内容撰写"),
    ("processon.com", "productivity", "内容撰写"),
    ("draw.io", "productivity", "内容撰写"),
    ("app.diagrams.net", "productivity", "内容撰写"),
    // Communication / meetings / mail
    ("feishu.cn", "communication", "会议沟通"),
    ("larksuite.com", "communication", "会议沟通"),
    ("dingtalk.com", "communication", "会议沟通"),
    ("slack.com", "communication", "即时聊天"),
    ("discord.com", "communication", "即时聊天"),
    ("web.telegram.org", "communication", "即时聊天"),
    ("web.whatsapp.com", "communication", "即时聊天"),
    ("wx.qq.com", "communication", "即时聊天"),
    ("meet.google.com", "communication", "会议沟通"),
    ("zoom.us", "communication", "会议沟通"),
    ("teams.microsoft.com", "communication", "会议沟通"),
    ("meeting.tencent.com", "communication", "会议沟通"),
    ("mail.google.com", "communication", "内容撰写"),
    ("outlook.live.com", "communication", "内容撰写"),
    ("outlook.office.com", "communication", "内容撰写"),
    ("mail.qq.com", "communication", "内容撰写"),
    ("mail.163.com", "communication", "内容撰写"),
    // Creative / design
    ("figma.com", "creative", "设计创作"),
    ("canva.com", "creative", "设计创作"),
    ("canva.cn", "creative", "设计创作"),
    ("dribbble.com", "creative", "设计创作"),
    ("behance.net", "creative", "设计创作"),
    ("mastergo.com", "creative", "设计创作"),
    ("js.design", "creative", "设计创作"),
    ("unsplash.com", "creative", "设计创作"),
    ("iconfont.cn", "creative", "设计创作"),
    // Media / entertainment
    ("youtube.com", "media", "视频内容"),
    ("bilibili.com", "media", "视频内容"),
    ("douyin.com", "media", "视频内容"),
    ("tiktok.com", "media", "视频内容"),
    ("iqiyi.com", "media", "视频内容"),
    ("youku.com", "media", "视频内容"),
    ("v.qq.com", "media", "视频内容"),
    ("mgtv.com", "media", "视频内容"),
    ("netflix.com", "media", "视频内容"),
    ("twitch.tv", "media", "视频内容"),
    ("douyu.com", "media", "视频内容"),
    ("huya.com", "media", "视频内容"),
    ("acfun.cn", "media", "视频内容"),
    ("music.163.com", "media", "音乐音频"),
    ("y.qq.com", "media", "音乐音频"),
    ("spotify.com", "media", "音乐音频"),
    ("music.apple.com", "media", "音乐音频"),
    ("soundcloud.com", "media", "音乐音频"),
    ("xiaoyuzhoufm.com", "media", "音乐音频"),
    ("steampowered.com", "media", "休息娱乐"),
    ("steamcommunity.com", "media", "休息娱乐"),
    ("epicgames.com", "media", "休息娱乐"),
    ("weibo.com", "media", "休息娱乐"),
    ("xiaohongshu.com", "media", "休息娱乐"),
    ("instagram.com", "media", "休息娱乐"),
    ("facebook.com", "media", "休息娱乐"),
    ("tieba.baidu.com", "media", "休息娱乐"),
    ("hupu.com", "media", "休息娱乐"),
    ("taobao.com", "media", "休息娱乐"),
    ("tmall.com", "media", "休息娱乐"),
    ("jd.com", "media", "休息娱乐"),
    ("pinduoduo.com", "media", "休息娱乐"),
    ("smzdm.com", "media", "休息娱乐"),
    // Reference / reading / search (keeps browser category, provides semantic hint)
    ("zhihu.com", "browser", "资料阅读"),
    ("twitter.com", "browser", "资料阅读"),
    ("x.com", "browser", "资料阅读"),
    ("reddit.com", "browser", "资料阅读"),
    ("news.ycombinator.com", "browser", "资料阅读"),
    ("medium.com", "browser", "资料阅读"),
    ("infoq.cn", "browser", "资料阅读"),
    ("36kr.com", "browser", "资料阅读"),
    ("sspai.com", "browser", "资料阅读"),
    ("ithome.com", "browser", "资料阅读"),
    ("wikipedia.org", "browser", "资料调研"),
    ("google.com", "browser", "资料调研"),
    ("bing.com", "browser", "资料调研"),
    ("baidu.com", "browser", "资料调研"),
    ("duckduckgo.com", "browser", "资料调研"),
    ("translate.google.com", "browser", "资料阅读"),
    ("deepl.com", "browser", "资料阅读"),
];

/// Word-boundary app name -> base category key.
const APP_TABLE: &[(&str, &str)] = &[
    // Development
    ("jupyter", "development"),
    ("rstudio", "development"),
    ("matlab", "development"),
    ("unity", "development"),
    ("unreal", "development"),
    ("godot", "development"),
    ("termius", "development"),
    ("xshell", "development"),
    ("finalshell", "development"),
    ("tabby", "development"),
    ("apifox", "development"),
    ("apipost", "development"),
    ("wireshark", "development"),
    ("virtualbox", "development"),
    ("vmware", "development"),
    ("parallels", "development"),
    ("utm", "development"),
    ("mongodb compass", "development"),
    ("redisinsight", "development"),
    ("another redis", "development"),
    // Productivity / notes / academic
    ("语雀", "productivity"),
    ("yuque", "productivity"),
    ("zotero", "productivity"),
    ("anki", "productivity"),
    ("calibre", "productivity"),
    ("goodnotes", "productivity"),
    ("notability", "productivity"),
    ("marginnote", "productivity"),
    ("有道", "productivity"),
    ("eudic", "productivity"),
    ("欧路词典", "productivity"),
    ("百度网盘", "productivity"),
    ("baidunetdisk", "productivity"),
    ("夸克", "productivity"),
    ("飞书文档", "productivity"),
    ("腾讯文档", "productivity"),
    ("mweb", "productivity"),
    ("思源笔记", "productivity"),
    ("siyuan", "productivity"),
    ("flomo", "productivity"),
    // Communication / meetings
    ("腾讯会议", "communication"),
    ("wemeet", "communication"),
    ("voov", "communication"),
    ("webex", "communication"),
    ("mattermost", "communication"),
    ("rocket.chat", "communication"),
    // Creative / design
    ("blender", "creative"),
    ("cinema 4d", "creative"),
    ("davinci", "creative"),
    ("premiere", "creative"),
    ("final cut", "creative"),
    ("after effects", "creative"),
    ("audacity", "creative"),
    ("剪映", "creative"),
    ("capcut", "creative"),
    ("obs", "creative"),
    ("obs studio", "creative"),
    ("procreate", "creative"),
    ("即时设计", "creative"),
    ("mastergo", "creative"),
    // Media / entertainment
    ("腾讯视频", "media"),
    ("优酷", "media"),
    ("芒果tv", "media"),
    ("抖音", "media"),
    ("快手", "media"),
    ("iina", "media"),
    ("vlc", "media"),
    ("potplayer", "media"),
    ("mpv", "media"),
    ("微信读书", "media"),
    ("weread", "media"),
    ("kindle", "media"),
    ("crossover", "media"),
];

/// Looks up a domain or URL in the built-in table using longest-suffix matching.
pub fn builtin_domain_category(url_or_domain: &str) -> Option<(&'static str, &'static str)> {
    let domain = crate::privacy::normalize_domain_rule(url_or_domain)?;
    let domain = domain.split(':').next().unwrap_or("");
    if domain.is_empty() {
        return None;
    }

    let mut best: Option<(usize, &'static str, &'static str)> = None;
    for (suffix, base, semantic) in DOMAIN_TABLE {
        let hit = domain == *suffix || domain.ends_with(&format!(".{suffix}"));
        if hit && best.is_none_or(|(len, _, _)| suffix.len() > len) {
            best = Some((suffix.len(), base, semantic));
        }
    }
    best.map(|(_, base, semantic)| (base, semantic))
}

/// Word-boundary substring match so short tokens (`obs`, `unity`) do not collide
/// with unrelated words (`obsidian`, `community`).
pub fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut search_from = 0;
    while let Some(pos) = haystack[search_from..].find(needle) {
        let start = search_from + pos;
        let end = start + needle.len();
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        search_from = start
            + haystack[start..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
    }
    false
}

/// Looks up a lowercase app identity in the built-in app knowledge table.
pub fn builtin_app_category(app_lower: &str) -> Option<&'static str> {
    APP_TABLE
        .iter()
        .find(|(pattern, _)| contains_ascii_word(app_lower, pattern))
        .map(|(_, category)| *category)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_longest_domain_suffix() {
        assert_eq!(
            builtin_domain_category("https://github.com/org/repo"),
            Some(("development", "编码开发"))
        );
        assert_eq!(
            builtin_domain_category("https://tieba.baidu.com/p/123"),
            Some(("media", "休息娱乐"))
        );
        assert_eq!(
            builtin_domain_category("https://v.qq.com/x/cover"),
            Some(("media", "视频内容"))
        );
        assert_eq!(
            builtin_domain_category("https://mail.qq.com/inbox"),
            Some(("communication", "内容撰写"))
        );
        assert_eq!(
            builtin_domain_category("zhihu.com"),
            Some(("browser", "资料阅读"))
        );
        assert_eq!(builtin_domain_category("https://unknown.example"), None);
    }

    #[test]
    fn respects_word_boundaries_for_apps() {
        assert_eq!(builtin_app_category("obs studio"), Some("creative"));
        assert_eq!(builtin_app_category("obsidian"), None);
        assert_eq!(builtin_app_category("community"), None);
        assert_eq!(builtin_app_category("unity hub"), Some("development"));
        assert_eq!(builtin_app_category("腾讯会议"), Some("communication"));
    }
}

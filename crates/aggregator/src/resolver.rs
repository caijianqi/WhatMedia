//! 聚合播放页（如 `/share/...`）真实流地址解析器。
//!
//! 部分 MacCMS 采集源（如非凡 `feifan`、量子 `lzyun` 等）下发的不是直接 `.m3u8` / `.mp4`，
//! 而是 HTML 网页播放器地址（如 `https://svip.feifei-play.com/share/xxxx`）。
//! 本模块在入库阶段并发解析分享页中的真实媒体流地址，确保落库的 `media_file.path`
//! 全部是原生播放器（mpv / Media3）可直接拉取的直链。

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use regex::Regex;
use tokio::sync::Semaphore;

use crate::model::{VodEpisode, VodRoute};

/// 判断 URL 是否已经是播放器可直接拉取的媒体直链（无需网络解析）。
pub fn is_direct_media_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    let path_only = lower.split(['?', '#']).next().unwrap_or(&lower);
    const DIRECT_EXTS: &[&str] = &[
        ".m3u8", ".mp4", ".mkv", ".flv", ".ts", ".webm", ".mov", ".m4v",
    ];
    DIRECT_EXTS.iter().any(|ext| path_only.ends_with(ext))
}

/// 判断 URL 是否属于网页分享/解析页（例如 `/share/...`、`.html` 或无媒体扩展名）。
pub fn is_share_page_url(url: &str) -> bool {
    !is_direct_media_url(url)
}

/// 计算单条线路的直链优先级（数字越小优先级越高）：
/// 0 = M3U8 直链；1 = MP4/其他直链；2 = 未知非分享页；3 = `/share/` 或 `.html` 分享页。
pub fn route_priority(route: &VodRoute) -> u8 {
    let is_m3u8_name = route.play_from.to_ascii_lowercase().contains("m3u8");
    let has_m3u8_url = route
        .episodes
        .iter()
        .any(|ep| ep.play_url.to_ascii_lowercase().contains(".m3u8"));
    let has_direct_stream = route
        .episodes
        .iter()
        .any(|ep| is_direct_media_url(&ep.play_url));
    let is_share_or_html = route.episodes.iter().any(|ep| {
        let lower = ep.play_url.to_ascii_lowercase();
        lower.contains("/share/") || lower.contains("/player/") || lower.contains(".html")
    });

    if has_m3u8_url || (is_m3u8_name && !is_share_or_html) {
        0
    } else if has_direct_stream && !is_share_or_html {
        1
    } else if is_share_or_html {
        3
    } else {
        2
    }
}

/// 从分享页 HTML 源码中提取真实的 `.m3u8` / `.mp4` 流地址，并按 `base_url` 补全相对路径。
pub fn extract_stream_url_from_html(html: &str, base_url: &reqwest::Url) -> Option<String> {
    static RE_VAR_MAIN: OnceLock<Regex> = OnceLock::new();
    static RE_PLAYER_URL: OnceLock<Regex> = OnceLock::new();
    static RE_ABS_MEDIA: OnceLock<Regex> = OnceLock::new();
    static RE_REL_MEDIA: OnceLock<Regex> = OnceLock::new();

    // 反转义常见 JSON / HTML 实体（例如 `https:\/\/cdn.example.com\/index.m3u8`）
    let normalized = html.replace("\\/", "/").replace("&amp;", "&");

    // 1. 非凡 / 量子 / 暴风等主流 /share/ 播放器：`var main = "/20260726/.../index.m3u8";`
    let re_main = RE_VAR_MAIN.get_or_init(|| {
        Regex::new(r#"(?i)var\s+main\s*=\s*["']([^"'\r\n]+\.(?:m3u8|mp4)(?:\?[^"'\r\n]*)?)["']"#)
            .unwrap()
    });
    if let Some(cap) = re_main.captures(&normalized) {
        if let Some(resolved) = join_candidate(base_url, &cap[1]) {
            return Some(resolved);
        }
    }

    // 2. DPlayer / ArtPlayer / MacCMS 播放器配置：`url: "..."` / `playurl = "..."`
    let re_player = RE_PLAYER_URL.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:url|playurl|play_url|videourl|video_url|src)\s*[:=]\s*["']([^"'\r\n]+\.(?:m3u8|mp4)(?:\?[^"'\r\n]*)?)["']"#,
        )
        .unwrap()
    });
    if let Some(cap) = re_player.captures(&normalized) {
        if let Some(resolved) = join_candidate(base_url, &cap[1]) {
            return Some(resolved);
        }
    }

    // 3. 页面任意绝对 http(s)://...(.m3u8|.mp4)
    let re_abs = RE_ABS_MEDIA.get_or_init(|| {
        Regex::new(r#"https?://[^\s"'<>\\]+\.(?:m3u8|mp4)(?:\?[^\s"'<>\\]*)?"#).unwrap()
    });
    if let Some(m) = re_abs.find(&normalized) {
        if let Some(resolved) = join_candidate(base_url, m.as_str()) {
            return Some(resolved);
        }
    }

    // 4. 页面任意相对路径 `"/.../index.m3u8"`
    let re_rel = RE_REL_MEDIA.get_or_init(|| {
        Regex::new(r#"["'](/[^"'\s<>]+\.(?:m3u8|mp4)(?:\?[^"'\s<>]*)?)["']"#).unwrap()
    });
    if let Some(cap) = re_rel.captures(&normalized) {
        if let Some(resolved) = join_candidate(base_url, &cap[1]) {
            return Some(resolved);
        }
    }

    None
}

fn join_candidate(base_url: &reqwest::Url, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let joined = base_url.join(trimmed).ok()?;
    match joined.scheme() {
        "http" | "https" => Some(joined.to_string()),
        _ => None,
    }
}

/// 构造用于解析分享页的 HTTP 客户端。
pub fn build_resolver_client() -> reqwest::Client {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::limited(8))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36")
        .build()
        .unwrap_or_default()
}

/// 解析单个播放地址：
/// - 若已是直链（`.m3u8` / `.mp4` 等），立即原样返回，零网络开销；
/// - 若是 `/share/` 等网页地址，请求页面提取真实媒体流地址；
/// - 解析失败返回 `None`。
pub async fn resolve_playable_url(client: &reqwest::Client, raw_url: &str) -> Option<String> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_direct_media_url(trimmed) {
        return Some(trimmed.to_string());
    }

    let Ok(parsed) = reqwest::Url::parse(trimmed) else {
        return None;
    };

    let mut req = client
        .get(parsed.as_str())
        .header("Accept", "text/html,application/xhtml+xml,*/*");
    if let Some(host) = parsed.host_str() {
        req = req.header("Referer", format!("{}://{}/", parsed.scheme(), host));
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!(url = %trimmed, error = %e, "分享页真实地址解析请求失败");
            return None;
        }
    };

    if !resp.status().is_success() {
        return None;
    }

    let final_url = resp.url().clone();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if is_direct_media_url(final_url.as_str())
        || content_type.contains("mpegurl")
        || content_type.starts_with("video/")
    {
        return Some(final_url.to_string());
    }

    let body = resp.text().await.ok()?;
    let extracted = extract_stream_url_from_html(&body, &final_url);
    if let Some(ref u) = extracted {
        tracing::info!(from = %trimmed, to = %u, "已从分享页解析出真实直链");
    } else {
        tracing::debug!(url = %trimmed, "分享页未提取到真实媒体流地址");
    }
    extracted
}

/// 并发解析一条线路下的全部剧集播放地址（保持原集数顺序）。
///
/// - 已是直链的线路会直接零开销返回；
/// - 分享页线路会按 `max_concurrency` 限流并发解析，过滤掉无法提取真实流地址的无效分集。
pub async fn resolve_route_episodes(route: &VodRoute, max_concurrency: usize) -> Vec<VodEpisode> {
    if route
        .episodes
        .iter()
        .all(|ep| is_direct_media_url(&ep.play_url))
    {
        return route.episodes.clone();
    }

    let client = Arc::new(build_resolver_client());
    let sem = Arc::new(Semaphore::new(max_concurrency.max(1)));
    let mut handles = Vec::with_capacity(route.episodes.len());

    for (pos, ep) in route.episodes.iter().cloned().enumerate() {
        let client = client.clone();
        let sem = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.ok()?;
            let resolved = resolve_playable_url(&client, &ep.play_url).await?;
            Some((
                pos,
                VodEpisode {
                    name: ep.name,
                    play_url: resolved,
                    index: ep.index,
                },
            ))
        }));
    }

    let mut pairs = Vec::new();
    for h in handles {
        if let Ok(Some(item)) = h.await {
            pairs.push(item);
        }
    }
    pairs.sort_by_key(|(pos, _)| *pos);
    pairs.into_iter().map(|(_, ep)| ep).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_media_urls_are_recognized() {
        assert!(is_direct_media_url("https://v.example.com/2026/index.m3u8"));
        assert!(is_direct_media_url(
            "https://v.example.com/2026/index.m3u8?token=abc"
        ));
        assert!(is_direct_media_url("http://cdn.example.com/movie.mp4"));
        assert!(!is_direct_media_url(
            "https://svip.feifei-play.com/share/7356610ae2a5aa113fcd89ccd0d0f059"
        ));
        assert!(!is_direct_media_url("https://example.com/play/123.html"));
    }

    #[test]
    fn extracts_feifei_var_main_relative_m3u8() {
        let base = reqwest::Url::parse(
            "https://svip.feifei-play.com/share/7356610ae2a5aa113fcd89ccd0d0f059",
        )
        .unwrap();
        let html = r#"
            <html><head><script>
            var main = "/20260726/8981_ad319e9b/index.m3u8?sign=xyz";
            var pic = "/poster.jpg";
            </script></head></html>
        "#;
        assert_eq!(
            extract_stream_url_from_html(html, &base).as_deref(),
            Some("https://svip.feifei-play.com/20260726/8981_ad319e9b/index.m3u8?sign=xyz")
        );
    }

    #[test]
    fn extracts_escaped_json_m3u8_url() {
        let base = reqwest::Url::parse("https://player.example.com/share/abc").unwrap();
        let html = r#"
            <script>
            const config = {"video":{"url":"https:\/\/cdn.example.com\/hls\/1080p\/index.m3u8?a=1&amp;b=2"}};
            </script>
        "#;
        assert_eq!(
            extract_stream_url_from_html(html, &base).as_deref(),
            Some("https://cdn.example.com/hls/1080p/index.m3u8?a=1&b=2")
        );
    }

    #[test]
    fn returns_none_for_html_without_media_url() {
        let base = reqwest::Url::parse("https://player.example.com/share/abc").unwrap();
        let html = "<html><body>404 Not Found</body></html>";
        assert_eq!(extract_stream_url_from_html(html, &base), None);
    }
}

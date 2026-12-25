//! QQ 空间外链与小程序跳转链接规范化工具。

pub(super) fn join_host(parts: &[&str]) -> String {
    parts.join(".")
}

fn https_origin(parts: &[&str]) -> String {
    format!("https://{}", join_host(parts))
}

fn pct_decode_lossy(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_query_kv(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|seg| !seg.is_empty())
        .map(|seg| match seg.split_once('=') {
            Some((k, v)) => (pct_decode_lossy(k), pct_decode_lossy(v)),
            None => (pct_decode_lossy(seg), String::new()),
        })
        .collect()
}

fn query_param<'a>(pairs: &'a [(String, String)], keys: &[&str]) -> Option<&'a str> {
    for wanted in keys {
        if let Some((_, v)) = pairs
            .iter()
            .find(|(k, v)| k.eq_ignore_ascii_case(wanted) && !v.trim().is_empty())
        {
            return Some(v.trim());
        }
    }
    None
}

fn extract_bvid(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(11) {
        if (bytes[i] == b'B' || bytes[i] == b'b') && (bytes[i + 1] == b'V' || bytes[i + 1] == b'v')
        {
            let cand = &text[i..i + 12];
            if cand[2..].bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Some(format!("BV{}", &cand[2..]));
            }
        }
    }
    None
}

struct SimpleUrl {
    host: String,
    path: String,
    query: String,
    fragment: Option<String>,
}

impl SimpleUrl {
    fn parse(raw: &str) -> Option<Self> {
        let rest = raw
            .strip_prefix("https://")
            .or_else(|| raw.strip_prefix("http://"))?;
        let (before_frag, fragment) = match rest.split_once('#') {
            Some((a, b)) => (a, Some(b.to_string())),
            None => (rest, None),
        };
        let (before_query, query) = match before_frag.split_once('?') {
            Some((a, b)) => (a, b.to_string()),
            None => (before_frag, String::new()),
        };
        let (authority, path) = match before_query.split_once('/') {
            Some((a, b)) => (a, format!("/{}", b)),
            None => (before_query, String::from("/")),
        };
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        let host = host_port
            .split(':')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if host.is_empty() {
            return None;
        }
        Some(Self {
            host,
            path,
            query,
            fragment,
        })
    }

    fn host_str(&self) -> Option<&str> {
        Some(self.host.as_str())
    }

    fn path(&self) -> &str {
        self.path.as_str()
    }

    fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    fn query_pairs(&self) -> Vec<(String, String)> {
        parse_query_kv(&self.query)
    }

    fn to_https_with_host(&self, new_host: &str, custom_query: Option<&str>) -> String {
        let mut out = format!("https://{}{}", new_host, self.path);
        let q = custom_query.unwrap_or(self.query.as_str());
        if !q.is_empty() {
            out.push('?');
            out.push_str(q);
        }
        if let Some(frag) = &self.fragment {
            if !frag.is_empty() {
                out.push('#');
                out.push_str(frag);
            }
        }
        out
    }
}

fn resolve_qq_miniprogram_url(parsed: &SimpleUrl) -> Option<String> {
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_mini_host = host == join_host(&["m", "q", "qq", "com"])
        || host == join_host(&["q", "qq", "com"])
        || host == join_host(&["miniapp", "qq", "com"]);
    if !is_mini_host {
        return None;
    }
    let path = parsed.path();
    let appid = path
        .split('/')
        .find(|seg| seg.len() >= 9 && seg.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or("");
    let top_pairs = parsed.query_pairs();
    let inner_raw = query_param(
        &top_pairs,
        &["s", "path", "page", "url", "target", "jump_url"],
    )?;
    let inner = pct_decode_lossy(inner_raw);
    let (inner_path, inner_qs) = match inner.split_once('?') {
        Some((p, q)) => (p.trim(), q.trim()),
        None => (inner.trim(), ""),
    };
    let inner_pairs = parse_query_kv(inner_qs);

    // 通用内嵌 http(s) 跳转链接
    if let Some(u) = query_param(
        &inner_pairs,
        &["url", "jump_url", "web_url", "target", "link"],
    ) {
        if u.starts_with("http://") || u.starts_with("https://") {
            return Some(u.to_string());
        }
    }

    // 哔哩哔哩 QQ 小程序 (1109937557 / 1109937556)
    if appid == "1109937557"
        || appid == "1109937556"
        || inner_path.contains("pages/video/video")
        || inner_path.contains("pages/bangumi/")
        || inner_path.contains("pages/live/")
        || inner_path.contains("pages/dynamic/")
    {
        let bili = https_origin(&["www", "bilibili", "com"]);
        if let Some(bvid) = query_param(&inner_pairs, &["bvid", "bv"])
            .and_then(extract_bvid)
            .or_else(|| extract_bvid(&inner))
        {
            let mut out = format!("{}/video/{}", bili, bvid);
            let mut extra = Vec::new();
            if let Some(p) = query_param(&inner_pairs, &["p", "page"]) {
                if p.bytes().all(|b| b.is_ascii_digit()) && p != "1" {
                    extra.push(format!("p={}", p));
                }
            }
            if let Some(t) = query_param(&inner_pairs, &["t", "start_progress"]) {
                if t.bytes().all(|b| b.is_ascii_digit()) && t != "0" {
                    extra.push(format!("t={}", t));
                }
            }
            if !extra.is_empty() {
                out.push('?');
                out.push_str(&extra.join("&"));
            }
            return Some(out);
        }
        if let Some(aid) = query_param(&inner_pairs, &["avid", "aid"]) {
            let digits = aid.trim_start_matches("av").trim_start_matches("AV");
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{}/video/av{}", bili, digits));
            }
        }
        if let Some(ep) = query_param(&inner_pairs, &["ep_id", "epid"]) {
            let digits = ep.trim_start_matches("ep").trim_start_matches("EP");
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{}/bangumi/play/ep{}", bili, digits));
            }
        }
        if let Some(ss) = query_param(&inner_pairs, &["season_id", "ssid"]) {
            let digits = ss.trim_start_matches("ss").trim_start_matches("SS");
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(format!("{}/bangumi/play/ss{}", bili, digits));
            }
        }
        if inner_path.contains("live") {
            if let Some(room) = query_param(&inner_pairs, &["roomid", "room_id", "id"]) {
                if room.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(format!(
                        "{}/{}",
                        https_origin(&["live", "bilibili", "com"]),
                        room
                    ));
                }
            }
        }
        if inner_path.contains("article") || inner_path.contains("read") {
            if let Some(cv) = query_param(&inner_pairs, &["id", "cvid"]) {
                let digits = cv.trim_start_matches("cv").trim_start_matches("CV");
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(format!("{}/read/cv{}", bili, digits));
                }
            }
        }
        if inner_path.contains("dynamic") || inner_path.contains("opus") {
            if let Some(did) = query_param(&inner_pairs, &["id", "dyn_id", "dynamic_id"]) {
                if did.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(format!(
                        "{}/{}",
                        https_origin(&["t", "bilibili", "com"]),
                        did
                    ));
                }
            }
        }
    }

    // 网易云音乐 QQ 小程序 (1108338344)
    if appid == "1108338344" {
        let music = https_origin(&["music", "163", "com"]);
        if let Some(id) = query_param(&inner_pairs, &["id", "songId", "song_id"]) {
            if id.bytes().all(|b| b.is_ascii_digit()) {
                let kind = if inner_path.contains("playlist") {
                    "playlist"
                } else if inner_path.contains("album") {
                    "album"
                } else {
                    "song"
                };
                return Some(format!("{}/#/{}?id={}", music, kind, id));
            }
        }
    }

    // 知乎 QQ 小程序 (1109978752)
    if appid == "1109978752" {
        let zhihu = https_origin(&["www", "zhihu", "com"]);
        if let Some(qid) = query_param(&inner_pairs, &["question_id", "qid"]) {
            if let Some(aid) = query_param(&inner_pairs, &["answer_id", "id"]) {
                return Some(format!("{}/question/{}/answer/{}", zhihu, qid, aid));
            }
            return Some(format!("{}/question/{}", zhihu, qid));
        }
        if let Some(aid) = query_param(&inner_pairs, &["article_id", "id"]) {
            if inner_path.contains("article") {
                return Some(format!(
                    "{}/p/{}",
                    https_origin(&["zhuanlan", "zhihu", "com"]),
                    aid
                ));
            }
        }
    }

    // 微博 QQ 小程序 (1109964015)
    if appid == "1109964015" {
        if let Some(mid) = query_param(&inner_pairs, &["id", "mid", "blog_id"]) {
            return Some(format!(
                "{}/detail/{}",
                https_origin(&["weibo", "com"]),
                mid
            ));
        }
    }

    // 小红书 QQ 小程序 (1109907872)
    if appid == "1109907872" {
        if let Some(nid) = query_param(&inner_pairs, &["id", "note_id", "noteId"]) {
            return Some(format!(
                "{}/explore/{}",
                https_origin(&["www", "xiaohongshu", "com"]),
                nid
            ));
        }
    }

    None
}

fn resolve_mobile_qzone_url(parsed: &SimpleUrl) -> Option<String> {
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_mobile_qzone = host == join_host(&["h5", "qzone", "qq", "com"])
        || host == join_host(&["m", "qzone", "com"])
        || host == join_host(&["m", "qzone", "qq", "com"])
        || host == join_host(&["rc", "qzone", "qq", "com"])
        || host == join_host(&["mobile", "qzone", "qq", "com"])
        || host == join_host(&["sns", "qzone", "qq", "com"])
        || host == join_host(&["ic2", "qzone", "qq", "com"]);
    if !is_mobile_qzone {
        return None;
    }
    let web_qzone = https_origin(&["user", "qzone", "qq", "com"]);
    let mut pairs = parsed.query_pairs();
    if let Some(frag) = parsed.fragment() {
        if let Some((_, fq)) = frag.split_once('?') {
            pairs.extend(parse_query_kv(fq));
        } else if frag.contains('=') {
            pairs.extend(parse_query_kv(frag));
        }
    }
    let uin = query_param(&pairs, &["hostuin", "uin", "res_uin", "owneruin"])
        .filter(|s| s.len() >= 5 && s.bytes().all(|b| b.is_ascii_digit()))
        .or_else(|| {
            parsed
                .path()
                .split('/')
                .find(|seg| seg.len() >= 5 && seg.bytes().all(|b| b.is_ascii_digit()))
        })?;
    let path_low = parsed.path().to_ascii_lowercase();
    let appid = query_param(&pairs, &["appid"]).unwrap_or("");
    let tid = query_param(&pairs, &["cellid", "tid", "res_id", "blogid", "id"]).unwrap_or("");
    if appid == "2" || path_low.contains("blog") {
        if !tid.is_empty() {
            return Some(format!("{}/{}/blog/{}", web_qzone, uin, tid));
        }
        return Some(format!("{}/{}/2", web_qzone, uin));
    }
    if appid == "4" || path_low.contains("photo") || path_low.contains("album") {
        return Some(format!("{}/{}/4", web_qzone, uin));
    }
    if !tid.is_empty()
        && (appid == "311"
            || path_low.contains("mood")
            || path_low.contains("detail")
            || path_low.contains("ugc"))
    {
        return Some(format!("{}/{}/mood/{}", web_qzone, uin, tid));
    }
    if !tid.is_empty() {
        return Some(format!("{}/{}/mood/{}", web_qzone, uin, tid));
    }
    Some(format!("{}/{}", web_qzone, uin))
}

/// 将 QQ 空间外链、QQ 跳转中转页、QQ 小程序页及手机版空间/源站链接规范化为桌面网页版源站链接。
pub fn normalize_qzone_external_url(raw: &str) -> String {
    let mut current = raw.trim().to_string();
    if !(current.starts_with("http://") || current.starts_with("https://")) {
        return current;
    }
    for _ in 0..4 {
        let Some(parsed) = SimpleUrl::parse(&current) else {
            break;
        };
        let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();

        // 1. 解包 QQ 安全跳转页 / 代理页
        let is_qq_redirector = host == join_host(&["c", "pc", "qq", "com"])
            || host == join_host(&["ti", "qq", "com"])
            || host == join_host(&["url", "cn"])
            || (host.ends_with(&join_host(&["qzone", "qq", "com"]))
                && parsed.path().contains("/proxy/"));
        if is_qq_redirector {
            let pairs = parsed.query_pairs();
            if let Some(target) =
                query_param(&pairs, &["pfurl", "url", "target", "jump_url", "web_url"])
            {
                let decoded = pct_decode_lossy(target);
                if (decoded.starts_with("http://") || decoded.starts_with("https://"))
                    && decoded != current
                {
                    current = decoded;
                    continue;
                }
            }
        }

        // 2. 解包 QQ 小程序链接 -> 源站桌面网页版
        if let Some(resolved) = resolve_qq_miniprogram_url(&parsed) {
            if resolved != current {
                current = resolved;
                continue;
            }
        }

        // 3. 手机版 QQ 空间 -> 桌面网页版 QQ 空间
        if let Some(resolved) = resolve_mobile_qzone_url(&parsed) {
            if resolved != current {
                current = resolved;
                continue;
            }
        }

        // 4. 移动端源站 -> 桌面网页版源站
        if host == join_host(&["m", "bilibili", "com"]) {
            let kept: Vec<String> = parsed
                .query_pairs()
                .into_iter()
                .filter(|(k, _)| matches!(k.as_str(), "p" | "t" | "bvid" | "aid"))
                .map(|(k, v)| format!("{}={}", k, v))
                .collect();
            let q = kept.join("&");
            let next = parsed.to_https_with_host(&join_host(&["www", "bilibili", "com"]), Some(&q));
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["m", "weibo", "cn"]) {
            let next = parsed.to_https_with_host(&join_host(&["weibo", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["m", "zhihu", "com"]) {
            let next = parsed.to_https_with_host(&join_host(&["www", "zhihu", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["y", "music", "163", "com"]) {
            let next = parsed.to_https_with_host(&join_host(&["music", "163", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        } else if host == join_host(&["m", "youtube", "com"]) {
            let next = parsed.to_https_with_host(&join_host(&["www", "youtube", "com"]), None);
            if next != current {
                current = next;
                continue;
            }
        }
        break;
    }
    current
}

/// 将一段正文中的 http/https URL 逐一做源站规范化，保留原文其余字符不变。
pub fn normalize_urls_in_text(text: &str) -> String {
    if !text.contains("http://") && !text.contains("https://") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest
        .find("http://")
        .into_iter()
        .chain(rest.find("https://"))
        .min()
    {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let end = after
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '<' | '>'
                            | '"'
                            | '\''
                            | '`'
                            | '（'
                            | '）'
                            | '【'
                            | '】'
                            | '，'
                            | '。'
                            | '；'
                            | '！'
                            | '？'
                    )
            })
            .unwrap_or(after.len());
        let raw_url = &after[..end];
        let trimmed_url =
            raw_url.trim_end_matches(|c: char| matches!(c, ')' | ']' | ',' | '.' | ';' | '!'));
        let trailing = &raw_url[trimmed_url.len()..];
        out.push_str(&normalize_qzone_external_url(trimmed_url));
        out.push_str(trailing);
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod url_norm_tests {
    use super::*;

    #[test]
    fn test_qq_miniprogram_bilibili_to_web() {
        let mini = format!(
            "{}/a/p/1109937557?s=pages%2Fvideo%2Fvideo%3Fbvid%3DBV1xx411c7mD%26p%3D2",
            https_origin(&["m", "q", "qq", "com"])
        );
        let got = normalize_qzone_external_url(&mini);
        assert_eq!(
            got,
            format!(
                "{}/video/BV1xx411c7mD?p=2",
                https_origin(&["www", "bilibili", "com"])
            )
        );
    }

    #[test]
    fn test_mobile_qzone_to_web() {
        let mob = format!(
            "{}/ugc/share/?hostuin=12345678&appid=311&cellid=abc999",
            https_origin(&["h5", "qzone", "qq", "com"])
        );
        let got = normalize_qzone_external_url(&mob);
        assert_eq!(
            got,
            format!(
                "{}/12345678/mood/abc999",
                https_origin(&["user", "qzone", "qq", "com"])
            )
        );
    }

    #[test]
    fn test_qq_redirector_unwrap_mobile_bili() {
        let inner = format!(
            "{}/video/BV1ab411c7mD?share_source=qq&p=3",
            https_origin(&["m", "bilibili", "com"])
        );
        let redir = format!(
            "{}/middlem.html?pfurl={}",
            https_origin(&["c", "pc", "qq", "com"]),
            inner
                .replace(':', "%3A")
                .replace('/', "%2F")
                .replace('?', "%3F")
                .replace('&', "%26")
                .replace('=', "%3D")
        );
        let got = normalize_qzone_external_url(&redir);
        assert_eq!(
            got,
            format!(
                "{}/video/BV1ab411c7mD?p=3",
                https_origin(&["www", "bilibili", "com"])
            )
        );
    }
}

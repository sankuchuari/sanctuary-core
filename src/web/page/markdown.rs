//! 服务端 Markdown 渲染器：Front-Matter 解析、目录大纲生成、HTML 白名单清洗与纯文本摘要提取。

#[allow(unused_imports)]
use super::{cards::*, common::*, shell::*, shell_css_asset, shell_js_asset};
#[allow(unused_imports)]
use crate::{AppState, config::load_zone_setting, content_db, db, live::LiveSession};
#[allow(unused_imports)]
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{Html, IntoResponse, Redirect, Response},
};

pub(super) struct DiaryFrontMatter {
    pub(super) title: String,
    pub(super) summary: String, // 优先读取 description，兼容 summary
    pub(super) tags: Vec<String>,
    pub(super) body: String, // 剥离 YAML Front Matter 后的正文
}

pub(super) fn parse_diary_front_matter(markdown: &str, fallback_id: i64) -> DiaryFrontMatter {
    let normalized = markdown.replace("\r\n", "\n");
    let trimmed = normalized.trim_start();

    let mut title = String::new();
    let mut summary = String::new();
    let mut tags: Vec<String> = Vec::new();
    let mut body = normalized.clone();

    if let Some(rest) = trimmed.strip_prefix("---\n")
        && let Some(end_idx) = rest.find("\n---")
    {
        let yaml_block = &rest[..end_idx];
        let after_yaml = &rest[end_idx + 4..];
        body = after_yaml
            .strip_prefix('\n')
            .unwrap_or(after_yaml)
            .to_string();

        let mut in_tags_list = false;
        for raw_line in yaml_block.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            // 支持 YAML 多行数组写法:
            // tags:
            //   - markdown
            //   - 工具
            if in_tags_list {
                if let Some(item) = line.strip_prefix("- ") {
                    let clean = item.trim().trim_matches('"').trim_matches('\'').to_string();
                    if !clean.is_empty() {
                        tags.push(clean);
                    }
                    continue;
                } else {
                    in_tags_list = false;
                }
            }

            if let Some((k, v)) = line.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                match key {
                    "title" => {
                        title = val.trim_matches('"').trim_matches('\'').to_string();
                    }
                    "description" | "summary" => {
                        if summary.is_empty() || key == "description" {
                            summary = val.trim_matches('"').trim_matches('\'').to_string();
                        }
                    }
                    "tags" => {
                        if val.is_empty() {
                            in_tags_list = true;
                        } else {
                            let inner = val.trim_start_matches('[').trim_end_matches(']');
                            tags = inner
                                .split([',', '，'])
                                .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // 兜底：若 YAML 未写 title，则取正文第一行非空文本
    if title.is_empty() {
        title = body
            .lines()
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with('<'))
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("日志 #{}", fallback_id));
    }

    DiaryFrontMatter {
        title,
        summary,
        tags,
        body,
    }
}

pub(super) fn build_log_toc_aside(markdown_body: &str) -> String {
    let mut items_html = String::new();
    let mut in_fence = false;
    let mut idx = 0usize;

    for raw_line in markdown_body.lines() {
        let t = raw_line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }

        let (level, title) = if let Some(rest) = t.strip_prefix("#### ") {
            (4, rest.trim())
        } else if let Some(rest) = t.strip_prefix("### ") {
            (3, rest.trim())
        } else if let Some(rest) = t.strip_prefix("## ") {
            (2, rest.trim())
        } else if let Some(rest) = t.strip_prefix("# ") {
            (1, rest.trim())
        } else {
            continue;
        };

        if title.is_empty() {
            continue;
        }

        let active_cls = if idx == 0 { " active" } else { "" };
        items_html.push_str(&format!(
            r##"
            <a href="#sec-h-{idx}" class="tl-nav-item toc-lv-{level}{active_cls}" data-target="sec-h-{idx}">
              <div class="tl-nav-title-clip">
                <span class="tl-nav-title-track">{title}</span>
              </div>
            </a>
            "##,
            idx = idx,
            level = level,
            active_cls = active_cls,
            title = escape_html(title),
        ));
        idx += 1;
    }

    if items_html.is_empty() {
        return String::new();
    }

    format!(
        r#"
        <aside class="logs-timeline-aside" data-sc-sidebar="expanded" data-sc-sidebar-kind="toc" data-sc-reader-toc>
          <div style="font-size:11.5px;font-weight:700;letter-spacing:1.4px;color:var(--md-sys-color-outline);margin-bottom:10px;padding-left:14px;">CONTENTS</div>
          <nav class="tl-nav-list" id="logTocNav">
            <div class="tl-progress-track">
              <div class="tl-progress-bar" id="tocProgressBar"></div>
            </div>
            <div class="tl-active-pill" id="tocActivePill"></div>
            {items_html}
          </nav>
        </aside>
        "#
    )
}

pub(super) fn is_safe_url_ssr(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    !lower.starts_with("javascript:")
        && !lower.starts_with("vbscript:")
        && !lower.starts_with("data:text/html")
}

pub(super) fn strip_qzone_hidden_placeholders(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut pos = 0usize;
    while pos < len {
        if bytes[pos] == b'<'
            && pos + 4 <= len
            && bytes[pos..pos + 4].eq_ignore_ascii_case(b"<div")
            && (pos + 4 == len || bytes[pos + 4].is_ascii_whitespace() || bytes[pos + 4] == b'>')
            && let Some(gt_rel) = raw[pos..].find('>')
        {
            let open_end = pos + gt_rel + 1;
            let open_tag_lower = raw[pos..open_end].to_ascii_lowercase();
            if open_tag_lower.contains("sx-ct-s")
                || open_tag_lower.contains("sx-ct-e")
                || open_tag_lower.contains("sx-pr-s")
                || open_tag_lower.contains("sx-pr-e")
            {
                let mut k = open_end;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k + 6 <= len && bytes[k..k + 6].eq_ignore_ascii_case(b"</div>") {
                    pos = k + 6;
                    continue;
                }
            }
        }
        let ch = raw[pos..].chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    out
}

pub(super) fn strip_trailing_nbsp_html(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut pos = 0usize;

    let trim_out_nbsp = |buf: &mut String| {
        let b = buf.as_bytes();
        let mut cut = b.len();
        let mut saw_nbsp = false;
        loop {
            if cut >= 6
                && (b[cut - 6..cut].eq_ignore_ascii_case(b"&nbsp;")
                    || b[cut - 6..cut].eq_ignore_ascii_case(b"&#160;"))
            {
                cut -= 6;
                saw_nbsp = true;
            } else if cut >= 1 && (b[cut - 1] == b' ' || b[cut - 1] == b'\t') {
                cut -= 1;
            } else {
                break;
            }
        }
        if saw_nbsp && cut > 0 && b[cut - 1] != b'>' {
            buf.truncate(cut);
        }
    };

    while pos < len {
        if bytes[pos] == b'<' {
            let rem = &bytes[pos..];
            let is_boundary = (rem.len() >= 6 && rem[..6].eq_ignore_ascii_case(b"</div>"))
                || (rem.len() >= 4 && rem[..4].eq_ignore_ascii_case(b"</p>"))
                || (rem.len() >= 7 && rem[..7].eq_ignore_ascii_case(b"</span>"))
                || (rem.len() >= 5 && rem[..5].eq_ignore_ascii_case(b"</li>"))
                || (rem.len() >= 3
                    && rem[..3].eq_ignore_ascii_case(b"<br")
                    && (rem.len() == 3 || matches!(rem[3], b' ' | b'/' | b'>')));
            if is_boundary {
                trim_out_nbsp(&mut out);
            }
        } else if bytes[pos] == b'\n' {
            trim_out_nbsp(&mut out);
        }
        let ch = raw[pos..].chars().next().unwrap();
        out.push(ch);
        pos += ch.len_utf8();
    }
    trim_out_nbsp(&mut out);
    out
}

pub(super) fn sanitize_embed_html_ssr(raw: &str) -> String {
    let mut s = strip_trailing_nbsp_html(&strip_qzone_hidden_placeholders(raw));
    for tag in [
        "script", "object", "embed", "applet", "base", "meta", "link", "form",
    ] {
        let open_pat = format!("<{} ", tag);
        let open_pat2 = format!("<{}>", tag);
        let close_pat = format!("</{}>", tag);
        loop {
            let lower = s.to_ascii_lowercase();
            let pos = lower.find(&open_pat).or_else(|| lower.find(&open_pat2));
            let Some(start) = pos else {
                break;
            };
            if let Some(rel_end) = lower[start..].find(&close_pat) {
                let end = start + rel_end + close_pat.len();
                s.replace_range(start..end, "");
            } else if let Some(rel_gt) = lower[start..].find('>') {
                s.replace_range(start..start + rel_gt + 1, "");
            } else {
                s.truncate(start);
                break;
            }
        }
    }
    // Strip inline event handlers like onclick=... / onerror=...
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace()
            && i + 3 < bytes.len()
            && (bytes[i + 1] == b'o' || bytes[i + 1] == b'O')
            && (bytes[i + 2] == b'n' || bytes[i + 2] == b'N')
            && bytes[i + 3].is_ascii_alphabetic()
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'=' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let q = bytes[j];
                    j += 1;
                    while j < bytes.len() && bytes[j] != q {
                        j += 1;
                    }
                    if j < bytes.len() {
                        j += 1;
                    }
                } else {
                    while j < bytes.len() && !bytes[j].is_ascii_whitespace() && bytes[j] != b'>' {
                        j += 1;
                    }
                }
                i = j;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub(super) fn is_safe_inline_html_tag(tag_name: &str) -> bool {
    matches!(
        tag_name,
        "a" | "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "br"
            | "center"
            | "cite"
            | "code"
            | "data"
            | "del"
            | "dfn"
            | "div"
            | "em"
            | "font"
            | "hr"
            | "i"
            | "img"
            | "ins"
            | "kbd"
            | "mark"
            | "p"
            | "q"
            | "rp"
            | "rt"
            | "ruby"
            | "s"
            | "samp"
            | "small"
            | "span"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "u"
            | "var"
            | "wbr"
    )
}

pub(super) fn is_block_html_start(trimmed: &str) -> Option<&'static str> {
    if !trimmed.starts_with('<') {
        return None;
    }
    if trimmed.starts_with("<!--") {
        return Some("comment");
    }
    let rest = &trimmed[1..];
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let tag = rest[..end].to_ascii_lowercase();
    match tag.as_str() {
        "div" => Some("div"),
        "section" => Some("section"),
        "article" => Some("article"),
        "aside" => Some("aside"),
        "header" => Some("header"),
        "footer" => Some("footer"),
        "nav" => Some("nav"),
        "main" => Some("main"),
        "details" => Some("details"),
        "summary" => Some("summary"),
        "table" => Some("table"),
        "figure" => Some("figure"),
        "figcaption" => Some("figcaption"),
        "center" => Some("center"),
        "style" => Some("style"),
        "svg" => Some("svg"),
        "blockquote" => Some("blockquote"),
        "pre" => Some("pre"),
        "ul" => Some("ul"),
        "ol" => Some("ol"),
        "dl" => Some("dl"),
        "iframe" => Some("iframe"),
        "video" => Some("video"),
        "audio" => Some("audio"),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" => Some("p"),
        "img" | "br" | "hr" | "source" => Some("void"),
        _ => None,
    }
}

pub(super) fn is_md_table_sep(line: &str) -> bool {
    let t = line.trim();
    if !t.contains('|') || !t.contains('-') {
        return false;
    }
    t.chars()
        .all(|c| c == '|' || c == '-' || c == ':' || c.is_whitespace())
}

pub(super) fn parse_md_table_row(row: &str) -> Vec<String> {
    let mut s = row.trim();
    if let Some(r) = s.strip_prefix('|') {
        s = r;
    }
    if let Some(r) = s.strip_suffix('|') {
        s = r;
    }
    s.split('|').map(|c| c.trim().to_string()).collect()
}

pub(super) fn render_inline_markdown_ssr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 32);
    let mut i = 0;
    let len = raw.len();

    while i < len {
        let rest = &raw[i..];

        // 1. Safe inline HTML tag pass-through
        if rest.starts_with('<')
            && let Some(gt) = rest.find('>')
        {
            let candidate = &rest[..=gt];
            let inner = candidate[1..gt].trim();
            let inner_no_slash = inner.strip_prefix('/').unwrap_or(inner).trim_start();
            let name_end = inner_no_slash
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(inner_no_slash.len());
            let tag_name = inner_no_slash[..name_end].to_ascii_lowercase();
            if !tag_name.is_empty() && is_safe_inline_html_tag(&tag_name) {
                out.push_str(&sanitize_embed_html_ssr(candidate));
                i += gt + 1;
                continue;
            }
        }

        // 2. Inline code `...`
        if rest.starts_with('`')
            && let Some(end) = rest[1..].find('`')
            && end > 0
        {
            out.push_str("<code>");
            out.push_str(&escape_html(&rest[1..1 + end]));
            out.push_str("</code>");
            i += end + 2;
            continue;
        }

        // 3. Nested badge link [![alt](imgUrl)](linkUrl)
        if rest.starts_with("[![")
            && let Some(alt_end) = rest[3..].find("](")
        {
            let alt = &rest[3..3 + alt_end];
            let after_img_open = &rest[3 + alt_end + 2..];
            if let Some(img_end) = after_img_open.find(")](") {
                let img_url = after_img_open[..img_end].replace("\\&", "&");
                let after_link_open = &after_img_open[img_end + 3..];
                if let Some(link_end) = after_link_open.find(')') {
                    let link_url = after_link_open[..link_end].replace("\\&", "&");
                    if is_safe_url_ssr(&img_url) && is_safe_url_ssr(&link_url) {
                        out.push_str(&format!(
                                r#"<a href="{}" target="_blank" rel="noopener" style="display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"><img src="{}" alt="{}" loading="lazy" decoding="async" style="height:24px;width:auto;border-radius:4px;margin:0;"></a>"#,
                                escape_html(&link_url),
                                escape_html(&img_url),
                                escape_html(alt),
                            ));
                        i += 3 + alt_end + 2 + img_end + 3 + link_end + 1;
                        continue;
                    }
                }
            }
        }

        // 4. Markdown image ![alt](url)
        if rest.starts_with("![")
            && let Some(alt_end) = rest[2..].find("](")
        {
            let alt = &rest[2..2 + alt_end];
            let after_open = &rest[2 + alt_end + 2..];
            if let Some(url_end) = after_open.find(')') {
                let img_url = after_open[..url_end].replace("\\&", "&");
                if is_safe_url_ssr(&img_url) {
                    let is_badge = img_url.contains("shields.io") || img_url.contains("badge");
                    let style = if is_badge {
                        "height:24px;width:auto;border-radius:4px;display:inline-block;vertical-align:middle;margin:2px 4px 2px 0;"
                    } else {
                        "max-width:100%;border-radius:12px;margin:6px 0;"
                    };
                    out.push_str(&format!(
                        r#"<img src="{}" alt="{}" loading="lazy" decoding="async" style="{}">"#,
                        ext_img_proxy_url(&img_url),
                        escape_html(alt),
                        style,
                    ));
                    i += 2 + alt_end + 2 + url_end + 1;
                    continue;
                }
            }
        }

        // 5. Markdown link [text](url)
        if rest.starts_with('[')
            && let Some(txt_end) = rest[1..].find("](")
        {
            let txt = &rest[1..1 + txt_end];
            if !txt.contains('[') {
                let after_open = &rest[1 + txt_end + 2..];
                if let Some(url_end) = after_open.find(')') {
                    let href = after_open[..url_end].trim();
                    if !href.is_empty() && is_safe_url_ssr(href) {
                        out.push_str(&format!(
                            r#"<a href="{}" target="_blank" rel="noopener">{}</a>"#,
                            escape_html(href),
                            render_inline_markdown_ssr(txt),
                        ));
                        i += 1 + txt_end + 2 + url_end + 1;
                        continue;
                    }
                }
            }
        }

        // 6. Bold **...**
        if rest.starts_with("**")
            && let Some(end) = rest[2..].find("**")
            && end > 0
        {
            out.push_str("<strong>");
            out.push_str(&render_inline_markdown_ssr(&rest[2..2 + end]));
            out.push_str("</strong>");
            i += end + 4;
            continue;
        }

        // 7. Highlight ==...==
        if rest.starts_with("==")
            && let Some(end) = rest[2..].find("==")
            && end > 0
        {
            out.push_str("<mark>");
            out.push_str(&render_inline_markdown_ssr(&rest[2..2 + end]));
            out.push_str("</mark>");
            i += end + 4;
            continue;
        }

        // 8. Strikethrough ~~...~~
        if rest.starts_with("~~")
            && let Some(end) = rest[2..].find("~~")
            && end > 0
        {
            out.push_str("<del>");
            out.push_str(&render_inline_markdown_ssr(&rest[2..2 + end]));
            out.push_str("</del>");
            i += end + 4;
            continue;
        }

        // 9. Italic *...*
        if rest.starts_with('*')
            && !rest.starts_with("**")
            && let Some(end) = rest[1..].find('*')
            && end > 0
            && !rest[1..1 + end].starts_with(' ')
        {
            out.push_str("<em>");
            out.push_str(&render_inline_markdown_ssr(&rest[1..1 + end]));
            out.push_str("</em>");
            i += end + 2;
            continue;
        }

        // 10. 保留行首缩进（空格 / Tab）与连续多个空格
        if rest.starts_with('\t') {
            out.push_str("&nbsp;&nbsp;&nbsp;&nbsp;");
            i += 1;
            continue;
        }
        if rest.starts_with(' ') {
            let run = rest.bytes().take_while(|&b| b == b' ').count();
            let is_leading = raw[..i].bytes().all(|b| b == b' ' || b == b'\t');
            if is_leading {
                for _ in 0..run {
                    out.push_str("&nbsp;");
                }
            } else if run >= 2 {
                for _ in 0..(run - 1) {
                    out.push_str("&nbsp;");
                }
                out.push(' ');
            } else {
                out.push(' ');
            }
            i += run;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
        i += ch.len_utf8();
    }
    out
}

pub(super) fn parse_ordered_list_item(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let dot_idx = trimmed.find(". ")?;
    if dot_idx == 0 || dot_idx > 4 {
        return None;
    }
    if trimmed[..dot_idx].chars().all(|c| c.is_ascii_digit()) {
        Some(&trimmed[dot_idx + 2..])
    } else {
        None
    }
}

pub(super) fn render_markdown_ssr(md: &str) -> String {
    let normalized = md.replace("\r\n", "\n");
    let owned_lines: Vec<String> = normalized
        .split('\n')
        .filter_map(|ln| {
            if ln.trim().is_empty() {
                return Some(ln.to_string());
            }
            let cleaned = strip_trailing_nbsp_html(&strip_qzone_hidden_placeholders(ln));
            if cleaned.trim().is_empty() {
                None
            } else {
                Some(cleaned)
            }
        })
        .collect();
    let lines: Vec<&str> = owned_lines.iter().map(|s| s.as_str()).collect();
    let mut out = String::with_capacity(normalized.len() + 256);
    let mut i = 0usize;
    let mut heading_idx = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let t = raw.trim();

        // A. Fenced code block ```
        if let Some(after_fence) = t.strip_prefix("```") {
            let lang = after_fence.trim();
            let mut buf = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                buf.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let badge = if !lang.is_empty() {
                format!(
                    r#"<div style="font-size:11px;color:var(--md-sys-color-primary);margin-bottom:4px;font-weight:600;">{}</div>"#,
                    escape_html(lang)
                )
            } else {
                String::new()
            };
            let lang_clean: String = lang
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '+')
                .collect();
            let cls_attr = if !lang_clean.is_empty() {
                format!(r#" class="language-{}""#, escape_html(&lang_clean))
            } else {
                String::new()
            };
            out.push_str(&format!(
                "<pre>{}<code{}>{}</code></pre>",
                badge,
                cls_attr,
                escape_html(&buf.join("\n"))
            ));
            continue;
        }

        // B. Markdown table
        if t.starts_with('|') && i + 1 < lines.len() && is_md_table_sep(lines[i + 1]) {
            let headers = parse_md_table_row(raw);
            i += 2;
            let mut body_rows = Vec::new();
            while i < lines.len() && lines[i].trim().starts_with('|') {
                body_rows.push(parse_md_table_row(lines[i]));
                i += 1;
            }
            let ths: String = headers
                .iter()
                .map(|h| format!("<th>{}</th>", render_inline_markdown_ssr(h)))
                .collect();
            let trs: String = body_rows
                .iter()
                .map(|r| {
                    let tds: String = r
                        .iter()
                        .map(|c| format!("<td>{}</td>", render_inline_markdown_ssr(c)))
                        .collect();
                    format!("<tr>{}</tr>", tds)
                })
                .collect();
            out.push_str(&format!(
                r#"<div class="md-table-wrap"><table class="md-table"><thead><tr>{}</tr></thead><tbody>{}</tbody></table></div>"#,
                ths, trs
            ));
            continue;
        }

        // C. Embedded HTML blocks
        if let Some(tag_kind) = is_block_html_start(t) {
            if tag_kind == "void" || tag_kind == "comment" {
                out.push_str(&sanitize_embed_html_ssr(raw));
                i += 1;
                continue;
            }
            let close_tag = format!("</{}>", tag_kind);
            let open_prefix = format!("<{}", tag_kind);
            let mut depth: isize = 0;
            let mut buf = Vec::new();
            while i < lines.len() {
                let ln = lines[i];
                let lower = ln.to_ascii_lowercase();
                depth += lower.matches(&open_prefix).count() as isize;
                depth -= lower.matches(&close_tag).count() as isize;
                buf.push(ln);
                i += 1;
                if depth <= 0 {
                    break;
                }
            }
            out.push_str(&sanitize_embed_html_ssr(&buf.join("\n")));
            continue;
        }

        if t.is_empty() {
            out.push_str(r#"<div style="height:8px;"></div>"#);
            i += 1;
            continue;
        }

        if t == "---" || t == "***" {
            out.push_str("<hr>");
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("###### ") {
            out.push_str(&format!(
                "<h6>{}</h6>",
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("##### ") {
            out.push_str(&format!(
                "<h5>{}</h5>",
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("#### ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h4 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h4>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("### ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h3 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h3>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("## ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h2 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h2>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = t.strip_prefix("# ") {
            let id = heading_idx;
            if !rest.trim().is_empty() {
                heading_idx += 1;
            }
            out.push_str(&format!(
                r#"<h1 id="sec-h-{}" style="scroll-margin-top:24px;">{}</h1>"#,
                id,
                render_inline_markdown_ssr(rest.trim())
            ));
            i += 1;
            continue;
        }

        if let Some(rest) = raw.strip_prefix("> ") {
            out.push_str(&format!(
                "<blockquote>{}</blockquote>",
                render_inline_markdown_ssr(rest)
            ));
            i += 1;
            continue;
        }

        if raw.starts_with("- ") || raw.starts_with("* ") {
            out.push_str(r#"<ul style="margin:6px 0;padding-left:22px;">"#);
            while i < lines.len() && (lines[i].starts_with("- ") || lines[i].starts_with("* ")) {
                out.push_str(&format!(
                    "<li>{}</li>",
                    render_inline_markdown_ssr(&lines[i][2..])
                ));
                i += 1;
            }
            out.push_str("</ul>");
            continue;
        }

        if parse_ordered_list_item(raw).is_some() {
            out.push_str(r#"<ol style="margin:6px 0;padding-left:22px;">"#);
            while i < lines.len() {
                if let Some(item_txt) = parse_ordered_list_item(lines[i]) {
                    out.push_str(&format!(
                        "<li>{}</li>",
                        render_inline_markdown_ssr(item_txt)
                    ));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("</ol>");
            continue;
        }

        let inline_html = render_inline_markdown_ssr(raw);
        if !inline_html.trim().is_empty() {
            out.push_str(&format!("<p>{}</p>", inline_html));
        }
        i += 1;
    }

    out
}

pub(super) fn strip_markdown_plain(md: &str, max_chars: usize) -> String {
    let mut in_fence = false;
    let mut plain = String::new();
    for raw_line in md.lines() {
        let t = raw_line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() || t == "---" || t == "***" || is_md_table_sep(t) {
            continue;
        }
        let mut cleaned = t
            .trim_start_matches('#')
            .trim_start_matches('>')
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim()
            .to_string();
        // Strip simple HTML tags
        while let Some(lt) = cleaned.find('<') {
            if let Some(gt) = cleaned[lt..].find('>') {
                cleaned.replace_range(lt..lt + gt + 1, " ");
            } else {
                break;
            }
        }
        // Convert [text](url) and remove ![alt](url)
        while let Some(start) = cleaned.find("![") {
            if let Some(end) = cleaned[start..].find(')') {
                cleaned.replace_range(start..start + end + 1, "");
            } else {
                break;
            }
        }
        while let Some(start) = cleaned.find('[') {
            if let Some(mid) = cleaned[start + 1..].find("](") {
                let after = &cleaned[start + 1 + mid + 2..];
                if let Some(end) = after.find(')') {
                    let txt = cleaned[start + 1..start + 1 + mid].to_string();
                    cleaned.replace_range(start..start + 1 + mid + 2 + end + 1, &txt);
                    continue;
                }
            }
            break;
        }
        let cleaned = cleaned
            .replace("&nbsp;", " ")
            .replace("&#160;", " ")
            .replace("&ensp;", " ")
            .replace("&emsp;", " ")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .replace("**", "")
            .replace("==", "")
            .replace("~~", "")
            .replace(['`', '*'], "");
        for word in cleaned.split_whitespace() {
            if !plain.is_empty() {
                plain.push(' ');
            }
            plain.push_str(word);
            if plain.chars().count() >= max_chars + 10 {
                break;
            }
        }
        if plain.chars().count() >= max_chars + 10 {
            break;
        }
    }
    if plain.chars().count() > max_chars {
        let mut truncated: String = plain.chars().take(max_chars).collect();
        truncated.push('…');
        truncated
    } else {
        plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::page::edit_diaries::render_edit_diaries_page;

    #[test]
    fn renders_h4_to_h6_and_includes_h4_in_toc() {
        let md = "# 一级\n#### 四级标题\n##### 五级\n###### 六级";
        let html = render_markdown_ssr(md);
        assert!(html.contains(r#"<h1 id="sec-h-0""#));
        assert!(html.contains(r#"<h4 id="sec-h-1" style="scroll-margin-top:24px;">四级标题</h4>"#));
        assert!(html.contains("<h5>五级</h5>"));
        assert!(html.contains("<h6>六级</h6>"));

        let toc = build_log_toc_aside(md);
        assert!(toc.contains(r#"class="tl-nav-item toc-lv-4" data-target="sec-h-1""#));
        assert!(toc.contains("四级标题"));
    }

    #[test]
    fn preserves_leading_and_consecutive_spaces() {
        let md = "    缩进内容   连续空格\t制表符";
        let html = render_markdown_ssr(md);
        assert!(html.contains("<p>&nbsp;&nbsp;&nbsp;&nbsp;缩进内容&nbsp;&nbsp; 连续空格&nbsp;&nbsp;&nbsp;&nbsp;制表符</p>"));
    }

    #[test]
    fn renders_bold_and_mark_highlights() {
        let md = "这是 **加粗高亮** 与 ** 带空格高亮 ** 和 ==荧光高亮==";
        let html = render_markdown_ssr(md);
        assert!(html.contains("<strong>加粗高亮</strong>"));
        assert!(html.contains("<strong>&nbsp;带空格高亮 </strong>"));
        assert!(html.contains("<mark>荧光高亮</mark>"));

        let plain = strip_markdown_plain(md, 100);
        assert!(!plain.contains("**"));
        assert!(!plain.contains("=="));
        assert!(plain.contains("荧光高亮"));
    }

    #[test]
    fn diary_editor_includes_h4_highlight_and_autosave_hooks() {
        let html = render_edit_diaries_page("Sanctuary", "", None);
        assert!(html.contains("data-prefix=\"#### \""));
        assert!(html.contains(r#"data-wrap="==""#));
        assert!(html.contains(r#"id="draftStatusLabel""#));
        assert!(html.contains(r#"id="discardDraftBtn""#));
        assert!(html.contains("sanctuary_diary_draft_v1:"));
        assert!(html.contains("beforeunload"));
    }
}

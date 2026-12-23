//! 轻量级 HTML / 内联 CSS / 内联 JS 响应压缩器
//! 目标：移除浏览器可见的注释、调试说明与多余缩进空行，降低源码可读性与泄露面。
//! 注意：此模块严格保持 JS/CSS 语法语义，避免破坏字符串、正则字面量与模板字符串。

/// 对 HTML 文档执行安全压缩：
/// - 移除 HTML 注释（保留条件注释 `<!--[if`）
/// - 在 `<pre>`/`<code>`/`<textarea>` 之外折叠标签间多余空白
/// - 压缩 `<style>` 内联样式（移除注释与多余空白）
/// - 净化 `<script>` 内联脚本（移除 `//`、`/* */` 注释与多余缩进空行）
pub fn minify_html(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len {
        // HTML 注释 <!-- ... -->
        if bytes[i] == b'<' && input[i..].starts_with("<!--") {
            let is_cond = input[i..].starts_with("<!--[if") || input[i..].starts_with("<!--<![");
            if let Some(end_rel) = input[i + 4..].find("-->") {
                if is_cond {
                    out.push_str(&input[i..i + 4 + end_rel + 3]);
                }
                i += 4 + end_rel + 3;
                continue;
            }
            // 未闭合注释，保留原样防止截断
            out.push_str(&input[i..]);
            break;
        }

        // 检查 <script>, <style>, <pre>, <code>, <textarea>
        if bytes[i] == b'<' {
            if let Some((tag_name, open_end)) = match_open_tag(input, i) {
                if tag_name.eq_ignore_ascii_case("script") {
                    out.push_str(&input[i..open_end]);
                    if let Some(close_start) = find_close_tag(input, open_end, "script") {
                        let body = &input[open_end..close_start];
                        let open_tag = &input[i..open_end];
                        // 仅处理无 src 或内联脚本，跳过 JSON/importmap 数据块
                        if should_minify_script(open_tag) && !body.trim().is_empty() {
                            out.push_str(&minify_js_safe(body));
                        } else {
                            out.push_str(body);
                        }
                        i = close_start;
                        continue;
                    }
                    i = open_end;
                    continue;
                }
                if tag_name.eq_ignore_ascii_case("style") {
                    out.push_str(&input[i..open_end]);
                    if let Some(close_start) = find_close_tag(input, open_end, "style") {
                        let body = &input[open_end..close_start];
                        out.push_str(&minify_css(body));
                        i = close_start;
                        continue;
                    }
                    i = open_end;
                    continue;
                }
                if tag_name.eq_ignore_ascii_case("pre")
                    || tag_name.eq_ignore_ascii_case("textarea")
                    || tag_name.eq_ignore_ascii_case("code")
                {
                    out.push_str(&input[i..open_end]);
                    if let Some(close_start) = find_close_tag(input, open_end, &tag_name) {
                        out.push_str(&input[open_end..close_start]);
                        i = close_start;
                        continue;
                    }
                    i = open_end;
                    continue;
                }
                let open_tag = &input[i..open_end];
                if !open_tag.ends_with("/>") && should_preserve_whitespace_tag(open_tag) {
                    out.push_str(open_tag);
                    if let Some(close_start) = find_matching_close_tag(input, open_end, &tag_name) {
                        out.push_str(&input[open_end..close_start]);
                        i = close_start;
                        continue;
                    }
                    i = open_end;
                    continue;
                }
            }
        }

        // 普通文本：折叠标签间的连续空白与换行
        if bytes[i].is_ascii_whitespace() {
            let ws_start = i;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let prev_is_gt = out.ends_with('>');
            let next_is_lt = i < len && bytes[i] == b'<';
            if prev_is_gt && next_is_lt {
                // 标签之间移除纯空白换行
                continue;
            }
            // 其他位置保留单个空格（保持内联文本间距）
            if input[ws_start..i].contains('\n') && (prev_is_gt || next_is_lt) {
                continue;
            }
            out.push(' ');
            continue;
        }

        // 按 UTF-8 字符推进
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn match_open_tag(input: &str, start: usize) -> Option<(String, usize)> {
    let s = &input[start + 1..];
    if s.starts_with('/') || s.starts_with('!') || s.starts_with('?') {
        return None;
    }
    let name_end = s
        .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
        .unwrap_or(s.len());
    if name_end == 0 {
        return None;
    }
    let tag_name = s[..name_end].to_string();
    let bytes = input.as_bytes();
    let mut j = start + 1 + name_end;
    let mut quote: Option<u8> = None;
    while j < bytes.len() {
        let b = bytes[j];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            // 排除自闭合标签
            if j > start && bytes[j - 1] == b'/' {
                return None;
            }
            return Some((tag_name, j + 1));
        }
        j += 1;
    }
    None
}

fn find_close_tag(input: &str, from: usize, tag_name: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let needle = format!("</{}", tag_name);
    let nbytes = needle.as_bytes();
    let nlen = nbytes.len();
    let mut i = from;
    while i + nlen <= bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i..i + nlen].eq_ignore_ascii_case(nbytes)
        {
            let after = bytes.get(i + nlen).copied().unwrap_or(0);
            if after == b'>' || after.is_ascii_whitespace() {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn should_minify_script(open_tag: &str) -> bool {
    let low = open_tag.to_ascii_lowercase();
    if low.contains("application/json")
        || low.contains("application/ld+json")
        || low.contains("importmap")
    {
        return false;
    }
    true
}

/// 压缩 CSS：去除 `/* ... */` 注释与多余空白（保护引号字符串）
pub fn minify_css(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut quote: Option<u8> = None;

    while i < len {
        let b = bytes[i];
        if let Some(q) = quote {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            if b == b'\\' && i + 1 < len {
                i += 1;
                let esc = input[i..].chars().next().unwrap();
                out.push(esc);
                i += esc.len_utf8();
                continue;
            }
            if b == q {
                quote = None;
            }
            i += ch.len_utf8();
            continue;
        }

        if b == b'"' || b == b'\'' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }

        // CSS 注释 /* ... */
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            if let Some(end_rel) = input[i + 2..].find("*/") {
                i += 2 + end_rel + 2;
                continue;
            }
            break;
        }

        if b.is_ascii_whitespace() {
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            let prev = out.bytes().last().unwrap_or(0);
            let next = bytes.get(i).copied().unwrap_or(0);
            let no_space_prev = matches!(prev, 0 | b'{' | b'}' | b';' | b':' | b',' | b'>');
            let no_space_next = matches!(next, 0 | b'{' | b'}' | b';' | b':');
            if !no_space_prev && !no_space_next {
                out.push(' ');
            }
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out.trim().to_string()
}

/// 安全净化内联 JavaScript：
/// - 移除单行 `//` 与多行 `/* */` 注释
/// - 保护 `'...'`、`\"...\"`、`` `...` `` 模板字符串与简单正则字面量
/// - 去除空行与每行首尾缩进（保留换行符以完全避免 ASI 分号插入问题）
pub fn minify_js_safe(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    // 简单词法状态
    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Code,
        SingleQuote,
        DoubleQuote,
        Regex,
        RegexClass,
    }

    let mut mode = Mode::Code;
    // 模板字符串嵌套栈：记录当前 `${ ... }` 的大括号深度
    let mut template_brace_stack: Vec<usize> = Vec::new();
    let mut in_template_text = false;
    let mut last_sig_byte: u8 = 0;
    let mut last_word = String::new();

    while i < len {
        let b = bytes[i];

        if in_template_text {
            if b == b'\\' && i + 1 < len {
                out.push('\\');
                i += 1;
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
                continue;
            }
            if b == b'`' {
                out.push('`');
                in_template_text = false;
                last_sig_byte = b'`';
                last_word.clear();
                i += 1;
                continue;
            }
            if b == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
                out.push_str("${");
                in_template_text = false;
                template_brace_stack.push(1);
                last_sig_byte = b'{';
                last_word.clear();
                i += 2;
                continue;
            }
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        match mode {
            Mode::SingleQuote => {
                if b == b'\\' && i + 1 < len {
                    out.push('\\');
                    i += 1;
                    let ch = input[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
                if b == b'\'' {
                    mode = Mode::Code;
                    last_sig_byte = b'\'';
                    last_word.clear();
                }
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            Mode::DoubleQuote => {
                if b == b'\\' && i + 1 < len {
                    out.push('\\');
                    i += 1;
                    let ch = input[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
                if b == b'"' {
                    mode = Mode::Code;
                    last_sig_byte = b'"';
                    last_word.clear();
                }
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            Mode::Regex => {
                if b == b'\\' && i + 1 < len {
                    out.push('\\');
                    i += 1;
                    let ch = input[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
                if b == b'[' {
                    mode = Mode::RegexClass;
                } else if b == b'/' {
                    mode = Mode::Code;
                    last_sig_byte = b'/';
                    last_word.clear();
                } else if b == b'\n' {
                    // 正则字面量不应该跨行，回退避免误判
                    return collapse_js_lines(input);
                }
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            Mode::RegexClass => {
                if b == b'\\' && i + 1 < len {
                    out.push('\\');
                    i += 1;
                    let ch = input[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
                if b == b']' {
                    mode = Mode::Regex;
                } else if b == b'\n' {
                    return collapse_js_lines(input);
                }
                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
            Mode::Code => {
                // 单行注释 //
                if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                    while i < len && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                // 多行注释 /* ... */
                if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    if let Some(end_rel) = input[i + 2..].find("*/") {
                        let comment = &input[i + 2..i + 2 + end_rel];
                        if comment.contains('\n') {
                            out.push('\n');
                        } else {
                            out.push(' ');
                        }
                        i += 2 + end_rel + 2;
                        continue;
                    }
                    break;
                }
                if b == b'\'' {
                    mode = Mode::SingleQuote;
                    out.push('\'');
                    i += 1;
                    continue;
                }
                if b == b'"' {
                    mode = Mode::DoubleQuote;
                    out.push('"');
                    i += 1;
                    continue;
                }
                if b == b'`' {
                    in_template_text = true;
                    out.push('`');
                    i += 1;
                    continue;
                }
                if b == b'/' {
                    let prev_starts_regex = matches!(
                        last_sig_byte,
                        0 | b'='
                            | b'('
                            | b'['
                            | b'{'
                            | b','
                            | b';'
                            | b':'
                            | b'?'
                            | b'!'
                            | b'&'
                            | b'|'
                            | b'~'
                            | b'^'
                            | b'+'
                            | b'-'
                            | b'*'
                            | b'%'
                            | b'<'
                            | b'>'
                            | b'\n'
                    ) || matches!(
                        last_word.as_str(),
                        "return" | "case" | "throw" | "typeof" | "void" | "delete" | "in" | "of" | "new"
                    );
                    if prev_starts_regex {
                        mode = Mode::Regex;
                        out.push('/');
                        i += 1;
                        continue;
                    }
                }
                if b == b'{' {
                    if let Some(top) = template_brace_stack.last_mut() {
                        *top += 1;
                    }
                } else if b == b'}' {
                    if let Some(top) = template_brace_stack.last_mut() {
                        *top -= 1;
                        if *top == 0 {
                            template_brace_stack.pop();
                            in_template_text = true;
                            out.push('}');
                            i += 1;
                            continue;
                        }
                    }
                }

                let ch = input[i..].chars().next().unwrap();
                out.push(ch);
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
                    if last_sig_byte.is_ascii_alphanumeric()
                        || last_sig_byte == b'_'
                        || last_sig_byte == b'$'
                    {
                        last_word.push(b as char);
                    } else {
                        last_word.clear();
                        last_word.push(b as char);
                    }
                    last_sig_byte = b;
                } else if !b.is_ascii_whitespace() {
                    last_sig_byte = b;
                    last_word.clear();
                } else if b == b'\n' {
                    // 保留换行用于后续空行清理
                }
                i += ch.len_utf8();
            }
        }
    }

    // 异常未闭合状态，安全回退为仅去除首尾缩进空行
    if mode != Mode::Code || in_template_text || !template_brace_stack.is_empty() {
        return collapse_js_lines(input);
    }

    collapse_js_lines(&out)
}

fn collapse_js_lines(input: &str) -> String {
    let mut res = String::with_capacity(input.len());
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !res.is_empty() {
            res.push('\n');
        }
        res.push_str(trimmed);
    }
    res
}

fn should_preserve_whitespace_tag(open_tag: &str) -> bool {
    let lower = open_tag.to_ascii_lowercase();
    lower.contains("white-space:pre")
        || lower.contains("white-space: pre")
        || lower.contains("qz-body-text")
        || lower.contains("x-quote-text")
        || lower.contains("qz-comment-text")
        || lower.contains("pre-wrap")
}

fn find_matching_close_tag(input: &str, start: usize, tag_name: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = start;
    let mut depth: usize = 1;
    while i < len {
        if bytes[i] == b'<' {
            // closing tag </tag ...>
            if i + 2 < len && bytes[i + 1] == b'/' {
                let s = &input[i + 2..];
                let end_rel = s
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(s.len());
                if s[..end_rel].eq_ignore_ascii_case(tag_name) {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                    if let Some(gt) = input[i..].find('>') {
                        i += gt + 1;
                        continue;
                    }
                }
            } else if let Some((inner_name, inner_end)) = match_open_tag(input, i) {
                let inner_open = &input[i..inner_end];
                if inner_name.eq_ignore_ascii_case(tag_name) && !inner_open.ends_with("/>") {
                    depth += 1;
                }
                i = inner_end;
                continue;
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minify_html_strips_comments_and_preserves_whitespace_blocks() {
        let html = r#"
            <div>
                <!-- normal comment -->
                <!--[if IE]><span>ie</span><![endif]-->
                <div class="qz-body-text">  line1
    line2  </div>
                <pre>  keep   spaces  </pre>
            </div>
        "#;
        let out = minify_html(html);
        assert!(!out.contains("normal comment"));
        assert!(out.contains("<!--[if IE]>"));
        assert!(out.contains("<div class=\"qz-body-text\">  line1\n    line2  </div>"));
        assert!(out.contains("<pre>  keep   spaces  </pre>"));
    }

    #[test]
    fn minify_css_removes_comments_and_keeps_strings() {
        let css = r#"
            /* header style */
            body {
                color: #fff;
                content: "/* not a comment */";
            }
        "#;
        let out = minify_css(css);
        assert!(!out.contains("header style"));
        assert!(out.contains("content:\"/* not a comment */\""));
        assert!(out.contains("body{color:#fff;"));
    }

    #[test]
    fn minify_js_safe_preserves_strings_templates_and_regex() {
        let js = r#"
            // single line comment
            const a = "keep // inside string";
            /* block
               comment */
            const re = /abc\/def/g;
            const tpl = `hello ${a}`;
        "#;
        let out = minify_js_safe(js);
        assert!(!out.contains("single line comment"));
        assert!(!out.contains("block"));
        assert!(out.contains("\"keep // inside string\""));
        assert!(out.contains("/abc\\/def/g"));
        assert!(out.contains("`hello ${a}`"));
    }
}


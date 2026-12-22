//! 轻量 HTML 格式化器：按标签层级缩进，保留属性、注释、doctype 以及
//! `script` / `style` / `pre` / `textarea` 的原始内容。

use crate::error::Result;

/// HTML 空元素（无需闭合标签）。
const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// 内容需要原样保留的标签，避免重排脚本、样式或预格式化文本。
const RAW_TEXT_TAGS: &[&str] = &["script", "style", "pre", "textarea"];

/// 行内元素：这些标签及其文本尽量保持在同一行。
const INLINE_TAGS: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "br", "button", "cite", "code", "data", "del", "dfn", "em",
    "i", "img", "input", "ins", "kbd", "label", "map", "mark", "meter", "noscript", "object",
    "output", "picture", "progress", "q", "ruby", "s", "samp", "select", "slot", "small", "span",
    "strong", "sub", "sup", "svg", "template", "time", "u", "var", "video", "audio", "wbr",
];

/// 是否为空元素。
fn is_void_tag(name: &str) -> bool {
    VOID_TAGS.contains(&name)
}

/// 是否为需要原样保留文本的标签。
fn is_raw_text_tag(name: &str) -> bool {
    RAW_TEXT_TAGS.contains(&name)
}

/// 是否为行内元素。
fn is_inline_tag(name: &str) -> bool {
    INLINE_TAGS.contains(&name)
}

/// 是否为块级元素（未知标签按块级处理，避免自定义元素内容挤在一行）。
fn is_block_tag(name: &str) -> bool {
    !is_inline_tag(name)
}

#[derive(Debug)]
enum Token {
    Comment(String),
    RawOther(String),
    StartTag {
        name: String,
        raw: String,
        self_closing: bool,
    },
    EndTag {
        name: String,
        raw: String,
    },
    Text(String),
    RawText(String),
}

#[derive(Debug)]
struct Element {
    name: String,
    open: String,
    self_closing: bool,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
    RawText(String),
    Comment(String),
    RawOther(String),
    StrayEndTag(String),
}

/// 从 `start`（指向 `<`）开始扫描到标签结束的 `>`，忽略引号内的 `>`。
fn find_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

/// 提取标签名（小写）；`start` 指向 `<` 或 `</` 之后。
fn parse_tag_name(input: &str, start: usize) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && !matches!(bytes[i], b'>' | b'/' | b'<')
    {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    Some((input[name_start..i].to_ascii_lowercase(), i))
}

/// 查找原始文本标签的结束标签起始位置（不区分大小写）。
fn find_closing_tag(input: &str, from: usize, name: &str) -> Option<usize> {
    let haystack = input[from..].to_ascii_lowercase();
    let needle = format!("</{name}");
    let bytes = input.as_bytes();
    let mut offset = 0;
    while let Some(pos) = haystack[offset..].find(&needle) {
        let abs = from + offset + pos;
        let after = abs + needle.len();
        if after >= bytes.len()
            || matches!(bytes[after], b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
        {
            return Some(abs);
        }
        offset += pos + 1;
    }
    None
}

/// 把输入切分为标签、注释、声明与文本块。
fn tokenize(input: &str) -> Vec<Token> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'<' {
            let rest = &input[i..];
            if let Some(inner) = rest.strip_prefix("<!--") {
                let end = inner.find("-->").map(|pos| i + 4 + pos + 3).unwrap_or(len);
                tokens.push(Token::Comment(input[i..end].trim().to_string()));
                i = end;
                continue;
            }
            if let Some(inner) = rest.strip_prefix("<![CDATA[") {
                let end = inner.find("]]>").map(|pos| i + 9 + pos + 3).unwrap_or(len);
                tokens.push(Token::RawOther(input[i..end].trim().to_string()));
                i = end;
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                let end = find_tag_end(input, i).map(|pos| pos + 1).unwrap_or(len);
                tokens.push(Token::RawOther(input[i..end].trim().to_string()));
                i = end;
                continue;
            }
            if rest.starts_with("</") {
                if let Some(tag_end) = find_tag_end(input, i) {
                    if let Some((name, _)) = parse_tag_name(input, i + 2) {
                        tokens.push(Token::EndTag {
                            name,
                            raw: input[i..=tag_end].trim().to_string(),
                        });
                        i = tag_end + 1;
                        continue;
                    }
                }
            } else if i + 1 < len && bytes[i + 1].is_ascii_alphabetic() {
                if let Some(tag_end) = find_tag_end(input, i) {
                    if let Some((name, name_end)) = parse_tag_name(input, i + 1) {
                        let before_close = input[i..tag_end].trim_end();
                        let self_closing = before_close.ends_with('/');
                        let raw = input[i..=tag_end].trim().to_string();
                        let _ = name_end;
                        tokens.push(Token::StartTag {
                            name: name.clone(),
                            raw,
                            self_closing,
                        });
                        i = tag_end + 1;
                        // script/style/pre/textarea 内部内容按原始文本处理，不解析标签。
                        if !self_closing && is_raw_text_tag(&name) {
                            let close = find_closing_tag(input, i, &name);
                            let raw_end = close.unwrap_or(len);
                            if raw_end > i {
                                tokens.push(Token::RawText(input[i..raw_end].to_string()));
                            }
                            i = raw_end;
                        }
                        continue;
                    }
                }
            }
            // 非标签的 `<` 按普通文本处理。
            let next = input[i + 1..]
                .find('<')
                .map(|pos| i + 1 + pos)
                .unwrap_or(len);
            tokens.push(Token::Text(input[i..next].to_string()));
            i = next;
            continue;
        }
        let next = input[i..].find('<').map(|pos| i + pos).unwrap_or(len);
        tokens.push(Token::Text(input[i..next].to_string()));
        i = next;
    }
    tokens
}

fn push_node(stack: &mut [Element], root: &mut Vec<Node>, node: Node) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else {
        root.push(node);
    }
}

/// 关闭栈顶指定标签（用于 `<li>`、`<p>` 等可省略结束标签的常见场景）。
fn close_top_if(stack: &mut Vec<Element>, root: &mut Vec<Node>, names: &[&str]) {
    if stack
        .last()
        .is_some_and(|element| names.contains(&element.name.as_str()))
    {
        if let Some(element) = stack.pop() {
            push_node(stack, root, Node::Element(element));
        }
    }
}

/// 把 token 列表解析成容错的简易 DOM 树。
fn parse_nodes(input: &str) -> Vec<Node> {
    let tokens = tokenize(input);
    let mut root = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    for token in tokens {
        match token {
            Token::Comment(text) => push_node(&mut stack, &mut root, Node::Comment(text)),
            Token::RawOther(text) => push_node(&mut stack, &mut root, Node::RawOther(text)),
            Token::Text(text) => push_node(&mut stack, &mut root, Node::Text(text)),
            Token::RawText(text) => push_node(&mut stack, &mut root, Node::RawText(text)),
            Token::StartTag {
                name,
                raw,
                self_closing,
            } => {
                // 常见省略闭合场景：新块级标签开始前结束未闭合的 <p> 等。
                if matches!(name.as_str(), "li") {
                    close_top_if(&mut stack, &mut root, &["li"]);
                } else if matches!(name.as_str(), "td" | "th") {
                    close_top_if(&mut stack, &mut root, &["td", "th"]);
                } else if name == "tr" {
                    close_top_if(&mut stack, &mut root, &["td", "th"]);
                    close_top_if(&mut stack, &mut root, &["tr"]);
                } else if matches!(name.as_str(), "dt" | "dd") {
                    close_top_if(&mut stack, &mut root, &["dt", "dd"]);
                } else if name == "option" {
                    close_top_if(&mut stack, &mut root, &["option"]);
                }
                if is_block_tag(&name) {
                    close_top_if(&mut stack, &mut root, &["p"]);
                }
                if is_void_tag(&name) || self_closing {
                    push_node(
                        &mut stack,
                        &mut root,
                        Node::Element(Element {
                            name,
                            open: raw,
                            self_closing: true,
                            children: Vec::new(),
                        }),
                    );
                } else {
                    stack.push(Element {
                        name,
                        open: raw,
                        self_closing: false,
                        children: Vec::new(),
                    });
                }
            }
            Token::EndTag { name, raw } => {
                if let Some(pos) = stack.iter().rposition(|element| element.name == name) {
                    // 关闭未匹配的内层标签，保证容错输出。
                    while stack.len() > pos + 1 {
                        if let Some(element) = stack.pop() {
                            push_node(&mut stack, &mut root, Node::Element(element));
                        }
                    }
                    if let Some(element) = stack.pop() {
                        push_node(&mut stack, &mut root, Node::Element(element));
                    }
                } else {
                    push_node(&mut stack, &mut root, Node::StrayEndTag(raw));
                }
            }
        }
    }
    // 未闭合标签按栈顺序收口。
    while let Some(element) = stack.pop() {
        push_node(&mut stack, &mut root, Node::Element(element));
    }
    root
}

/// 合并空白并去掉首尾空白，用于块内普通文本。
fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 节点是否应触发父元素的块级换行布局。
fn is_block_node(node: &Node) -> bool {
    match node {
        Node::Element(element) => is_block_tag(&element.name),
        Node::Comment(_) | Node::RawOther(_) | Node::StrayEndTag(_) => true,
        Node::Text(_) | Node::RawText(_) => false,
    }
}

/// 行内序列化：把行内元素、文本与空元素拼成一行，保留必要空格。
fn render_inline(nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            Node::Text(text) => {
                let collapsed = collapse_whitespace(text);
                if collapsed.is_empty() {
                    continue;
                }
                let needs_space =
                    text.starts_with(char::is_whitespace) && !out.is_empty() && !out.ends_with(' ');
                if needs_space {
                    out.push(' ');
                }
                out.push_str(&collapsed);
                if text.ends_with(char::is_whitespace) {
                    out.push(' ');
                }
            }
            Node::RawText(text) => out.push_str(text),
            Node::Comment(text) | Node::RawOther(text) => out.push_str(text),
            Node::StrayEndTag(raw) => out.push_str(raw),
            Node::Element(element) => {
                out.push_str(&element.open);
                if element.self_closing || is_void_tag(&element.name) {
                    continue;
                }
                out.push_str(&render_inline(&element.children));
                out.push_str("</");
                out.push_str(&element.name);
                out.push('>');
            }
        }
    }
    // 多个空白折叠为一个，但保留拼接后的可读空格。
    let mut normalized = String::with_capacity(out.len());
    let mut last_space = false;
    for ch in out.chars() {
        if ch.is_whitespace() {
            if !last_space && !normalized.is_empty() {
                normalized.push(' ');
                last_space = true;
            }
        } else {
            normalized.push(ch);
            last_space = false;
        }
    }
    normalized.trim().to_string()
}

/// 原始文本标签（script/style/pre/textarea）的内容按原样保留，仅去掉首尾空行。
fn raw_lines(raw: &str) -> Vec<&str> {
    let trimmed = raw.trim_matches(|ch| ch == '\n' || ch == '\r');
    if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.lines().collect()
    }
}

/// 渲染单个元素（自动选择单行行内或块级多行布局）。
fn render_element(element: &Element, indent: usize, out: &mut Vec<String>) {
    let pad = "  ".repeat(indent);
    if element.self_closing || is_void_tag(&element.name) {
        out.push(format!("{pad}{}", element.open));
        return;
    }
    if is_raw_text_tag(&element.name) {
        out.push(format!("{pad}{}", element.open));
        for child in &element.children {
            if let Node::RawText(raw) = child {
                for line in raw_lines(raw) {
                    // 原始内容不额外加缩进，避免改变脚本模板字符串或 pre 的空白语义。
                    out.push(line.to_string());
                }
            }
        }
        out.push(format!("{pad}</{}>", element.name));
        return;
    }
    let has_block_children = element.children.iter().any(is_block_node);
    if !has_block_children {
        let inline = render_inline(&element.children);
        if inline.is_empty() {
            out.push(format!("{pad}{}</{}>", element.open, element.name));
        } else {
            out.push(format!("{pad}{}{inline}</{}>", element.open, element.name));
        }
        return;
    }
    out.push(format!("{pad}{}", element.open));
    render_nodes(&element.children, indent + 1, out);
    out.push(format!("{pad}</{}>", element.name));
}

/// 按当前缩进渲染节点列表。
fn render_nodes(nodes: &[Node], indent: usize, out: &mut Vec<String>) {
    let pad = "  ".repeat(indent);
    for node in nodes {
        match node {
            Node::Element(element) => render_element(element, indent, out),
            Node::Text(text) => {
                let collapsed = collapse_whitespace(text);
                if !collapsed.is_empty() {
                    out.push(format!("{pad}{collapsed}"));
                }
            }
            Node::RawText(text) => {
                let collapsed = collapse_whitespace(text);
                if !collapsed.is_empty() {
                    out.push(format!("{pad}{collapsed}"));
                }
            }
            Node::Comment(text) | Node::RawOther(text) | Node::StrayEndTag(text) => {
                out.push(format!("{pad}{text}"));
            }
        }
    }
}

/// 格式化 HTML 文本：缩进标签层级、合并普通文本空白，并保留属性与原始文本块。
pub fn format_html(input: &str) -> Result<String> {
    let nodes = parse_nodes(input);
    let mut out = Vec::new();
    render_nodes(&nodes, 0, &mut out);
    Ok(out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_nested_elements_and_inline_content() {
        let html = "<!DOCTYPE html><html><head><title>Demo</title></head><body><div class=\"box\"><p>Hello <b>world</b>!</p><ul><li>One</li><li>Two</li></ul><img src=\"a.png\"/></div></body></html>";
        let formatted = format_html(html).unwrap();
        assert_eq!(
            formatted,
            "<!DOCTYPE html>\n<html>\n  <head>\n    <title>Demo</title>\n  </head>\n  <body>\n    <div class=\"box\">\n      <p>Hello <b>world</b>!</p>\n      <ul>\n        <li>One</li>\n        <li>Two</li>\n      </ul>\n      <img src=\"a.png\"/>\n    </div>\n  </body>\n</html>"
        );
    }

    #[test]
    fn preserves_raw_text_blocks_and_comments() {
        let html = "<div><!-- note --><script>\nconst x = \"<tag>\";\n</script><style>body { color: red; }</style><pre>  keep\n    spaces</pre></div>";
        let formatted = format_html(html).unwrap();
        assert!(formatted.contains("<!-- note -->"));
        assert!(formatted.contains("<script>\nconst x = \"<tag>\";\n"));
        assert!(formatted.contains("</script>"));
        assert!(formatted.contains("<style>\nbody { color: red; }\n"));
        assert!(formatted.contains("<pre>\n  keep\n    spaces\n"));
        // pre 内部缩进不得被改写。
        assert!(formatted.contains("\n  keep\n    spaces\n"));
    }

    #[test]
    fn handles_optional_closing_and_malformed_tags() {
        let html = "<ul><li>One<li>Two</ul><p>a<div>b</div>";
        let formatted = format_html(html).unwrap();
        assert!(formatted.contains("<li>One</li>"));
        assert!(formatted.contains("<li>Two</li>"));
        assert!(formatted.contains("<p>a</p>"));
        assert!(formatted.contains("<div>b</div>"));

        let stray = format_html("</div><span>x</span>").unwrap();
        assert!(stray.contains("</div>"));
        assert!(stray.contains("<span>x</span>"));

        // 文本中的 < 不应被误判为标签。
        let text = format_html("<p>1 < 2</p>").unwrap();
        assert_eq!(text, "<p>1 < 2</p>");
    }

    #[test]
    fn preserves_attributes_with_angle_brackets_inside_quotes() {
        let html = "<div data-x=\"a > b\" title='x < y'>text</div>";
        let formatted = format_html(html).unwrap();
        assert_eq!(formatted, "<div data-x=\"a > b\" title='x < y'>text</div>");
    }
}

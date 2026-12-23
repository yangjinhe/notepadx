//! 纯 Rust 文本工作台：行变换、正则查找替换、结构化文本格式化与编解码工具。

use std::collections::HashSet;

use base64::Engine as _;
use quick_xml::events::{BytesText, Event};
use quick_xml::{Reader, Writer};
use regex::{Regex, RegexBuilder};

use crate::error::{CoreError, Result};

/// 行排序选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortOptions {
    pub descending: bool,
    pub case_sensitive: bool,
    /// 排序后是否顺带去除相邻重复行。
    pub dedupe: bool,
}

impl Default for SortOptions {
    fn default() -> Self {
        Self {
            descending: false,
            case_sensitive: true,
            dedupe: false,
        }
    }
}

/// 查找/替换选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: true,
            whole_word: false,
            regex: false,
        }
    }
}

/// 单个匹配结果（字节偏移，可用于编辑器选区）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchRange {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub groups: Vec<Option<String>>,
}

/// 替换结果与替换次数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplaceOutcome {
    pub text: String,
    pub count: usize,
}

/// 拆分文本为行，同时保留是否存在末尾换行的信息。
fn split_lines_keep_trailing(text: &str) -> (Vec<&str>, bool) {
    if text.is_empty() {
        return (Vec::new(), false);
    }
    let trailing = text.ends_with('\n');
    let mut lines: Vec<&str> = text.split('\n').collect();
    if trailing {
        lines.pop();
    }
    (lines, trailing)
}

/// 按选项排序行，可保留原文本的末尾换行约定。
pub fn sort_lines(text: &str, options: &SortOptions) -> String {
    let (mut lines, trailing) = split_lines_keep_trailing(text);
    let key = |line: &str| {
        if options.case_sensitive {
            line.to_string()
        } else {
            line.to_lowercase()
        }
    };
    lines.sort_by(|a, b| {
        let ord = key(a).cmp(&key(b));
        if options.descending {
            ord.reverse()
        } else {
            ord
        }
    });
    if options.dedupe {
        let mut seen = HashSet::new();
        lines.retain(|line| seen.insert(key(line)));
    }
    let mut out = lines.join("\n");
    if trailing && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// 去重并保留首次出现的顺序。
pub fn dedupe_lines(text: &str, case_sensitive: bool) -> String {
    let (lines, trailing) = split_lines_keep_trailing(text);
    let mut seen = HashSet::new();
    let mut out_lines = Vec::with_capacity(lines.len());
    for line in lines {
        let k = if case_sensitive {
            line.to_string()
        } else {
            line.to_lowercase()
        };
        if seen.insert(k) {
            out_lines.push(line);
        }
    }
    let mut out = out_lines.join("\n");
    if trailing && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// 移除空行及仅包含空白字符的行。
pub fn remove_empty_lines(text: &str) -> String {
    let (lines, trailing) = split_lines_keep_trailing(text);
    let out_lines: Vec<&str> = lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let mut out = out_lines.join("\n");
    if trailing && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// 去除每行末尾的空格与制表符。
pub fn trim_trailing_whitespace(text: &str) -> String {
    let (lines, trailing) = split_lines_keep_trailing(text);
    let out_lines: Vec<String> = lines
        .into_iter()
        .map(|line| line.trim_end_matches([' ', '\t']).to_string())
        .collect();
    let mut out = out_lines.join("\n");
    if trailing && !out.is_empty() {
        out.push('\n');
    }
    out
}

/// 构造查找正则；字面量模式会转义，全词模式加词边界。
fn build_search_regex(pattern: &str, options: &SearchOptions) -> Result<Regex> {
    let mut expr = if options.regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };
    if options.whole_word {
        expr = format!(r"\b(?:{})\b", expr);
    }
    Ok(RegexBuilder::new(&expr)
        .case_insensitive(!options.case_sensitive)
        .build()?)
}

/// 查找全部匹配及其捕获组。
pub fn find_matches(text: &str, pattern: &str, options: &SearchOptions) -> Result<Vec<MatchRange>> {
    if pattern.is_empty() {
        return Ok(Vec::new());
    }
    let regex = build_search_regex(pattern, options)?;
    let mut matches = Vec::new();
    for caps in regex.captures_iter(text) {
        let Some(full) = caps.get(0) else {
            continue;
        };
        let groups = (1..caps.len())
            .map(|i| caps.get(i).map(|m| m.as_str().to_string()))
            .collect();
        matches.push(MatchRange {
            start: full.start(),
            end: full.end(),
            text: full.as_str().to_string(),
            groups,
        });
    }
    Ok(matches)
}

/// 全局查找替换；正则模式支持 `$1`/`$name` 捕获组展开。
pub fn replace_all(
    text: &str,
    pattern: &str,
    replacement: &str,
    options: &SearchOptions,
) -> Result<ReplaceOutcome> {
    if pattern.is_empty() {
        return Ok(ReplaceOutcome {
            text: text.to_string(),
            count: 0,
        });
    }
    let regex = build_search_regex(pattern, options)?;
    let count = regex.find_iter(text).count();
    if count == 0 {
        return Ok(ReplaceOutcome {
            text: text.to_string(),
            count: 0,
        });
    }
    if options.regex {
        let replaced = regex.replace_all(text, replacement).into_owned();
        return Ok(ReplaceOutcome {
            text: replaced,
            count,
        });
    }
    // 非正则模式下替换文本按字面量处理，避免 `$` 被误当作捕获组引用。
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in regex.find_iter(text) {
        out.push_str(&text[last..m.start()]);
        out.push_str(replacement);
        last = m.end();
    }
    out.push_str(&text[last..]);
    Ok(ReplaceOutcome { text: out, count })
}

/// 格式化或压缩 JSON；可选按 key 排序。
pub fn format_json(input: &str, pretty: bool, sort_keys: bool) -> Result<String> {
    let mut value: serde_json::Value = serde_json::from_str(input)?;
    if sort_keys {
        sort_json_value(&mut value);
    }
    let out = if pretty {
        serde_json::to_string_pretty(&value)?
    } else {
        serde_json::to_string(&value)?
    };
    Ok(out)
}

/// 校验 JSON 文本合法性；不修改输入内容。
pub fn validate_json(input: &str) -> Result<()> {
    let _: serde_json::Value = serde_json::from_str(input)?;
    Ok(())
}

/// 递归按键名排序 JSON 对象，数组元素保持原顺序。
fn sort_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> =
                std::mem::take(map).into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (_, v) in entries.iter_mut() {
                sort_json_value(v);
            }
            map.extend(entries);
        }
        serde_json::Value::Array(items) => {
            for item in items {
                sort_json_value(item);
            }
        }
        _ => {}
    }
}

/// 校验并格式化 YAML。
pub fn format_yaml(input: &str) -> Result<String> {
    let value: serde_yaml::Value =
        serde_yaml::from_str(input).map_err(|e| CoreError::Yaml(e.to_string()))?;
    serde_yaml::to_string(&value).map_err(|e| CoreError::Yaml(e.to_string()))
}

/// 校验并格式化 TOML。
pub fn format_toml(input: &str) -> Result<String> {
    let value: toml::Value = toml::from_str(input).map_err(|e| CoreError::Toml(e.to_string()))?;
    toml::to_string_pretty(&value).map_err(|e| CoreError::Toml(e.to_string()))
}

/// 校验并缩进格式化 XML；纯空白文本节点会被忽略。
pub fn format_xml(input: &str) -> Result<String> {
    let mut reader = Reader::from_str(input);
    let mut writer = Writer::new_with_indent(Vec::new(), b' ', 2);
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(e)) => writer
                .write_event(Event::Start(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::End(e)) => writer
                .write_event(Event::End(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::Empty(e)) => writer
                .write_event(Event::Empty(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::Text(e)) => {
                let text = e
                    .unescape()
                    .map_err(|err| CoreError::Xml(err.to_string()))?;
                if text.trim().is_empty() {
                    continue;
                }
                writer
                    .write_event(Event::Text(BytesText::from_escaped(text.as_ref())))
                    .map_err(|err| CoreError::Xml(err.to_string()))?
            }
            Ok(Event::CData(e)) => writer
                .write_event(Event::CData(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::Comment(e)) => writer
                .write_event(Event::Comment(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::Decl(e)) => writer
                .write_event(Event::Decl(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::PI(e)) => writer
                .write_event(Event::PI(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Ok(Event::DocType(e)) => writer
                .write_event(Event::DocType(e))
                .map_err(|err| CoreError::Xml(err.to_string()))?,
            Err(err) => return Err(CoreError::Xml(err.to_string())),
        }
    }
    let bytes = writer.into_inner();
    String::from_utf8(bytes).map_err(|err| CoreError::Xml(err.to_string()))
}

/// 宽容解析 CSV 并按统一换行规范重新输出，可校验行列结构。
pub fn format_csv(input: &str, delimiter: u8) -> Result<String> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(input.as_bytes());
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .delimiter(delimiter)
        .terminator(csv::Terminator::Any(b'\n'))
        .from_writer(Vec::new());
    for record in reader.records() {
        let record = record.map_err(|e| CoreError::Csv(e.to_string()))?;
        writer
            .write_record(&record)
            .map_err(|e| CoreError::Csv(e.to_string()))?;
    }
    let bytes = writer
        .into_inner()
        .map_err(|e| CoreError::Csv(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| CoreError::Csv(e.to_string()))
}

/// JSON 转 YAML。
pub fn json_to_yaml(input: &str) -> Result<String> {
    let value: serde_json::Value = serde_json::from_str(input)?;
    serde_yaml::to_string(&value).map_err(|e| CoreError::Yaml(e.to_string()))
}

/// YAML 转格式化 JSON。
pub fn yaml_to_json(input: &str) -> Result<String> {
    let value: serde_yaml::Value =
        serde_yaml::from_str(input).map_err(|e| CoreError::Yaml(e.to_string()))?;
    let json = serde_json::to_value(&value).map_err(|e| CoreError::Yaml(e.to_string()))?;
    Ok(serde_json::to_string_pretty(&json)?)
}

/// JSON 对象转 TOML。
pub fn json_to_toml(input: &str) -> Result<String> {
    let value: serde_json::Value = serde_json::from_str(input)?;
    if !value.is_object() {
        return Err(CoreError::Toml(
            "只有顶层为对象的 JSON 才能转换为 TOML".into(),
        ));
    }
    toml::to_string_pretty(&value).map_err(|e| CoreError::Toml(e.to_string()))
}

/// TOML 转格式化 JSON。
pub fn toml_to_json(input: &str) -> Result<String> {
    let value: toml::Value = toml::from_str(input).map_err(|e| CoreError::Toml(e.to_string()))?;
    let json = serde_json::to_value(&value).map_err(|e| CoreError::Toml(e.to_string()))?;
    Ok(serde_json::to_string_pretty(&json)?)
}

/// 按指定进制解析并转换为目标进制字符串（2..=36）。
///
/// 支持可选正负号、下划线分隔，以及与源进制匹配的 `0x`/`0b`/`0o` 前缀；
/// 十六进制输出为大写。
pub fn convert_radix(input: &str, from: u32, to: u32) -> Result<String> {
    if !(2..=36).contains(&from) || !(2..=36).contains(&to) {
        return Err(CoreError::InvalidInput("进制需在 2 到 36 之间".into()));
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput("请输入需要转换的数字".into()));
    }
    let (negative, body) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed).trim()),
    };
    let lower = body.to_ascii_lowercase();
    let body = match from {
        16 => lower.strip_prefix("0x").unwrap_or(&lower),
        2 => lower.strip_prefix("0b").unwrap_or(&lower),
        8 => lower.strip_prefix("0o").unwrap_or(&lower),
        _ => &lower,
    };
    let cleaned: String = body.chars().filter(|c| *c != '_').collect();
    if cleaned.is_empty() {
        return Err(CoreError::InvalidInput("请输入需要转换的数字".into()));
    }
    let value = i128::from_str_radix(&cleaned, from)
        .map_err(|_| CoreError::InvalidInput(format!("不是合法的 {from} 进制数字: {trimmed}")))?;
    let value = if negative { -value } else { value };
    Ok(format_radix(value, to))
}

/// 把有符号整数转换为目标进制表示。
fn format_radix(value: i128, radix: u32) -> String {
    if value == 0 {
        return "0".into();
    }
    let digits = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let negative = value < 0;
    let mut n = value.unsigned_abs();
    let radix = u128::from(radix);
    let mut out = Vec::new();
    while n > 0 {
        out.push(digits[(n % radix) as usize] as char);
        n /= radix;
    }
    if negative {
        out.push('-');
    }
    out.iter().rev().collect()
}

/// Base64 编码（标准字母表）。
pub fn base64_encode(input: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(input.as_bytes())
}

/// Base64 解码为 UTF-8 文本，同时兼容无填充与 URL-safe 输入。
pub fn base64_decode(input: &str) -> Result<String> {
    let trimmed = input.trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(trimmed))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(trimmed))
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed))
        .map_err(|e| CoreError::InvalidInput(format!("Base64 解码失败: {e}")))?;
    String::from_utf8(bytes).map_err(|e| CoreError::InvalidInput(format!("解码结果非 UTF-8: {e}")))
}

/// URL 百分号编码。
pub fn url_encode(input: &str) -> String {
    urlencoding::encode(input).into_owned()
}

/// URL 百分号解码。
pub fn url_decode(input: &str) -> Result<String> {
    urlencoding::decode(input)
        .map(|s| s.into_owned())
        .map_err(|e| CoreError::InvalidInput(format!("URL 解码失败: {e}")))
}

/// 十六进制编码（UTF-8 字节）。
pub fn hex_encode(input: &str) -> String {
    hex::encode(input.as_bytes())
}

/// 十六进制解码为 UTF-8 文本。
pub fn hex_decode(input: &str) -> Result<String> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes =
        hex::decode(&cleaned).map_err(|e| CoreError::InvalidInput(format!("Hex 解码失败: {e}")))?;
    String::from_utf8(bytes).map_err(|e| CoreError::InvalidInput(format!("解码结果非 UTF-8: {e}")))
}

/// 解码 JWT 的 payload 并尽量以格式化 JSON 返回。
pub fn decode_jwt(token: &str) -> Result<String> {
    let mut parts = token.trim().split('.');
    let _header = parts
        .next()
        .ok_or_else(|| CoreError::InvalidInput("JWT 缺少 header 段".into()))?;
    let payload = parts
        .next()
        .ok_or_else(|| CoreError::InvalidInput("JWT 缺少 payload 段".into()))?;
    if parts.next().is_none() {
        return Err(CoreError::InvalidInput("JWT 缺少 signature 段".into()));
    }
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let bytes = engine
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .map_err(|e| CoreError::InvalidInput(format!("JWT payload Base64 解码失败: {e}")))?;
    let text = String::from_utf8(bytes)
        .map_err(|e| CoreError::InvalidInput(format!("JWT payload 非 UTF-8: {e}")))?;
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(value) => Ok(serde_json::to_string_pretty(&value)?),
        Err(_) => Ok(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_dedupe_and_line_ops() {
        let text = "b\nA\na\nb\n\n";
        let sorted = sort_lines(
            text,
            &SortOptions {
                descending: false,
                case_sensitive: false,
                dedupe: true,
            },
        );
        assert_eq!(sorted, "\nA\nb\n");
        assert_eq!(dedupe_lines("x\ny\nx\n", true), "x\ny\n");
        assert_eq!(remove_empty_lines("a\n\n  \nb\n"), "a\nb\n");
        assert_eq!(trim_trailing_whitespace("a  \nb\t\n"), "a\nb\n");
    }

    #[test]
    fn regex_search_and_replace() {
        let opts = SearchOptions {
            case_sensitive: false,
            whole_word: true,
            regex: true,
        };
        let matches = find_matches("Cat category cat", r"cat", &opts).unwrap();
        assert_eq!(matches.len(), 2);
        let outcome = replace_all("foo 123 bar 456", r"(\d+)", "[$1]", &opts).unwrap();
        assert_eq!(outcome.text, "foo [123] bar [456]");
        assert_eq!(outcome.count, 2);

        let literal_opts = SearchOptions::default();
        let outcome = replace_all("a.b a.b", "a.b", "$1", &literal_opts).unwrap();
        assert_eq!(outcome.text, "$1 $1");
        assert_eq!(outcome.count, 2);
    }

    #[test]
    fn format_structured_texts() {
        assert!(validate_json(r#"{"a": [1, 2]}"#).is_ok());
        assert!(validate_json("not json").is_err());
        let json = format_json(r#"{"b":1,"a":[2,3]}"#, true, true).unwrap();
        assert!(json.find("\"a\"").unwrap() < json.find("\"b\"").unwrap());
        assert!(format_json("not json", true, false).is_err());

        let yaml = format_yaml("b: 1\na:\n  - 2\n").unwrap();
        assert!(yaml.contains("a:"));
        let back = yaml_to_json(&yaml).unwrap();
        assert!(back.contains("\"b\""));
        let toml_text = format_toml("b = 1\na = \"x\"\n").unwrap();
        assert!(toml_text.contains("b = 1"));
        let from_json = json_to_toml(r#"{"a":"x","b":1}"#).unwrap();
        assert!(from_json.contains("a = \"x\""));
        assert!(toml_to_json(&from_json).unwrap().contains("\"b\": 1"));

        let xml = format_xml("<root><item a=\"1\">hi</item><empty/></root>").unwrap();
        assert!(xml.contains("<root>"));
        assert!(xml.contains("<item a=\"1\">hi</item>"));
        assert!(format_xml("<root><bad></root>").is_err());

        let csv = format_csv("a,b\n1,2\n", b',').unwrap();
        assert_eq!(csv, "a,b\n1,2\n");
    }

    #[test]
    fn jwt_decode_and_base64() {
        // {"alg":"HS256"}.{"sub":"123","name":"张三"}.sig
        let header = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#);
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(r#"{"sub":"123","name":"张三"}"#);
        let token = format!("{header}.{payload}.c2ln");
        let decoded = decode_jwt(&token).unwrap();
        assert!(decoded.contains("\"sub\": \"123\""));
        assert!(decoded.contains("张三"));
        assert!(decode_jwt("bad").is_err());
    }
}

#[cfg(test)]
mod radix_tests {
    use super::*;

    #[test]
    fn converts_between_common_radices() {
        assert_eq!(convert_radix("255", 10, 16).unwrap(), "FF");
        assert_eq!(convert_radix("0xFF", 16, 10).unwrap(), "255");
        assert_eq!(convert_radix("1010", 2, 10).unwrap(), "10");
        assert_eq!(convert_radix("10", 10, 2).unwrap(), "1010");
        assert_eq!(convert_radix("755", 8, 10).unwrap(), "493");
        assert_eq!(convert_radix("-42", 10, 16).unwrap(), "-2A");
        assert_eq!(convert_radix("1_000", 10, 16).unwrap(), "3E8");
        assert!(convert_radix("xyz", 10, 16).is_err());
        assert!(convert_radix("", 10, 16).is_err());
    }
}

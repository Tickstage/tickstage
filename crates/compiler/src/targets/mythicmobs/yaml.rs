//! Deliberately small YAML dialect for MM configuration. No implicit typing,
//! YAML tags, aliases or object construction. Keep source lines even on lists
//! whose dash is at the same indentation as the parent key.
use crate::{CompileError, Result};
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub(crate) struct Node {
    pub file: String,
    pub line: usize,
    pub raw: String,
    pub key: String,
    pub value: String,
    pub children: Vec<Node>,
}
impl Node {
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.children
            .iter()
            .find(|c| c.key.eq_ignore_ascii_case(key))
    }
    pub fn list(&self, key: &str) -> &[Node] {
        self.get(key).map_or(&[], |n| n.children.as_slice())
    }
    pub fn text(&self, key: &str) -> &str {
        self.get(key).map_or("", |c| &c.value)
    }
    pub fn issue(&self, code: &str) -> Value {
        json!({"file":self.file,"line":self.line,"raw":self.raw,"code":code})
    }
    pub fn invalid(&self, msg: &str) -> CompileError {
        CompileError::new(
            "invalid_mm_yaml",
            format!("{}:{}: {msg}", self.file, self.line),
        )
        .source(&self.file, "")
        .details(self.issue("invalid_mm_yaml"))
    }
}

fn uncomment(input: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    let mut space = true;
    for (i, c) in input.char_indices() {
        if escaped {
            escaped = false;
        } else if quote == Some('"') && c == '\\' {
            escaped = true;
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && space {
            if c == '#' {
                return input[..i].trim_end();
            }
            if matches!(c, '"' | '\'') {
                quote = Some(c);
            }
        }
        space = c.is_whitespace();
    }
    input.trim_end()
}
fn scalar(n: &Node, s: &str) -> Result<String> {
    if s.starts_with('"') {
        return serde_json::from_str(s).map_err(|_| n.invalid("invalid double quoted scalar"));
    }
    if let Some(t) = s.strip_prefix('\'') {
        let t = t
            .strip_suffix('\'')
            .ok_or_else(|| n.invalid("unterminated single quote"))?;
        if t.replace("''", "").contains('\'') {
            return Err(n.invalid("unescaped single quote"));
        }
        return Ok(t.replace("''", "'"));
    }
    if s.starts_with(['&', '*', '!', '|', '>', '[', '{', '%']) && !matches!(s, "[]" | "{}") {
        return Err(n.invalid(
            "expected scalar, flow collections, tags and aliases are outside the YAML subset",
        ));
    }
    Ok(s.to_owned())
}

struct Line {
    indent: usize,
    list: bool,
    node: Node,
}

fn block(
    lines: &mut std::iter::Peekable<impl Iterator<Item = Line>>,
    depth: usize,
) -> Result<Vec<Node>> {
    let Some(first) = lines.peek() else {
        return Ok(vec![]);
    };
    if depth > 24 {
        return Err(first.node.invalid("excessive indentation depth"));
    }
    let (indent, list) = (first.indent, first.list);
    let mut nodes = vec![];
    let mut seen = BTreeSet::new();
    while let Some(line) = lines.peek() {
        if line.indent < indent || (list && line.indent == indent && !line.list) {
            break;
        }
        if line.indent != indent || line.list != list {
            return Err(line
                .node
                .invalid("inconsistent indentation or mixed mapping and list"));
        }
        let mut node = lines.next().unwrap().node;
        if !list && !seen.insert(node.key.to_ascii_lowercase()) {
            return Err(node.invalid("duplicate key"));
        }
        if !list
            && uncomment(&node.raw).ends_with(':')
            && node.value.is_empty()
            && lines
                .peek()
                .is_some_and(|l| l.indent > indent || (l.indent == indent && l.list))
        {
            node.children = block(lines, depth + 1)?;
        }
        nodes.push(node);
    }
    Ok(nodes)
}
pub(crate) fn parse(file: &str, src: &str) -> Result<Vec<Node>> {
    let mut lines = vec![];
    for (i, raw) in src.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = uncomment(raw);
        if line.is_empty() || (line == "---" && lines.is_empty()) {
            continue;
        }
        let mut node = Node {
            file: file.into(),
            line: i + 1,
            raw: raw.into(),
            ..Default::default()
        };
        let text = line.trim_start_matches(' ');
        if text.starts_with('\t') {
            return Err(node.invalid("tab indentation"));
        }
        let list = text.starts_with("- ");
        let value = if list {
            text[2..].trim()
        } else {
            let Some((key, s)) = text.split_once(':') else {
                return Err(node.invalid("expected key: value"));
            };
            node.key = scalar(&node, key.trim())?;
            if node.key.is_empty()
                || node.key == "<<"
                || !s.is_empty() && !s.starts_with(char::is_whitespace)
            {
                return Err(node.invalid("invalid mapping key or delimiter"));
            }
            s.trim()
        };
        node.value = scalar(&node, value)?;
        let indent = line.len() - text.len();
        if lines.is_empty() && (list || indent != 0) {
            return Err(node.invalid("expected top level mapping"));
        }
        lines.push(Line { indent, list, node });
    }
    block(&mut lines.into_iter().peekable(), 0)
}

// JSON strings are a YAML double-quoted scalar subset. Always quote strings,
// including numeric-looking names, embedded '#' and MiniMessage markup.
pub(crate) fn encode(doc: &Value) -> String {
    fn emit(doc: &Value, depth: usize, out: &mut String) {
        let indent = "  ".repeat(depth);
        if let Some(map) = doc.as_object() {
            for (key, v) in map {
                if v.is_null()
                    || v.as_array().is_some_and(Vec::is_empty)
                    || v.as_object().is_some_and(|m| m.is_empty())
                {
                    continue;
                }
                out.push_str(&format!("{indent}{key}:"));
                if v.is_object() || v.is_array() {
                    out.push('\n');
                    emit(v, depth + 1, out);
                } else {
                    out.push_str(&format!(" {v}\n"));
                }
            }
        } else if let Some(items) = doc.as_array() {
            for item in items {
                out.push_str(&format!("{indent}- {item}\n"));
            }
        }
    }
    let mut out = String::new();
    emit(doc, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indentation_quotes_and_locations() {
        let nodes = parse(
            "mob.yml",
            "Boss:\n  Skills: # actions\n  - 'a # b''s' # after\n  Health: 30\n",
        )
        .unwrap();
        assert_eq!(nodes[0].list("skills")[0].value, "a # b's");
        assert_eq!(nodes[0].list("skills")[0].line, 3);
        assert_eq!(nodes[0].text("health"), "30");
        let doc = json!({"Boss":{"Display":"a\n# \"b\"","Skills":["a: b"]}});
        let parsed = parse("x", &encode(&doc)).unwrap();
        assert_eq!(parsed[0].text("Display"), "a\n# \"b\"");
        for bad in [
            "A:\n  B: 1\n  b: 2",
            "A:\n\tB: 1",
            "A: 'x",
            "A: *x",
            "A:\n  B: 1\n    C: 1",
        ] {
            assert!(parse("x", bad).is_err(), "{bad}");
        }
    }
}

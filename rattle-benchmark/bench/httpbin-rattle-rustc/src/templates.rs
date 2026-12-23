//! The part of Jinja that httpbin's templates use: values, `url_for`, `if` and `include`.

use crate::app;
use crate::text::{escape_html, partition};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

enum Node {
    Text(String),
    /// A value by its name, such as `title` or `specs[0]['url']`.
    Value(String),
    /// A link to a view, with the values of its rule or its query.
    Link { endpoint: String, values: Vec<(String, String)> },
    If { condition: String, nodes: Vec<Node> },
    Include(Vec<Node>),
}

pub struct Template {
    nodes: Vec<Node>,
    escapes: bool,
}

/// What a template can refer to.
pub struct Context<'a> {
    pub values: &'a [(&'a str, &'a str)],
    pub flags: &'a [&'a str],
}

impl Template {
    pub fn load(folder: &Path, name: &str) -> io::Result<Template> {
        let mut loader = Loader { folder: folder.to_path_buf() };
        Ok(Template { nodes: loader.load(name)?, escapes: !name.ends_with(".txt") })
    }

    pub fn render(&self, context: &Context) -> String {
        let mut out = String::with_capacity(16384);
        self.render_nodes(&self.nodes, context, &mut out);
        out
    }

    fn render_nodes(&self, nodes: &[Node], context: &Context, out: &mut String) {
        let mut push = |text: &str, out: &mut String| {
            if self.escapes {
                out.push_str(&escape_html(text));
            } else {
                out.push_str(text);
            }
        };
        for node in nodes {
            match node {
                Node::Text(text) => out.push_str(text),
                Node::Value(name) => {
                    // An unknown name shows as nothing.
                    if let Some((_, value)) = context.values.iter().find(|(known, _)| known == name) {
                        push(value, out);
                    }
                }
                Node::Link { endpoint, values } => {
                    push(&app::url_for(endpoint, values).unwrap_or_default(), out);
                }
                Node::If { condition, nodes } => {
                    if context.flags.contains(&condition.as_str()) {
                        self.render_nodes(nodes, context, out);
                    }
                }
                Node::Include(nodes) => self.render_nodes(nodes, context, out),
            }
        }
    }
}

struct Loader {
    folder: PathBuf,
}

fn malformed(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("template: unexpected {}", what))
}

impl Loader {
    fn load(&mut self, name: &str) -> io::Result<Vec<Node>> {
        let source = fs::read_to_string(self.folder.join(name))?;
        // Jinja drops the line break at the end of a file.
        let mut rest = source.strip_suffix('\n').unwrap_or(&source);
        let nodes = self.parse(&mut rest)?;
        if rest.is_empty() { Ok(nodes) } else { Err(malformed("endif")) }
    }

    /// Parses up to the end, or to the `endif` of the block that this is in.
    fn parse(&mut self, rest: &mut &str) -> io::Result<Vec<Node>> {
        let mut nodes = Vec::new();
        loop {
            let tag = ["{{", "{%", "{#"].into_iter().filter_map(|open| rest.find(open)).min();
            let Some(start) = tag else {
                nodes.push(Node::Text(rest.to_string()));
                *rest = "";
                return Ok(nodes);
            };
            nodes.push(Node::Text(rest[..start].to_string()));
            let (open, after) = rest[start..].split_at(2);
            let close = match open {
                "{{" => "}}",
                "{%" => "%}",
                _ => "#}",
            };
            let (inner, after) = after.split_once(close).ok_or_else(|| malformed("end"))?;
            *rest = after;
            let inner = inner.trim();
            if open == "{{" {
                nodes.push(parse_value(inner));
            } else if open == "{%" {
                let (word, _, argument) = partition(inner, ' ');
                match word {
                    "endif" => return Ok(nodes),
                    "if" => nodes.push(Node::If {
                        condition: argument.trim().to_string(),
                        nodes: self.parse(rest)?,
                    }),
                    "include" => {
                        let name = argument.trim().trim_matches('\'').to_string();
                        nodes.push(Node::Include(self.load(&name)?));
                    }
                    _ => return Err(malformed(word)),
                }
            }
        }
    }
}

fn parse_value(source: &str) -> Node {
    let Some(arguments) = source.strip_prefix("url_for(") else {
        return Node::Value(source.to_string());
    };
    let mut words = words(arguments).into_iter();
    let endpoint = words.next().unwrap_or_default();
    let mut values = Vec::new();
    while let (Some(key), Some(value)) = (words.next(), words.next()) {
        values.push((key, value));
    }
    Node::Link { endpoint, values }
}

/// The names, numbers and strings of a call. What is between them doesn't matter, since keys and
/// values take turns.
fn words(source: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if first == '\'' {
            let (word, _, after) = partition(&rest[1..], '\'');
            words.push(word.to_string());
            rest = after;
        } else if is_word(first) {
            let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
            words.push(rest[..end].to_string());
            rest = &rest[end..];
        } else {
            rest = &rest[first.len_utf8()..];
        }
    }
    words
}

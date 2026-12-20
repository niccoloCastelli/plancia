//! Help for someone editing YAML: what is wrong with a text, and which
//! words fit at a place of it.
//!
//! The text is checked as YAML, and against a [`Schema`] when there is
//! one. The schema part does not parse: a text being typed is seldom
//! valid, so the place of each line in the object is worked out from
//! its indentation alone ([`outline`]), the way a person reads it.

use serde::de::IgnoredAny;

use crate::schema::{Node, Schema, Step, Type, summary};

/// Something wrong with a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The line, from 0.
    pub line: usize,
    /// The text cannot be read as YAML. Otherwise it can, and something
    /// in it does not fit the schema.
    pub error: bool,
    pub message: String,
}

/// A word that fits at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    /// The type of the field, or nothing for a value.
    pub detail: String,
    /// What the field means.
    pub doc: String,
    /// What taking it writes.
    pub insert: String,
}

/// The words that fit at a place.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Suggestions {
    /// The byte of the line where the word being typed starts.
    pub from: usize,
    pub items: Vec<Suggestion>,
    /// These are the values of a field: the whole choice, worth showing
    /// before a letter is typed.
    pub values: bool,
}

/// What a line of YAML says, as far as its own text tells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Where in the object the line stands: the path to the mapping or
    /// the list it is written in.
    pub parent: Vec<Step>,
    /// The key the line sets, if it sets one.
    pub key: Option<String>,
    /// The column of the key, or of the value of a line without one.
    pub column: usize,
    /// The column of the first `-` of the line, if it starts an item.
    pub dash: Option<usize>,
    /// What follows the colon (or the dash), comment and all.
    pub value: String,
    /// Which entry of its list each `Step::Item` of `parent` is, in order.
    pub items: Vec<usize>,
}

#[derive(Debug, Clone)]
struct Frame {
    column: usize,
    step: Step,
    /// For an item: which entry of its list it is.
    index: usize,
}

/// Reads YAML line by line and keeps the place of the line in hand.
#[derive(Debug, Clone, Default)]
struct Walker {
    stack: Vec<Frame>,
    /// Inside a block scalar: lines indented deeper than this are text.
    block: Option<usize>,
    /// Inside a flow collection or a quoted scalar that goes on over
    /// several lines.
    flow: i32,
    quote: Option<char>,
}

fn leading(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Where the key of a line ends: the byte of its colon. A colon counts
/// when a space or the end of the line follows and it is not quoted.
fn key_end(rest: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for (at, c) in rest.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') if at == 0 => quote = Some(c),
            (None, ':') => {
                let after = rest[at + 1..].chars().next();
                if after.is_none() || after == Some(' ') {
                    return Some(at);
                }
            }
            (None, '#') if previous == ' ' => return None,
            _ => {}
        }
        previous = c;
    }
    None
}

fn unquote(text: &str) -> &str {
    let text = text.trim();
    for quote in ['"', '\''] {
        if text.len() >= 2 && text.starts_with(quote) && text.ends_with(quote) {
            return &text[1..text.len() - 1];
        }
    }
    text
}

/// A value without the comment that may follow it.
fn without_comment(value: &str) -> &str {
    let value = value.trim();
    if value.starts_with(['"', '\'']) {
        // The closing quote ends the value.
        let quote = value.chars().next().unwrap_or('"');
        return match value[1..].find(quote) {
            Some(end) => &value[..end + 2],
            None => value,
        };
    }
    match value.find(" #") {
        Some(at) => value[..at].trim_end(),
        None if value.starts_with('#') => "",
        None => value,
    }
}

fn opens_block(value: &str) -> bool {
    let value = without_comment(value);
    let mut chars = value.chars();
    matches!(chars.next(), Some('|' | '>')) && chars.all(|c| matches!(c, '+' | '-') || c.is_ascii_digit())
}

impl Walker {
    fn path(&self) -> Vec<Step> {
        self.stack.iter().map(|frame| frame.step.clone()).collect()
    }

    /// A list item starts at `column`: what was deeper is over, and so
    /// is the item before it. The key at the same column stays: a list
    /// may be written flush with its key.
    fn item(&mut self, column: usize) {
        let mut index = 0;
        while self
            .stack
            .last()
            .is_some_and(|top| top.column > column || (top.column == column && top.step == Step::Item))
        {
            // The item before this one, at the same place: this is the next.
            if let Some(Frame { column: at, step: Step::Item, index: before }) = self.stack.pop()
                && at == column
            {
                index = before + 1;
            }
        }
        self.stack.push(Frame { column, step: Step::Item, index });
    }

    fn items(&self) -> Vec<usize> {
        self.stack.iter().filter(|frame| frame.step == Step::Item).map(|frame| frame.index).collect()
    }

    /// A key starts at `column`: what was at that depth or deeper is over.
    fn key(&mut self, column: usize) {
        while self.stack.last().is_some_and(|top| top.column >= column) {
            self.stack.pop();
        }
    }

    /// Whether a line is text of a scalar that started on a line before.
    fn inside_scalar(&mut self, line: &str) -> bool {
        if let Some(depth) = self.block {
            if line.trim().is_empty() || leading(line) > depth {
                return true;
            }
            self.block = None;
        }
        if self.flow > 0 || self.quote.is_some() {
            self.scan(line);
            return true;
        }
        false
    }

    /// Follow the brackets and quotes of a value to know whether it goes
    /// on over the next line.
    fn scan(&mut self, value: &str) {
        let mut previous = ' ';
        for c in value.chars() {
            match (self.quote, c) {
                (Some('"'), '"') if previous != '\\' => self.quote = None,
                (Some('\''), '\'') => self.quote = None,
                (Some(_), _) => {}
                (None, '#') if previous == ' ' => break,
                (None, '"' | '\'') if self.flow > 0 || previous == ' ' => self.quote = Some(c),
                (None, '[' | '{') if self.flow > 0 || previous == ' ' => self.flow += 1,
                (None, ']' | '}') if self.flow > 0 => self.flow -= 1,
                _ => {}
            }
            previous = if previous == '\\' && c == '\\' { ' ' } else { c };
        }
    }

    /// Take the next line. `None` for a line that says nothing of its
    /// own: blank, a comment, a document mark, text of a scalar.
    fn feed(&mut self, line: &str) -> Option<Entry> {
        if self.inside_scalar(line) {
            return None;
        }
        let mut column = leading(line);
        let mut rest = line[column..].trim_end();
        if rest.is_empty() || rest.starts_with('#') || rest.contains('\t') {
            return None;
        }
        if column == 0 && (rest == "---" || rest.starts_with("--- ") || rest == "...") {
            self.stack.clear();
            return None;
        }
        let mut dash = None;
        while rest == "-" || rest.starts_with("- ") {
            dash.get_or_insert(column);
            self.item(column);
            let after = rest[1..].trim_start_matches(' ');
            column += rest.len() - after.len();
            rest = after;
        }
        if rest.is_empty() || rest.starts_with('#') {
            return Some(Entry {
                parent: self.path(),
                key: None,
                column,
                dash,
                value: String::new(),
                items: self.items(),
            });
        }
        let flow = rest.starts_with(['{', '[']);
        match key_end(rest).filter(|_| !flow && !rest.starts_with("? ")) {
            Some(end) => {
                self.key(column);
                let key = unquote(&rest[..end]).to_string();
                let value = rest[end + 1..].trim_start().to_string();
                let entry =
                    Entry { parent: self.path(), key: Some(key.clone()), column, dash, value, items: self.items() };
                self.stack.push(Frame { column, step: Step::Key(key), index: 0 });
                if opens_block(&entry.value) {
                    self.block = Some(column);
                } else {
                    self.scan(&format!(" {}", entry.value));
                }
                Some(entry)
            }
            None => {
                if opens_block(rest) {
                    self.block = Some(dash.unwrap_or(column));
                } else {
                    self.scan(&format!(" {rest}"));
                }
                Some(Entry {
                    parent: self.path(),
                    key: None,
                    column,
                    dash,
                    value: rest.to_string(),
                    items: self.items(),
                })
            }
        }
    }
}

/// What each line of a YAML text says: its place in the object, its key
/// and its value. Lines that say nothing of their own are `None`.
pub fn outline(text: &str) -> Vec<Option<Entry>> {
    let mut walker = Walker::default();
    text.lines().map(|line| walker.feed(line)).collect()
}

/// Whether the text is YAML, and if not, where it stops being so.
fn syntax(text: &str) -> Option<Finding> {
    let error = serde_saphyr::from_str::<IgnoredAny>(text).err()?;
    let line = error.location().map_or(0, |location| location.line().saturating_sub(1) as usize);
    Some(Finding { line, error: true, message: plain(&error.to_string()) })
}

/// A parser's message as one short sentence: its first line, without
/// the place (the editor shows that) and without a full stop.
fn plain(message: &str) -> String {
    let first = message.lines().next().unwrap_or_default();
    let mut said = first.strip_prefix("error: ").unwrap_or(first);
    // "line 4 column 2: while parsing..."
    if let Some(rest) = said.strip_prefix("line ")
        && let Some((place, rest)) = rest.split_once(": ")
        && place.chars().all(|c| c.is_ascii_digit() || c == ' ' || c.is_ascii_lowercase())
    {
        said = rest;
    }
    for mark in [" at line ", " (line ", ", line "] {
        if let Some(at) = said.find(mark) {
            said = &said[..at];
        }
    }
    said.trim().trim_end_matches(['.', ':']).to_string()
}

/// The field of `fields` that `key` most likely means: one or two
/// letters off, or the same in another case.
fn nearest<'a>(key: &str, fields: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let lower = key.to_lowercase();
    fields
        .filter_map(|field| {
            let distance = distance(&lower, &field.to_lowercase());
            (distance <= 2 && distance < key.chars().count()).then_some((distance, field))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, field)| field)
}

/// How many letters to add, drop or change to turn `a` into `b`.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(ca != *cb)).min(above + 1).min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()]
}

/// Whether a value written on a line fits what its field takes; `None`
/// when it does, else what the field takes.
fn misfit(schema: &Schema, node: &Node, written: &str) -> Option<String> {
    let value = without_comment(written);
    // Aliases, tags, flow collections and block scalars are not judged.
    if value.is_empty() || value.starts_with(['&', '*', '!', '{', '[', '|', '>']) {
        return None;
    }
    let quoted = value.starts_with(['"', '\'']);
    let bare = unquote(value);
    let node = schema.resolve(node);
    if !node.values.is_empty() {
        return (!node.values.iter().any(|allowed| allowed == bare))
            .then(|| format!("one of {}", node.values.join(", ")));
    }
    match node.kind {
        Type::Integer if quoted || bare.parse::<i64>().is_err() => Some("a whole number".to_string()),
        Type::Number if quoted || bare.parse::<f64>().is_err() => Some("a number".to_string()),
        Type::Boolean if quoted || !matches!(bare, "true" | "false") => Some("true or false".to_string()),
        Type::Object | Type::Array if !quoted && bare != "null" && bare != "~" => {
            Some(if node.kind == Type::Array { "a list".to_string() } else { "fields of its own".to_string() })
        }
        _ => None,
    }
}

/// What is wrong with a text: where it is not YAML, and, with a schema,
/// the fields the kind does not have and the values of the wrong type.
pub fn check(text: &str, schema: Option<&Schema>) -> Vec<Finding> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    // Where the text stops being YAML the places of the lines become
    // guesses: the schema is asked about the lines above it only.
    let error = syntax(text);
    let sound = error.as_ref().map_or(usize::MAX, |error| error.line);
    let mut findings: Vec<Finding> = error.into_iter().collect();
    let Some(schema) = schema else { return findings };
    for (line, entry) in outline(text).into_iter().enumerate().take_while(|(line, _)| *line < sound) {
        let Some(entry) = entry else { continue };
        let Some(key) = &entry.key else { continue };
        // A merge key brings fields from elsewhere.
        if key == "<<" {
            continue;
        }
        let Some(parent) = schema.at(&entry.parent).map(|node| schema.resolve(node)) else { continue };
        if parent.properties.is_empty() || parent.additional.is_some() || parent.open {
            continue;
        }
        match parent.property(key) {
            None => {
                let fields = parent.properties.iter().map(|(name, _)| name.as_str());
                let message = match nearest(key, fields) {
                    Some(meant) => format!("unknown field \"{key}\". Did you mean \"{meant}\"?"),
                    None => format!("unknown field \"{key}\""),
                };
                findings.push(Finding { line, error: false, message });
            }
            Some(field) => {
                if let Some(takes) = misfit(schema, field, &entry.value) {
                    findings.push(Finding { line, error: false, message: format!("\"{key}\" takes {takes}") });
                }
            }
        }
    }
    findings
}

/// The place of a line as the API server writes it in its messages:
/// `spec.template.spec.containers[0].image`.
fn written(entry: &Entry) -> String {
    let mut place = String::new();
    let mut items = entry.items.iter();
    for step in entry.parent.iter().chain(entry.key.as_ref().map(|key| Step::Key(key.clone())).iter()) {
        match step {
            Step::Key(key) => {
                if !place.is_empty() {
                    place.push('.');
                }
                place.push_str(key);
            }
            Step::Item => place.push_str(&format!("[{}]", items.next().copied().unwrap_or(0))),
        }
    }
    place
}

/// The fields a refusal of the API server names, each with what the
/// server says about it: `spec.replicas: Invalid value: -1: must be...`,
/// `unknown field "spec.replica"`.
fn named_fields(message: &str) -> Vec<(String, String)> {
    let is_path = |word: &str| {
        word.contains(['.', '['])
            && word.starts_with(|c: char| c.is_ascii_alphabetic())
            && word.chars().all(|c| c.is_ascii_alphanumeric() || "._-[]/".contains(c))
    };
    let mut found: Vec<(String, String)> = Vec::new();
    // "field: what is wrong with it", one after the other.
    let mut said: Option<(String, Vec<&str>)> = None;
    for word in message.split_whitespace() {
        let path = word.strip_suffix(':').map(|path| path.trim_start_matches('[')).filter(|path| is_path(path));
        match (path, &mut said) {
            (Some(path), _) => {
                found.extend(said.take().map(|(path, words)| (path, words.join(" "))));
                said = Some((path.to_string(), Vec::new()));
            }
            (None, Some((_, words))) => words.push(word),
            (None, None) => {}
        }
    }
    found.extend(said.map(|(path, words)| (path, words.join(" "))));
    for (_, sentence) in &mut found {
        *sentence = sentence.trim_end_matches([',', ']', '.']).to_string();
    }
    // `unknown field "a.b"`, `duplicate field "a.b"`: the field in quotes.
    let mut rest = message;
    while let Some(at) = rest.find(" field \"") {
        let kind = rest[..at].rsplit(' ').next().unwrap_or_default();
        let tail = &rest[at + 8..];
        let Some(end) = tail.find('"') else { break };
        if matches!(kind, "unknown" | "duplicate") {
            found.push((tail[..end].to_string(), format!("{kind} field")));
        }
        rest = &tail[end + 1..];
    }
    found
}

/// The lines a refusal of the API server is about: each field it names
/// that the text has, or the nearest block around a field the text does
/// not have (a required one that is missing), with what the server says.
pub fn refusals(text: &str, message: &str) -> Vec<Finding> {
    let named = named_fields(message);
    if named.is_empty() {
        return Vec::new();
    }
    let places: Vec<(usize, String)> = outline(text)
        .into_iter()
        .enumerate()
        .flat_map(|(line, entry)| {
            let entry = entry?;
            // A line that starts an entry of a list is also the place of
            // that entry: a field it lacks is said there.
            let item = entry.dash.map(|_| (line, written(&Entry { key: None, ..entry.clone() })));
            let field = entry.key.is_some().then(|| (line, written(&entry)));
            Some(item.into_iter().chain(field))
        })
        .flatten()
        .collect();
    let mut findings: Vec<Finding> = Vec::new();
    for (path, sentence) in named {
        // The line whose place is the field, or the longest part of it.
        let within =
            |place: &str| path.strip_prefix(place).is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']));
        let Some((line, place)) = places.iter().filter(|(_, place)| within(place)).max_by_key(|(_, place)| place.len())
        else {
            continue;
        };
        let missing = path.len() > place.len();
        let field = path.rsplit(['.', ']']).next().unwrap_or(&path);
        let message = match (missing, sentence.is_empty()) {
            (true, _) => format!("{}: {sentence}", path[place.len()..].trim_start_matches('.')),
            (false, true) => format!("{field} was refused"),
            (false, false) => sentence,
        };
        if !findings.iter().any(|finding| finding.line == *line && finding.message == message) {
            findings.push(Finding { line: *line, error: true, message });
        }
    }
    findings.sort_by_key(|finding| finding.line);
    findings
}

/// The keys the mapping around a line already has, the line's own left
/// out. `column` is where the keys of that mapping stand; `first` says
/// that the line starts the list item that holds the mapping, so that
/// nothing above it belongs to it.
fn siblings(entries: &[Option<Entry>], line: usize, column: usize, first: bool) -> Vec<&str> {
    let mut keys = Vec::new();
    let own = |entry: &Entry| entry.column == column && entry.key.is_some();
    // Up to where the mapping starts: a line indented less, or the item
    // of a list that holds it.
    if !first {
        for entry in entries[..line.min(entries.len())].iter().rev().flatten() {
            let starts_it = entry.dash.is_some_and(|dash| dash < column);
            if entry.dash.is_none() && entry.column < column {
                break;
            }
            if own(entry) && (entry.dash.is_none() || starts_it) {
                keys.extend(entry.key.as_deref());
            }
            if starts_it {
                break;
            }
        }
    }
    // Down to where it ends: a line indented less, or the next item.
    for entry in entries.iter().skip(line + 1).flatten() {
        match entry.dash {
            Some(dash) if dash < column => break,
            Some(_) => {}
            None if entry.column < column => break,
            None => {
                if own(entry) {
                    keys.extend(entry.key.as_deref());
                }
            }
        }
    }
    keys
}

/// The words that fit at a line and a column (in bytes) of a text: the
/// fields the object at that place can still take, or, after a colon,
/// the values the field names. Those that start with what is typed come
/// first, then those that contain it.
pub fn suggest(text: &str, schema: &Schema, line: usize, column: usize) -> Suggestions {
    let none = Suggestions::default();
    let lines: Vec<&str> = text.lines().collect();
    let own = lines.get(line).copied().unwrap_or_default();
    let Some(before) = own.get(..column) else { return none };
    let after = &own[column..];
    let mut walker = Walker::default();
    let mut entries: Vec<Option<Entry>> = Vec::with_capacity(lines.len());
    let mut here = None;
    for (index, text) in lines.iter().enumerate() {
        if index == line {
            here = Some(walker.clone());
        }
        entries.push(walker.feed(text));
    }
    let mut walker = here.unwrap_or(walker);
    if walker.inside_scalar(own) || before.contains('\t') {
        return none;
    }
    // The caret's line, up to the caret.
    let mut start = leading(before);
    let mut rest = &before[start..];
    let first = rest == "-" || rest.starts_with("- ");
    while rest == "-" || rest.starts_with("- ") {
        walker.item(start);
        let item = rest[1..].trim_start_matches(' ');
        start += rest.len() - item.len();
        rest = item;
    }
    if rest.starts_with(['#', '{', '[', '"', '\'', '?', '&', '*', '!']) {
        return none;
    }
    let ranked = |items: Vec<Suggestion>, typed: &str| -> Vec<Suggestion> {
        let typed = typed.to_lowercase();
        let (mut first, mut then) = (Vec::new(), Vec::new());
        for item in items {
            let label = item.label.to_lowercase();
            if label == typed && item.label == item.insert {
                // Written out already: nothing to offer.
            } else if label.starts_with(&typed) {
                first.push(item);
            } else if label.contains(&typed) {
                then.push(item);
            }
        }
        first.extend(then);
        first
    };
    match key_end(rest) {
        // After "key: " the values of the field.
        Some(end) => {
            walker.key(start);
            let mut path = walker.path();
            path.push(Step::Key(unquote(&rest[..end]).to_string()));
            let typed = rest[end + 1..].trim_start();
            if typed.contains(' ') || !after.trim().is_empty() {
                return none;
            }
            let Some(field) = schema.at(&path).map(|node| schema.resolve(node)) else { return none };
            let values: Vec<&str> = match field.kind {
                _ if !field.values.is_empty() => field.values.iter().map(String::as_str).collect(),
                Type::Boolean => vec!["true", "false"],
                _ => return none,
            };
            let items = values
                .into_iter()
                .map(|value| Suggestion {
                    label: value.to_string(),
                    detail: String::new(),
                    doc: String::new(),
                    insert: value.to_string(),
                })
                .collect();
            Suggestions { from: column - typed.len(), items: ranked(items, typed), values: true }
        }
        // Before the colon the fields of the object.
        None => {
            if rest.contains(' ') {
                return none;
            }
            walker.key(start);
            let Some(object) = schema.at(&walker.path()).map(|node| schema.resolve(node)) else { return none };
            let taken = siblings(&entries, line, start, first);
            // A colon after the caret: the key is being renamed, and
            // only the name is written.
            let renaming = after.trim_start().starts_with(':');
            let items = object
                .properties
                .iter()
                .filter(|(name, _)| !taken.contains(&name.as_str()))
                .map(|(name, field)| {
                    let inner = schema.resolve(field);
                    let insert = match inner.kind {
                        _ if renaming => name.clone(),
                        Type::Object => format!("{name}:\n{}", " ".repeat(start + 2)),
                        Type::Array => format!("{name}:\n{}- ", " ".repeat(start + 2)),
                        _ => format!("{name}: "),
                    };
                    let mut detail = schema.type_name(field);
                    if object.required.contains(name) {
                        detail.push_str(", required");
                    }
                    Suggestion { label: name.clone(), detail, doc: summary(&field.description), insert }
                })
                .collect();
            Suggestions { from: start, items: ranked(items, rest), values: false }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::tests::deployment;

    const YAML: &str = "\
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
  labels:
    app: web
    \"quoted key\": yes
spec:
  replicas: 3
  template:
    spec:
      containers:
        - name: web
          image: web:1 # the front
          args:
            - --port
            - \"80\"
        - name: proxy
          imagePullPolicy: Always
      nodeSelector: {disk: ssd}
";

    fn path(steps: &[&str]) -> Vec<Step> {
        steps.iter().map(|step| if *step == "-" { Step::Item } else { Step::Key(step.to_string()) }).collect()
    }

    fn entry_of(text: &str, line: &str) -> Entry {
        let at = text.lines().position(|l| l == line).unwrap_or_else(|| panic!("no line {line:?}"));
        outline(text)[at].clone().unwrap_or_else(|| panic!("{line:?} says nothing"))
    }

    #[test]
    fn every_line_knows_its_place() {
        let entry = |line: &str| entry_of(YAML, line);
        assert_eq!(entry("kind: Deployment").parent, path(&[]));
        assert_eq!(entry("kind: Deployment").value, "Deployment");
        assert_eq!(entry("  name: web").parent, path(&["metadata"]));
        assert_eq!(entry("    app: web").parent, path(&["metadata", "labels"]));
        assert_eq!(entry("    \"quoted key\": yes").key.as_deref(), Some("quoted key"));
        assert_eq!(entry("spec:").parent, path(&[]));
        assert_eq!(entry("spec:").value, "");
        let containers = ["spec", "template", "spec", "containers", "-"];
        let name = entry("        - name: web");
        assert_eq!(name.parent, path(&containers));
        assert_eq!((name.key.as_deref(), name.column, name.dash), (Some("name"), 10, Some(8)));
        assert_eq!(entry("          image: web:1 # the front").parent, path(&containers));
        assert_eq!(entry("          image: web:1 # the front").value, "web:1 # the front");
        let arg = entry("            - --port");
        assert_eq!(arg.parent, path(&["spec", "template", "spec", "containers", "-", "args", "-"]));
        assert_eq!((arg.key, arg.value.as_str()), (None, "--port"));
        // The second item starts over, at the place of the first.
        assert_eq!(entry("        - name: proxy").parent, path(&containers));
        assert_eq!(entry("          imagePullPolicy: Always").parent, path(&containers));
        assert_eq!(entry("      nodeSelector: {disk: ssd}").parent, path(&["spec", "template", "spec"]));
    }

    #[test]
    fn lists_flush_with_their_key_and_scalars_over_several_lines_are_followed() {
        let text = "\
metadata:
  finalizers:
  - one
  - two
  annotations:
    note: |
      first: line
        second: line

      third
    folded: >-
      text: here
    after: 1
data:
  flow: [a,
    b: c]
  quoted: \"one
    two: three\"
  plain: x
---
other: 1
";
        let entry = |line: &str| entry_of(text, line);
        assert_eq!(entry("  - two").parent, path(&["metadata", "finalizers", "-"]));
        assert_eq!(entry("  annotations:").parent, path(&["metadata"]));
        let said: Vec<String> = outline(text).into_iter().flatten().filter_map(|entry| entry.key).collect();
        assert_eq!(
            said,
            [
                "metadata",
                "finalizers",
                "annotations",
                "note",
                "folded",
                "after",
                "data",
                "flow",
                "quoted",
                "plain",
                "other"
            ],
            "the text of a scalar sets no keys"
        );
        assert_eq!(entry("    after: 1").parent, path(&["metadata", "annotations"]));
        assert_eq!(entry("  plain: x").parent, path(&["data"]));
        assert_eq!(entry("other: 1").parent, path(&[]), "a new document starts over");
    }

    #[test]
    fn text_that_is_not_yaml_is_an_error_on_its_line() {
        assert_eq!(check(YAML, None), []);
        let broken = "a: 1\nb:\n  c: 2\n d: 3\n";
        let findings = check(broken, None);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].error);
        assert!((2..=3).contains(&findings[0].line), "{findings:?}");
        assert!(!findings[0].message.is_empty() && !findings[0].message.contains("line"), "{findings:?}");
        // A tab in the indentation, an unclosed quote, a key twice.
        for (text, line) in [("a:\n\tb: 1\n", 1), ("a: \"open\nb: 2\n", 0), ("a: 1\nb: 2\na: 3\n", 2)] {
            let findings = check(text, None);
            assert_eq!(findings.len(), 1, "{text:?}: {findings:?}");
            assert!(findings[0].error && findings[0].line <= line + 1, "{text:?}: {findings:?}");
        }
        // Above a syntax error the fields are still checked; from it on
        // nothing else is said: the places would be guesses.
        let both = check("spec:\n  nope: 1\n bad\n  other: 2\n", Some(&deployment()));
        assert_eq!(both.iter().map(|finding| finding.error).collect::<Vec<_>>(), [true, false], "{both:?}");
        assert_eq!(both[1].line, 1);
        // Nothing at all is still YAML.
        assert_eq!(check("", Some(&deployment())), []);
    }

    #[test]
    fn fields_the_kind_does_not_have_and_values_of_the_wrong_type_are_warnings() {
        let schema = deployment();
        assert_eq!(check(YAML, Some(&schema)), [], "labels, selectors and what the schema leaves open take anything");
        let text = YAML
            .replace("  replicas: 3", "  replica: three")
            .replace("imagePullPolicy: Always", "imagePullPolicy: Sometimes")
            .replace(
                "          image: web:1 # the front",
                "          image: web:1 # the front\n          tty: \"yes\"\n          colour: red",
            )
            .replace("      nodeSelector: {disk: ssd}", "      nodeSelector: {disk: ssd}\n      overhead: none");
        let findings = check(&text, Some(&schema));
        let said: Vec<(String, &str)> = findings
            .iter()
            .map(|finding| (text.lines().nth(finding.line).unwrap().trim().to_string(), finding.message.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("replica: three".to_string(), "unknown field \"replica\". Did you mean \"replicas\"?"),
                ("tty: \"yes\"".to_string(), "\"tty\" takes true or false"),
                ("colour: red".to_string(), "unknown field \"colour\""),
                (
                    "imagePullPolicy: Sometimes".to_string(),
                    "\"imagePullPolicy\" takes one of Always, IfNotPresent, Never"
                ),
                ("overhead: none".to_string(), "\"overhead\" takes fields of its own"),
            ]
        );
        assert!(findings.iter().all(|finding| !finding.error));
        // What is not judged: quoted where text is fine, comments, flow.
        let fine = "spec:\n  replicas: 3 # three\n  paused: false\n  template:\n    spec:\n      containers: []\n";
        assert_eq!(check(fine, Some(&schema)), []);
        assert_eq!(check("spec:\n  replicas: \"3\"\n", Some(&schema)).len(), 1, "a number in quotes is text");
        assert_eq!(nearest("Replicas", ["paused", "replicas"].into_iter()), Some("replicas"));
        assert_eq!(nearest("x", ["a", "b"].into_iter()), None, "one letter is not a slip of another");
    }

    #[test]
    fn what_the_server_refuses_is_found_on_its_lines() {
        let line_of = |text: &str| YAML.lines().position(|line| line.trim() == text).unwrap();
        // One field, as the API server words an invalid object.
        let one =
            "Deployment.apps \"web\" is invalid: spec.replicas: Invalid value: -1: must be greater than or equal to 0";
        assert_eq!(
            refusals(YAML, one),
            [Finding {
                line: line_of("replicas: 3"),
                error: true,
                message: "Invalid value: -1: must be greater than or equal to 0".into()
            }]
        );
        // Several, in brackets; an entry of a list by its number; a
        // field that is missing, on the line of the block it belongs in.
        let several = "Deployment.apps \"web\" is invalid: [spec.template.spec.containers[1].imagePullPolicy: \
                       Unsupported value: \"Sometimes\": supported values: \"Always\", \"IfNotPresent\", \"Never\", \
                       spec.template.spec.containers[1].image: Required value, spec.selector: Required value]";
        let found = refusals(YAML, several);
        let said: Vec<(usize, &str)> = found.iter().map(|finding| (finding.line, finding.message.as_str())).collect();
        assert_eq!(
            said,
            [
                (line_of("spec:"), "selector: Required value"),
                (line_of("- name: proxy"), "image: Required value"),
                (
                    line_of("imagePullPolicy: Always"),
                    "Unsupported value: \"Sometimes\": supported values: \"Always\", \"IfNotPresent\", \"Never\""
                ),
            ]
        );
        // What strict decoding says of fields it does not know.
        let strict = "Deployment in version \"v1\" cannot be handled as a Deployment: strict decoding error: \
                      unknown field \"spec.replica\", unknown field \"spec.template.spec.containers[0].imag\"";
        let found = refusals(&YAML.replace("replicas: 3", "replica: 3"), strict);
        let said: Vec<(usize, &str)> = found.iter().map(|finding| (finding.line, finding.message.as_str())).collect();
        assert_eq!(said, [(8, "unknown field"), (line_of("- name: web"), "imag: unknown field")]);
        // A key with dots in it, and a message that names nothing.
        let label = "metadata.labels.quoted key: Invalid value";
        assert_eq!(
            refusals(YAML, "metadata.labels.app: Invalid value: \"web\": too short")[0].line,
            line_of("app: web")
        );
        assert_eq!(refusals(YAML, label), []);
        assert_eq!(refusals(YAML, "the server could not find the requested resource"), []);
        assert_eq!(refusals(YAML, "admission webhook \"x.example.com\" denied the request: no"), []);
        // The entries of a list are counted.
        let entry = |line: &str| entry_of(YAML, line);
        assert_eq!(written(&entry("        - name: proxy")), "spec.template.spec.containers[1].name");
        assert_eq!(written(&entry("          image: web:1 # the front")), "spec.template.spec.containers[0].image");
        assert_eq!(entry("            - \"80\"").items, [0, 1]);
    }

    fn labels(suggestions: &Suggestions) -> Vec<&str> {
        suggestions.items.iter().map(|item| item.label.as_str()).collect()
    }

    /// The suggestions at the `|` of a text.
    fn at_mark(text: &str) -> Suggestions {
        let line = text.lines().position(|line| line.contains('|')).expect("a mark");
        let column = text.lines().nth(line).unwrap().find('|').unwrap();
        suggest(&text.replacen('|', "", 1), &deployment(), line, column)
    }

    #[test]
    fn the_fields_of_the_place_are_offered_without_those_it_has() {
        // On an empty line the indentation says which object is meant.
        let container =
            at_mark(&YAML.replace("          image: web:1 # the front\n", "          image: web:1\n          |\n"));
        assert_eq!(labels(&container), ["imagePullPolicy", "lifecycle", "livenessProbe", "tty"]);
        assert_eq!(container.from, 10);
        assert!(!container.values);
        let lifecycle = &container.items[1];
        assert_eq!((lifecycle.detail.as_str(), lifecycle.insert.as_str()), ("Lifecycle", "lifecycle:\n            "));
        assert_eq!(container.items[0].insert, "imagePullPolicy: ");
        // The second container has other fields already.
        let proxy = at_mark(
            &YAML.replace("          imagePullPolicy: Always\n", "          imagePullPolicy: Always\n          |\n"),
        );
        assert_eq!(labels(&proxy), ["args", "image", "lifecycle", "livenessProbe", "tty"]);
        assert_eq!(proxy.items[0].insert, "args:\n            - ");
        assert_eq!(proxy.items[1].doc, "Container image name.");
        // Less indentation: the pod's fields, then the deployment's.
        let pod = at_mark(&YAML.replace("      nodeSelector:", "      |\n      nodeSelector:"));
        assert_eq!(labels(&pod), ["overhead"]);
        let spec = at_mark(&format!("{YAML}  |\n"));
        assert_eq!(labels(&spec), ["paused"]);
        assert_eq!(at_mark(&format!("{YAML}  |\n")).items[0].detail, "boolean");
        let top = at_mark(&format!("{YAML}|\n"));
        assert_eq!(labels(&top), Vec::<&str>::new(), "everything at the top is there");
        // A new item of a list offers the fields of an entry, and says
        // which one it needs.
        let item = at_mark(&YAML.replace("      nodeSelector:", "        - |\n      nodeSelector:"));
        assert_eq!(labels(&item), ["args", "image", "imagePullPolicy", "lifecycle", "livenessProbe", "name", "tty"]);
        assert_eq!(item.from, 10);
        assert_eq!(item.items[5].detail, "string, required");
        // In a map of free keys, in a value and in a comment: nothing.
        assert_eq!(labels(&at_mark(&YAML.replace("    app: web\n", "    app: web\n    |\n"))), Vec::<&str>::new());
        assert_eq!(labels(&at_mark(&YAML.replace("  name: web\n", "  name: web|\n"))), Vec::<&str>::new());
        assert_eq!(labels(&at_mark(&YAML.replace("  name: web\n", "  # na|\n"))), Vec::<&str>::new());
    }

    #[test]
    fn typing_narrows_the_fields_and_a_colon_offers_the_values() {
        let typed = |word: &str| {
            at_mark(&YAML.replace(
                "          image: web:1 # the front\n",
                &format!("          image: web:1\n          {word}|\n"),
            ))
        };
        assert_eq!(
            labels(&typed("li")),
            ["lifecycle", "livenessProbe", "imagePullPolicy"],
            "first what starts with it"
        );
        assert_eq!(labels(&typed("LIVE")), ["livenessProbe"], "whatever the case");
        assert_eq!(labels(&typed("probe")), ["livenessProbe"]);
        assert_eq!(labels(&typed("zz")), Vec::<&str>::new());
        assert_eq!(typed("li").from, 10);
        // After the colon: the values the field names, or true and false.
        let policy = typed("imagePullPolicy: ");
        assert_eq!(labels(&policy), ["Always", "IfNotPresent", "Never"]);
        assert!(policy.values);
        assert_eq!(policy.from, 27);
        let narrowed = typed("imagePullPolicy: n");
        assert_eq!((labels(&narrowed), narrowed.from), (vec!["Never", "IfNotPresent"], 27));
        assert_eq!(labels(&typed("imagePullPolicy: Never")), Vec::<&str>::new(), "written out: nothing to offer");
        assert_eq!(labels(&typed("tty: ")), ["true", "false"]);
        assert_eq!(labels(&typed("image: ")), Vec::<&str>::new(), "free text has no list");
        // The key of a line that has its colon already: only the name.
        let renamed = at_mark(&YAML.replace("  replicas: 3", "  pa|: 3"));
        assert_eq!(labels(&renamed), ["paused"]);
        assert_eq!(renamed.items[0].insert, "paused");
        // On the first key of an item, the other keys of the item count.
        let first = at_mark(&YAML.replace("        - name: proxy", "        - |: proxy"));
        assert!(
            labels(&first).contains(&"name") && !labels(&first).contains(&"imagePullPolicy"),
            "{:?}",
            labels(&first)
        );
    }
}

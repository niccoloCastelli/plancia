//! The small subset of JSONPath that CustomResourceDefinition printer
//! columns use: `.spec.replicas`, `.status.conditions[0].type`,
//! `.status.conditions[?(@.type=="Ready")].status`, `.metadata.labels['a\.b']`.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    Key(String),
    Index(usize),
    /// The first array element whose field `key` is the string `value`.
    Where {
        key: String,
        value: String,
    },
}

/// A parsed path. Evaluate it with [`Path::get`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Path(pub Vec<Step>);

impl Path {
    /// A path of plain keys.
    pub fn keys(keys: &[&str]) -> Self {
        Path(keys.iter().map(|k| Step::Key(k.to_string())).collect())
    }

    /// Parse a printer column path. `None` when it uses JSONPath features
    /// outside the subset; the column is then left empty.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')).unwrap_or(text).trim();
        let mut chars = text.strip_prefix('$').unwrap_or(text).chars().peekable();
        let mut steps = Vec::new();
        while let Some(c) = chars.next() {
            match c {
                '.' => {
                    let mut key = String::new();
                    while let Some(&next) = chars.peek() {
                        match next {
                            '.' | '[' => break,
                            '\\' => {
                                chars.next();
                                key.push(chars.next()?);
                            }
                            _ => {
                                key.push(next);
                                chars.next();
                            }
                        }
                    }
                    if key.is_empty() || key == "*" {
                        return None;
                    }
                    steps.push(Step::Key(key));
                }
                '[' => {
                    let mut inner = String::new();
                    let mut quote = None;
                    loop {
                        let next = chars.next()?;
                        match (quote, next) {
                            (None, ']') => break,
                            (None, '\'' | '"') => quote = Some(next),
                            (Some(q), _) if q == next => quote = None,
                            _ => {}
                        }
                        inner.push(next);
                    }
                    steps.push(bracket(inner.trim())?);
                }
                _ => return None,
            }
        }
        if steps.is_empty() { None } else { Some(Path(steps)) }
    }

    /// The value at this path, if every step exists.
    pub fn get<'a>(&self, root: &'a Value) -> Option<&'a Value> {
        let mut current = root;
        for step in &self.0 {
            current = match step {
                Step::Key(key) => current.get(key.as_str())?,
                Step::Index(index) => current.get(*index)?,
                Step::Where { key, value } => current
                    .as_array()?
                    .iter()
                    .find(|item| item.get(key.as_str()).and_then(Value::as_str) == Some(value.as_str()))?,
            };
        }
        Some(current)
    }
}

fn unquote(text: &str) -> Option<&str> {
    let text = text.trim();
    ["'", "\""].iter().find_map(|q| text.strip_prefix(q).and_then(|t| t.strip_suffix(q)))
}

fn bracket(inner: &str) -> Option<Step> {
    if let Ok(index) = inner.parse::<usize>() {
        return Some(Step::Index(index));
    }
    if let Some(key) = unquote(inner) {
        return Some(Step::Key(key.replace("\\.", ".")));
    }
    // [?(@.key=="value")]
    let filter = inner.strip_prefix("?(")?.strip_suffix(')')?.trim();
    let (left, right) = filter.split_once("==")?;
    let key = left.trim().strip_prefix("@.")?;
    Some(Step::Where { key: key.to_string(), value: unquote(right)?.to_string() })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn evaluates_the_forms_printer_columns_use() {
        let object = json!({
            "metadata": {"labels": {"app.kubernetes.io/name": "db"}},
            "spec": {"replicas": 3, "hosts": ["a.example", "b.example"]},
            "status": {"conditions": [
                {"type": "Synced", "status": "False"},
                {"type": "Ready", "status": "True", "reason": "AllGood"},
            ]},
        });
        let get = |path: &str| Path::parse(path).and_then(|p| p.get(&object).cloned());
        assert_eq!(get(".spec.replicas"), Some(json!(3)));
        assert_eq!(get("{.spec.replicas}"), Some(json!(3)));
        assert_eq!(get("$.spec.hosts[1]"), Some(json!("b.example")));
        assert_eq!(get(".status.conditions[?(@.type==\"Ready\")].status"), Some(json!("True")));
        assert_eq!(get(".status.conditions[?(@.type=='Ready')].reason"), Some(json!("AllGood")));
        assert_eq!(get(".metadata.labels['app.kubernetes.io/name']"), Some(json!("db")));
        assert_eq!(get(".metadata.labels.app\\.kubernetes\\.io/name"), Some(json!("db")));
        assert_eq!(get(".status.conditions[?(@.type==\"Missing\")].status"), None);
        assert_eq!(get(".spec.missing.deeper"), None);
    }

    #[test]
    fn rejects_what_it_does_not_understand() {
        for path in ["", "spec.replicas", ".spec.items[*].name", ".spec..name", ".a[?(@.b>1)]", ".a[1"] {
            assert_eq!(Path::parse(path), None, "{path}");
        }
    }
}

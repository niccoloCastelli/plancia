//! What the YAML editor knows about its text: `plancia-core` checks it
//! and finds the fields that fit, and this hands both to the editor of
//! `plancia-ui`, which knows nothing of Kubernetes.

use std::sync::Arc;

use plancia_core::{Schema, assist};
use plancia_ui::editor::{Assist, Hint, Hints, Problem, Severity};

/// YAML, checked as it is typed. With the schema of a kind it also knows
/// the fields of the object: it warns of those the kind does not have
/// and offers those that fit at the caret.
#[derive(Debug, Default)]
pub struct Yaml {
    schema: Option<Arc<Schema>>,
}

impl Yaml {
    /// YAML of no particular shape: only its syntax is checked.
    pub fn plain() -> Self {
        Self::default()
    }

    /// The YAML of an object of the kind `schema` describes.
    pub fn of(schema: Option<Arc<Schema>>) -> Self {
        Self { schema }
    }
}

impl Assist for Yaml {
    fn check(&self, text: &str) -> Vec<Problem> {
        assist::check(text, self.schema.as_deref())
            .into_iter()
            .map(|finding| Problem {
                line: finding.line,
                severity: if finding.error { Severity::Error } else { Severity::Warning },
                message: finding.message,
            })
            .collect()
    }

    fn hints(&self, text: &str, line: usize, column: usize) -> Hints {
        let Some(schema) = &self.schema else { return Hints::default() };
        let found = assist::suggest(text, schema, line, column);
        Hints {
            from: found.from,
            eager: found.values,
            items: found
                .items
                .into_iter()
                .map(|item| Hint { label: item.label, detail: item.detail, doc: item.doc, insert: item.insert })
                .collect(),
        }
    }

    fn caption(&self) -> Option<String> {
        self.schema.as_ref().map(|schema| format!("Fields of {}", schema.title))
    }
}

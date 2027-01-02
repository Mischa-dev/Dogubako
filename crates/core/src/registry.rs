//! Tool registry and search.

use crate::spec::{Category, ToolSpec};
use crate::tool::Tool;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub struct Registry {
    tools: Vec<Arc<dyn Tool>>,
    by_id: HashMap<String, usize>,
    /// Lower-cased searchable text per tool.
    haystack: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("duplicate tool id '{0}'")]
    Duplicate(String),
    #[error("invalid tool id '{0}' (expected lowercase dotted id like 'image.convert')")]
    InvalidId(String),
    #[error("tool '{0}': {1}")]
    InvalidSpec(String, String),
}

/// What identifies a tool's current version: its own fingerprint (an
/// extension's manifest hash) or a hash of its spec.
pub fn fingerprint(tool: &dyn Tool) -> String {
    tool.fingerprint().unwrap_or_else(|| {
        crate::manifest::sha256_hex(&serde_json::to_vec(tool.spec()).unwrap_or_default())
    })
}

pub fn valid_tool_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    parts.len() >= 2
        && id.len() <= 100
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        })
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) -> Result<(), RegistryError> {
        let spec = tool.spec();
        let id = spec.id.clone();
        if !valid_tool_id(&id) {
            return Err(RegistryError::InvalidId(id));
        }
        if self.by_id.contains_key(&id) {
            return Err(RegistryError::Duplicate(id));
        }
        let mut names = std::collections::HashSet::new();
        for p in &spec.params {
            if !names.insert(p.name.as_str()) {
                return Err(RegistryError::InvalidSpec(
                    id,
                    format!("duplicate parameter '{}'", p.name),
                ));
            }
            if !p
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            {
                return Err(RegistryError::InvalidSpec(
                    id,
                    format!("parameter '{}' must be snake_case", p.name),
                ));
            }
            if let (
                Some(d),
                crate::spec::ParamKind::Enum {
                    options,
                    multi: false,
                },
            ) = (&p.default, &p.kind)
            {
                if !options.iter().any(|o| Some(o.value.as_str()) == d.as_str()) {
                    return Err(RegistryError::InvalidSpec(
                        id,
                        format!("default of '{}' is not an option", p.name),
                    ));
                }
            }
        }
        let hay = format!(
            "{} {} {} {} {} {}",
            spec.id,
            spec.name,
            spec.description,
            spec.keywords.join(" "),
            spec.category.id(),
            spec.category.label()
        )
        .to_lowercase();
        self.by_id.insert(id, self.tools.len());
        self.tools.push(tool);
        self.haystack.push(hay);
        Ok(())
    }

    /// Register many tools, panicking on programmer errors (builtins).
    pub fn register_all(&mut self, tools: Vec<Arc<dyn Tool>>) {
        for t in tools {
            if let Err(e) = self.register(t) {
                panic!("{e}");
            }
        }
    }

    /// A registry holding only the tools `keep` accepts (shared, not copied).
    pub fn filtered(&self, keep: impl Fn(&ToolSpec) -> bool) -> Registry {
        let mut out = Registry::new();
        for (i, t) in self.tools.iter().enumerate() {
            if keep(t.spec()) {
                out.by_id.insert(t.spec().id.clone(), out.tools.len());
                out.tools.push(t.clone());
                out.haystack.push(self.haystack[i].clone());
            }
        }
        out
    }

    /// Look up by id; a retired id ([`crate::aliases`]) finds the tool
    /// that replaced it.
    pub fn get(&self, id: &str) -> Option<&Arc<dyn Tool>> {
        self.by_id
            .get(id)
            .or_else(|| self.by_id.get(crate::aliases::resolve(id)))
            .map(|i| &self.tools[*i])
    }

    /// Look up by id or MCP-style name (`image_convert`), retired ones
    /// included.
    pub fn find(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        let by_name = |name: &str| {
            self.by_id
                .get(name)
                .map(|i| &self.tools[*i])
                .or_else(|| self.tools.iter().find(|t| t.spec().mcp_name() == name))
        };
        by_name(name).or_else(|| by_name(crate::aliases::resolve(name)))
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn Tool>> {
        self.tools.iter()
    }

    pub fn specs(&self) -> impl Iterator<Item = &ToolSpec> {
        self.tools.iter().map(|t| t.spec())
    }

    pub fn by_category(&self, c: Category) -> impl Iterator<Item = &ToolSpec> {
        self.specs().filter(move |s| s.category == c)
    }

    /// Ranked search over id, name, keywords, description and category.
    pub fn search(&self, query: &str) -> Vec<&ToolSpec> {
        let terms: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(|s| s.to_string())
            .collect();
        if terms.is_empty() {
            return self.specs().collect();
        }
        let mut scored: Vec<(i64, usize)> = vec![];
        for (i, t) in self.tools.iter().enumerate() {
            let s = t.spec();
            let hay = &self.haystack[i];
            let name = s.name.to_lowercase();
            let mut score = 0i64;
            let mut all = true;
            for term in &terms {
                if !hay.contains(term.as_str()) {
                    all = false;
                    break;
                }
                if s.id == *term || name == *term {
                    score += 100;
                }
                if name
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| w == term)
                {
                    score += 40;
                } else if name.contains(term.as_str()) {
                    score += 25;
                }
                if s.id.contains(term.as_str()) {
                    score += 20;
                }
                if s.keywords.iter().any(|k| k.to_lowercase() == *term) {
                    score += 15;
                }
                if s.category.id() == term {
                    score += 10;
                }
                score += 1;
            }
            if all {
                scored.push((score, i));
            }
        }
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(self.tools[a.1].spec().id.cmp(&self.tools[b.1].spec().id))
        });
        scored
            .into_iter()
            .map(|(_, i)| self.tools[i].spec())
            .collect()
    }
}

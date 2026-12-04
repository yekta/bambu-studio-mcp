use serde_json::{Value, json};

/// An operation failure, reported to agents as `{"error": code, "message", "param"?, "hint"?}`.
#[derive(Debug, Clone)]
pub struct OpError {
    pub code: &'static str,
    pub message: String,
    pub param: Option<String>,
    pub hint: Option<String>,
}

impl OpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), param: None, hint: None }
    }
    pub fn param(name: &str, message: impl Into<String>) -> Self {
        Self { code: "invalid_param", message: format!("`{name}`: {}", message.into()), param: Some(name.into()), hint: None }
    }
    pub fn not_found(what: impl Into<String>) -> Self {
        Self::new("not_found", what)
    }
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "error": self.code, "message": self.message });
        if let Some(p) = &self.param {
            v["param"] = json!(p);
        }
        if let Some(h) = &self.hint {
            v["hint"] = json!(h);
        }
        v
    }
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for OpError {}

impl From<anyhow::Error> for OpError {
    fn from(e: anyhow::Error) -> Self {
        OpError::new("failed", format!("{e:#}"))
    }
}

//! Compile the very same feature extraction, evidence and inference as CLI/MCP.
#![allow(dead_code)]
#[path = "../../src/coupling.rs"]
mod coupling;
#[path = "../../src/review.rs"]
mod review;

use review::{Corpus, Snapshot};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Ranker(
    Corpus,
    std::cell::OnceCell<review::adapt::Local>,
    review::History,
);

fn error(e: impl ToString) -> JsValue {
    JsValue::from_str(&e.to_string())
}

#[wasm_bindgen]
impl Ranker {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<Ranker, JsValue> {
        let data: Snapshot = serde_json::from_str(input).map_err(error)?;
        let corpus = data.corpus().map_err(error)?;
        let history = review::History::full(&corpus);
        Ok(Ranker(corpus, Default::default(), history))
    }

    pub fn review(&self, paths: &str) -> Result<String, JsValue> {
        let files: Vec<String> = serde_json::from_str(paths).map_err(error)?;
        let fit = self.1.get_or_init(|| review::adapt::Local::fit(&self.0));
        Ok(review::plan_with(&self.0, &self.2, &files, Some(fit)).to_string())
    }

    pub fn local(&self, paths: &str) -> Result<String, JsValue> {
        let files: Vec<String> = serde_json::from_str(paths).map_err(error)?;
        let fit = self.1.get_or_init(|| review::adapt::Local::fit(&self.0));
        Ok(fit.predict(&self.0, &files).to_string())
    }

    pub fn junit(&self, before: &str, after: Option<String>) -> Result<String, JsValue> {
        review::failure::junit(&self.0, before, after.as_deref())
            .map(|v| v.to_string())
            .map_err(error)
    }

    pub fn diagnose(&self, picks: &str, failed: &str) -> Result<String, JsValue> {
        let picks: Vec<String> = serde_json::from_str(picks).map_err(error)?;
        let failed: Vec<String> = serde_json::from_str(failed).map_err(error)?;
        Ok(review::failure::diagnose(&self.0, &picks, &failed).to_string())
    }

    pub fn replay(&self, commit: usize, hidden: usize) -> Result<String, JsValue> {
        review::replay_trial(&self.0, commit, hidden)
            .map(|v| v.to_string())
            .ok_or_else(|| error("Invalid replay trial"))
    }
}

/// Same hook envelope and MCP result as the native transports.
#[wasm_bindgen]
pub fn agent_payloads(input: &str) -> Result<String, JsValue> {
    let report = serde_json::from_str(input).map_err(error)?;
    Ok(serde_json::json!({
        "hook": review::agent::hook(&report),
        "mcp": review::agent::tool_result(report),
    }).to_string())
}

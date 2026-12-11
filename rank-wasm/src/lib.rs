//! Compile the very same feature extraction, evidence and inference as CLI/MCP.
#![allow(dead_code)]
#[path = "../../src/coupling.rs"]
mod coupling;
#[path = "../../src/review.rs"]
mod review;

use review::{Corpus, Snapshot};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Ranker(Corpus, std::cell::OnceCell<review::adapt::Local>);

fn error(e: impl ToString) -> JsValue {
    JsValue::from_str(&e.to_string())
}

#[wasm_bindgen]
impl Ranker {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<Ranker, JsValue> {
        let data: Snapshot = serde_json::from_str(input).map_err(error)?;
        Ok(Ranker(data.corpus().map_err(error)?,Default::default()))
    }

    pub fn review(&self, paths: &str) -> Result<String, JsValue> {
        let files: Vec<String> = serde_json::from_str(paths).map_err(error)?;
        Ok(review::plan(&self.0, &files).to_string())
    }

    pub fn local(&self, paths: &str) -> Result<String, JsValue> {
        let files: Vec<String> = serde_json::from_str(paths).map_err(error)?;
        let fit = self.1.get_or_init(|| review::adapt::Local::fit(&self.0));
        Ok(fit.predict(&self.0, &files).to_string())
    }

    pub fn replay(&self, commit: usize, hidden: usize) -> Result<String, JsValue> {
        review::replay_trial(&self.0, commit, hidden)
            .map(|v| v.to_string())
            .ok_or_else(|| error("Invalid replay trial"))
    }
}

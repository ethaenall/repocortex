//! Pure-Rust, deterministic, code-aware semantic embedder.
//!
//! No ONNX, no C++, no network, no API keys. Every vector is a 256-dim,
//! L2-normalized `Vec<f32>` built from:
//!
//! 1. identifier-aware tokenization (`camelCase`, `snake_case`, `SCREAMING_CASE`,
//!    `path::segments`, digits split off),
//! 2. word unigrams + adjacent-word bigrams (TF weighted with `1 + ln(tf)`),
//! 3. character 3-grams of every token (sub-word recall: `wal` ~ `walSegment`),
//! 4. signed feature hashing (FNV-1a 64) into 256 buckets,
//! 5. a small synonym table so code jargon and prose meet in the same space
//!    (`fsync` ~ `durability`, `tx` ~ `transaction`, ...).
//!
//! The output is stored in Relate as `vector(..., 256, FLOAT32)` and searched
//! with the native `SEARCH ... IN (VECTOR INDEX ...)` clause.

pub const DIM: usize = 256;

const STOP: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "to", "in", "on", "for", "is", "are", "be", "it", "this",
    "that", "with", "as", "at", "by", "from", "fn", "pub", "self", "mut", "let", "impl", "use",
    "crate", "super", "return", "if", "else", "when", "into", "not", "we", "do", "does", "can",
    "should", "must", "will", "its", "was", "has", "have", "how", "what", "why", "which", "where",
];

/// Domain synonyms: each token on the left also emits the canonical concept
/// on the right, so "fsync ordering" and "durability of the log" share mass.
const SYNONYMS: &[(&str, &str)] = &[
    ("fsync", "durability"),
    ("sync", "durability"),
    ("durable", "durability"),
    ("wal", "log"),
    ("journal", "log"),
    ("tx", "transaction"),
    ("txn", "transaction"),
    ("commit", "transaction"),
    ("rollback", "transaction"),
    ("mvcc", "isolation"),
    ("snapshot", "isolation"),
    ("conflict", "isolation"),
    ("lock", "concurrency"),
    ("mutex", "concurrency"),
    ("thread", "concurrency"),
    ("parallel", "concurrency"),
    ("race", "concurrency"),
    ("parse", "parser"),
    ("parsing", "parser"),
    ("lexer", "parser"),
    ("grammar", "parser"),
    ("plan", "planner"),
    ("planning", "planner"),
    ("optimizer", "planner"),
    ("exec", "executor"),
    ("execute", "executor"),
    ("execution", "executor"),
    ("wasm", "browser"),
    ("wasm32", "browser"),
    ("memory", "allocation"),
    ("alloc", "allocation"),
    ("oom", "allocation"),
    ("heap", "allocation"),
    ("checkpoint", "persistence"),
    ("parquet", "persistence"),
    ("storage", "persistence"),
    ("disk", "persistence"),
    ("vector", "embedding"),
    ("knn", "embedding"),
    ("similarity", "embedding"),
    ("panic", "crash"),
    ("unwrap", "crash"),
    ("err", "error"),
    ("errors", "error"),
    ("bug", "error"),
    ("fail", "error"),
    ("failure", "error"),
    ("bolt", "protocol"),
    ("http", "protocol"),
    ("mcp", "protocol"),
    ("test", "testing"),
    ("tests", "testing"),
    ("flaky", "testing"),
];

/// Split an arbitrary code/prose string into lowercase word tokens.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        // camelCase / PascalCase / digit boundaries
        let chars: Vec<char> = raw.chars().collect();
        let mut cur = String::new();
        for i in 0..chars.len() {
            let c = chars[i];
            let boundary = if i == 0 {
                false
            } else {
                let p = chars[i - 1];
                (p.is_lowercase() && c.is_uppercase())
                    || (p.is_alphabetic() && c.is_ascii_digit())
                    || (p.is_ascii_digit() && c.is_alphabetic())
                    || (p.is_uppercase()
                        && c.is_uppercase()
                        && i + 1 < chars.len()
                        && chars[i + 1].is_lowercase())
            };
            if boundary && !cur.is_empty() {
                out.push(std::mem::take(&mut cur).to_lowercase());
            }
            cur.push(c);
        }
        if !cur.is_empty() {
            out.push(cur.to_lowercase());
        }
    }
    out.retain(|t| t.len() > 1 && !STOP.contains(&t.as_str()));
    out
}

#[inline]
fn fnv1a(bytes: &[u8], seed: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325 ^ seed;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    // final avalanche (splitmix64 finalizer) for better bucket spread
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58476d1ce4e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d049bb133111eb);
    h ^ (h >> 31)
}

#[inline]
fn add_feature(v: &mut [f32; DIM], feature: &str, weight: f32) {
    let h = fnv1a(feature.as_bytes(), 0);
    let idx = (h % DIM as u64) as usize;
    let sign = if (h >> 63) & 1 == 1 { -1.0 } else { 1.0 };
    v[idx] += sign * weight;
}

/// Embed text into a 256-dim L2-normalized vector. Deterministic across runs
/// and platforms. An input with no usable tokens yields a fixed unit vector.
pub fn embed(text: &str) -> Vec<f32> {
    let mut tokens = tokenize(text);
    // expand synonyms
    let mut extra = Vec::new();
    for t in &tokens {
        for (k, v) in SYNONYMS {
            if t == k {
                extra.push((*v).to_string());
            }
        }
    }
    let base_len = tokens.len();
    tokens.extend(extra);

    let mut tf: std::collections::BTreeMap<String, u32> = Default::default();
    for t in &tokens {
        *tf.entry(t.clone()).or_default() += 1;
    }
    let mut v = [0f32; DIM];
    for (tok, n) in &tf {
        let w = 1.0 + (*n as f32).ln();
        add_feature(&mut v, &format!("w:{tok}"), 1.0 * w);
        // character trigrams with boundary markers
        let padded: Vec<char> = format!("^{tok}$").chars().collect();
        if padded.len() >= 3 {
            let grams = padded.len() - 2;
            let gw = 0.6 * w / (grams as f32).sqrt();
            for i in 0..grams {
                let g: String = padded[i..i + 3].iter().collect();
                add_feature(&mut v, &format!("c:{g}"), gw);
            }
        }
    }
    // bigrams over the original (non-synonym) order
    for pair in tokens[..base_len].windows(2) {
        add_feature(&mut v, &format!("b:{}_{}", pair[0], pair[1]), 0.5);
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm <= f32::EPSILON {
        let mut out = vec![0f32; DIM];
        out[0] = 1.0;
        return out;
    }
    v.iter().map(|x| x / norm).collect()
}

/// Cosine similarity of two L2-normalized vectors (dot product).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizes_identifiers() {
        assert_eq!(
            tokenize("parseWalSegment snake_case_name HTTPServer2"),
            vec!["parse", "wal", "segment", "snake", "case", "name", "http", "server"]
        );
    }

    #[test]
    fn normalized_and_deterministic() {
        let a = embed("WAL fsync ordering before commit");
        let b = embed("WAL fsync ordering before commit");
        assert_eq!(a.len(), DIM);
        assert_eq!(a, b);
        let n: f32 = a.iter().map(|x| x * x).sum();
        assert!((n - 1.0).abs() < 1e-4);
    }

    #[test]
    fn semantic_neighbours_rank_higher() {
        let q = embed("durability of the write ahead log");
        let near = embed("fsync the WAL segment before acknowledging a commit");
        let far = embed("render the toolbar button tooltip in the browser");
        assert!(cosine(&q, &near) > cosine(&q, &far));
    }
}

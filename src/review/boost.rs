//! Gradient-boosted regression trees trained with the LambdaRank objective:
//! the second ranker of `review` / `backtest`. Small, dependency-free and
//! deterministic (no bagging, no feature sampling), with a frozen model
//! for inference. See docs/RANKING.md for refitting and numerical differences.
//!
//! Training data: one group per backtest trial, row 0 the hidden file, the other
//! rows sampled candidates. Trees grow leaf-wise on histogram bins (as in
//! LightGBM); gradients are LambdaRank's, truncated at the top
//! [`Params::truncation`] positions and normalised per group.

use serde::{Deserialize, Serialize};

use super::NF;

/// One regression tree. Internal node `k` sends `x` left when
/// `x[feature[k]] <= threshold[k]`; a child `c < 0` is the leaf `!c`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub feature: Vec<u8>,
    pub threshold: Vec<f64>,
    pub left: Vec<i32>,
    pub right: Vec<i32>,
    pub leaf: Vec<f64>,
}

impl Tree {
    pub fn eval(&self, x: &[f64]) -> f64 {
        if self.feature.is_empty() {
            return self.leaf.first().copied().unwrap_or(0.0);
        }
        let mut k = 0usize;
        loop {
            let c = if x[self.feature[k] as usize] <= self.threshold[k] { self.left[k] } else { self.right[k] };
            if c < 0 {
                return self.leaf[!c as usize];
            }
            k = c as usize;
        }
    }
}

/// Training knobs. The defaults are what the shipped model uses.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Params {
    pub rounds: usize,
    pub learning_rate: f64,
    pub num_leaves: usize,
    pub min_data_in_leaf: usize,
    pub min_hessian_in_leaf: f64,
    /// LambdaRank looks at pairs with one member in the current top `truncation`.
    pub truncation: usize,
    pub max_bin: usize,
}

impl Default for Params {
    fn default() -> Self {
        Params { rounds: 200, learning_rate: 0.05, num_leaves: 15, min_data_in_leaf: 200, min_hessian_in_leaf: 1e-3, truncation: 20, max_bin: 255 }
    }
}

/// A trained ranker: the sum of the trees' outputs. `scale` turns that score
/// into a softmax "chance" (fitted out-of-fold, see `review::fit`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Model {
    pub features: Vec<String>,
    pub params: Params,
    pub scale: f64,
    pub trees: Vec<Tree>,
}

impl Model {
    pub fn score(&self, x: &[f64]) -> f64 {
        self.trees.iter().map(|t| t.eval(x)).sum()
    }
}

/// Bin upper bounds of one feature: midpoints between distinct values, or
/// quantiles of the values when there are too many distinct ones.
fn thresholds(mut v: Vec<f64>, max_bin: usize) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut distinct = v.clone();
    distinct.dedup();
    if distinct.len() <= max_bin {
        return distinct.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
    }
    let mut t: Vec<f64> = (1..max_bin).map(|k| v[k * v.len() / max_bin]).collect();
    t.dedup();
    if t.last() == distinct.last() {
        t.pop();
    }
    t
}

#[derive(Clone, Copy)]
struct Split {
    gain: f64,
    feature: usize,
    bin: usize,
}

struct Leaf {
    rows: Vec<u32>,
    hist: Vec<[f64; 3]>,
    /// internal node whose child pointer leads here, and which side
    parent: Option<(usize, bool)>,
    best: Option<Split>,
}

/// Train on `groups` (row 0 of each = the relevant item). Deterministic.
pub fn train(groups: &[Vec<[f64; NF]>], p: &Params) -> Vec<Tree> {
    let mut x: Vec<[f64; NF]> = Vec::new();
    let mut bounds = vec![0usize];
    for g in groups.iter().filter(|g| g.len() >= 2) {
        x.extend_from_slice(g);
        bounds.push(x.len());
    }
    let n = x.len();
    let th: Vec<Vec<f64>> = (0..NF).map(|f| thresholds(x.iter().map(|r| r[f]).collect(), p.max_bin)).collect();
    let nb = p.max_bin;
    let bins: Vec<Vec<u8>> = (0..NF).map(|f| x.iter().map(|r| th[f].partition_point(|&t| t < r[f]) as u8).collect()).collect();
    let mut score = vec![0.0f64; n];
    let (mut grad, mut hess) = (vec![0.0f64; n], vec![0.0f64; n]);
    let mut trees = Vec::with_capacity(p.rounds);
    for _ in 0..p.rounds {
        for w in bounds.windows(2) {
            lambdas(&score[w[0]..w[1]], &mut grad[w[0]..w[1]], &mut hess[w[0]..w[1]], p.truncation);
        }
        let hist_of = |rows: &[u32]| -> Vec<[f64; 3]> {
            let mut h = vec![[0.0; 3]; NF * nb];
            for (f, col) in bins.iter().enumerate() {
                let hf = &mut h[f * nb..(f + 1) * nb];
                for &r in rows {
                    let e = &mut hf[col[r as usize] as usize];
                    e[0] += grad[r as usize];
                    e[1] += hess[r as usize];
                    e[2] += 1.0;
                }
            }
            h
        };
        let best_split = |h: &[[f64; 3]]| -> Option<Split> {
            let tot = h[..nb].iter().fold([0.0; 3], |a, e| [a[0] + e[0], a[1] + e[1], a[2] + e[2]]);
            let parent = tot[0] * tot[0] / (tot[1] + 1e-15);
            let mut best: Option<Split> = None;
            for f in 0..NF {
                let mut l = [0.0; 3];
                for b in 0..th[f].len() {
                    let e = h[f * nb + b];
                    l = [l[0] + e[0], l[1] + e[1], l[2] + e[2]];
                    let r = [tot[0] - l[0], tot[1] - l[1], tot[2] - l[2]];
                    if l[2] < p.min_data_in_leaf as f64 || r[2] < p.min_data_in_leaf as f64 || l[1] < p.min_hessian_in_leaf || r[1] < p.min_hessian_in_leaf {
                        continue;
                    }
                    let gain = l[0] * l[0] / (l[1] + 1e-15) + r[0] * r[0] / (r[1] + 1e-15) - parent;
                    if gain > 1e-12 && best.is_none_or(|s| gain > s.gain) {
                        best = Some(Split { gain, feature: f, bin: b });
                    }
                }
            }
            best
        };
        let all: Vec<u32> = (0..n as u32).collect();
        let h0 = hist_of(&all);
        let b0 = best_split(&h0);
        let mut leaves = vec![Leaf { rows: all, hist: h0, parent: None, best: b0 }];
        let mut t = Tree::default();
        while leaves.len() < p.num_leaves {
            let Some((li, s)) = leaves.iter().enumerate().filter_map(|(i, l)| l.best.map(|s| (i, s))).fold(None, |acc: Option<(usize, Split)>, (i, s)| match acc {
                Some((_, b)) if b.gain >= s.gain => acc,
                _ => Some((i, s)),
            }) else {
                break;
            };
            let node = t.feature.len();
            t.feature.push(s.feature as u8);
            t.threshold.push(th[s.feature][s.bin]);
            let new_leaf = leaves.len();
            t.left.push(!(li as i32));
            t.right.push(!(new_leaf as i32));
            if let Some((pn, is_left)) = leaves[li].parent {
                if is_left {
                    t.left[pn] = node as i32;
                } else {
                    t.right[pn] = node as i32;
                }
            }
            let col = &bins[s.feature];
            let rows = std::mem::take(&mut leaves[li].rows);
            let (lr, rr): (Vec<u32>, Vec<u32>) = rows.into_iter().partition(|&r| col[r as usize] as usize <= s.bin);
            let parent_hist = std::mem::take(&mut leaves[li].hist);
            let (small, large_is_left) = if lr.len() <= rr.len() { (hist_of(&lr), false) } else { (hist_of(&rr), true) };
            let large: Vec<[f64; 3]> = parent_hist.iter().zip(&small).map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]]).collect();
            let (lh, rh) = if large_is_left { (large, small) } else { (small, large) };
            let (lb, rb) = (best_split(&lh), best_split(&rh));
            leaves[li] = Leaf { rows: lr, hist: lh, parent: Some((node, true)), best: lb };
            leaves.push(Leaf { rows: rr, hist: rh, parent: Some((node, false)), best: rb });
        }
        for l in &leaves {
            let (g, h) = l.rows.iter().fold((0.0, 0.0), |a, &r| (a.0 + grad[r as usize], a.1 + hess[r as usize]));
            let v = -g / (h + 1e-15) * p.learning_rate;
            t.leaf.push(v);
            for &r in &l.rows {
                score[r as usize] += v;
            }
        }
        trees.push(t);
    }
    trees
}

/// LambdaRank gradients of one group whose row 0 is the only relevant item
/// (NDCG gain, pairs with one member in the top `trunc`, |Δscore|-normalised,
/// then scaled by log2(1 + Σλ) / Σλ, as LightGBM's `lambdarank`).
fn lambdas(s: &[f64], g: &mut [f64], h: &mut [f64], trunc: usize) {
    g.fill(0.0);
    h.fill(0.0);
    let n = s.len();
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| s[b].total_cmp(&s[a]).then(a.cmp(&b)));
    let rp = idx.iter().position(|&i| i == 0).unwrap_or(0);
    let (best, worst) = (s[idx[0]], s[idx[n - 1]]);
    let disc = |i: usize| 1.0 / (2.0 + i as f64).log2();
    let mut sum = 0.0;
    for (rj, &j) in idx.iter().enumerate() {
        if j == 0 || rp.min(rj) >= trunc {
            continue;
        }
        let ds = s[0] - s[j];
        let mut dn = (disc(rp) - disc(rj)).abs();
        if best != worst {
            dn /= 0.01 + ds.abs();
        }
        let rho = 1.0 / (1.0 + ds.exp());
        let (lam, hes) = (-rho * dn, rho * (1.0 - rho) * dn);
        g[0] += lam;
        h[0] += hes;
        g[j] -= lam;
        h[j] += hes;
        sum -= 2.0 * lam;
    }
    if sum > 0.0 {
        let f = (1.0 + sum).log2() / sum;
        g.iter_mut().for_each(|v| *v *= f);
        h.iter_mut().for_each(|v| *v *= f);
    }
}

/// The softmax scale `a` maximising Σ log softmax(a · score)[row 0] (Newton, 1-D).
pub fn fit_scale(groups: &[Vec<f64>]) -> f64 {
    let mut a = 1.0f64;
    for _ in 0..50 {
        let (mut d1, mut d2) = (0.0, 0.0);
        for s in groups.iter().filter(|s| s.len() >= 2) {
            let m = s.iter().fold(f64::NEG_INFINITY, |m, &v| m.max(a * v));
            let e: Vec<f64> = s.iter().map(|&v| (a * v - m).exp()).collect();
            let z: f64 = e.iter().sum();
            let mean: f64 = s.iter().zip(&e).map(|(v, w)| v * w).sum::<f64>() / z;
            let var: f64 = s.iter().zip(&e).map(|(v, w)| (v - mean).powi(2) * w).sum::<f64>() / z;
            d1 += s[0] - mean;
            d2 -= var;
        }
        if d2 >= 0.0 {
            break;
        }
        let step = -d1 / d2;
        a = (a + step).clamp(0.01, 100.0);
        if step.abs() < 1e-9 {
            break;
        }
    }
    a
}

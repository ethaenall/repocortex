//! A small conditional model learned afresh from one graph. No repository
//! identifiers, labels from the proposed diff, or external training service.
use super::*;

const N: usize = 24;
type Features = [f64; N];
const NAMES: [&str; N] = [
    "co-change",
    "two-hop history",
    "recent activity",
    "import walk",
    "imports",
    "reverse imports",
    "import degree",
    "calls",
    "shared name",
    "topic overlap",
    "test pair",
    "nearby path",
    "same component",
    "similar commits",
    "conditional frequency",
    "co-change breadth",
    "same directory",
    "last touch",
    "shared history",
    "file activity",
    "recent joint work",
    "common change size",
    "same extension",
    "test file",
];
pub struct Local {
    weights: Features,
    pub samples: usize,
    pub commits: usize,
}
fn features(c: &Corpus, h: &History, given: &[usize], e: &Candidate) -> Features {
    let mut x = [0.; N];
    x[..NF].copy_from_slice(&e.x);
    let n = given.len() as f64;
    let f = e.file;
    x[0] = libm::log1p(e.cochange * 4.);
    x[1] = x[1].min(3.);
    x[3] = x[3].min(1.);
    x[8] = libm::log1p(x[8]);
    x[18] = libm::log1p(e.commits as f64);
    x[19] = libm::log1p(h.churn(f) as f64);
    let mut recent = 0.;
    let mut size = 0.;
    for &i in &h.touched[f] {
        let paths = &c.commits[i as usize].1;
        if !eligible(paths) {
            continue;
        }
        let overlap = paths.iter().filter(|p| given.contains(p)).count();
        if overlap > 0 {
            recent += libm::exp(-((h.learned - i as usize) as f64) / 30.) * (overlap as f64 / n);
        }
        size += ((paths.len() as f64) / (n + 1.)).min((n + 1.) / (paths.len() as f64));
    }
    x[20] = libm::log1p(recent * 3.);
    x[21] = size / h.churn(f).max(1) as f64;
    x[22] = given
        .iter()
        .filter(|&&g| c.paths[g].rsplit('.').next() == c.paths[f].rsplit('.').next())
        .count() as f64
        / n;
    x[23] = c.meta[f].test as u8 as f64;
    x
}
fn product(a: &Features, b: &Features) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
impl Local {
    pub fn fit(c: &Corpus) -> Self {
        // At most four targets per change, evenly spread over the sorted paths.
        // Keep fitting work bounded even when there are thousands of files.
        let limit = if c.paths.len() > 800 { 16 } else { 64 };
        let ids = window_commits(c, &[(0, limit)]).pop().unwrap();
        let mut examples = Vec::new();
        let mut commits = 0;
        let mut h = History::new(c);
        for (i, (_, files)) in c.commits.iter().enumerate() {
            if ids.binary_search_by(|v| i.cmp(v)).is_ok() {
                let before = examples.len();
                let take = files.len().min(4);
                for j in 0..take {
                    let hidden = files[j * files.len() / take];
                    let given: Vec<_> = files.iter().copied().filter(|&f| f != hidden).collect();
                    let mut choices = candidates(c, &h, &given);
                    let Some(idx) = choices.iter().position(|e| e.file == hidden) else {
                        continue;
                    };
                    if choices.len() < 2 {
                        continue;
                    }
                    choices.swap(0, idx);
                    if choices.len() > 100 {
                        choices[1..].select_nth_unstable_by(99, |a, b| {
                            b.cochange
                                .total_cmp(&a.cochange)
                                .then(b.import_links.cmp(&a.import_links))
                                .then(b.x[2].total_cmp(&a.x[2]))
                                .then(a.file.cmp(&b.file))
                        });
                        choices.truncate(100);
                    }
                    examples.push(
                        choices
                            .iter()
                            .map(|e| features(c, &h, &given, e))
                            .collect::<Vec<_>>(),
                    );
                }
                if examples.len() > before {
                    commits += 1;
                }
            }
            h.learn(files);
        }
        // L2-regularized softmax, one positive per change. Score alternatives
        // against each other rather than predicting an independent probability.
        let samples = examples.len();
        let mut weights = [0.; N];
        if samples >= 12 {
            for step in 0..36 {
                let mut grad = [0.; N];
                for row in &examples {
                    let mut scores: Vec<_> = row.iter().map(|x| product(&weights, x)).collect();
                    let best = scores.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let mut sum = 0.;
                    for s in &mut scores {
                        *s = libm::exp(*s - best);
                        sum += *s;
                    }
                    for (i, x) in row.iter().enumerate() {
                        let delta = (i == 0) as u8 as f64 - scores[i] / sum;
                        for k in 0..N {
                            grad[k] += x[k] * delta
                        }
                    }
                }
                for k in 0..N {
                    weights[k] += (grad[k] / samples as f64 - 0.04 * weights[k])
                        * (0.45 / (1. + 0.04 * step as f64));
                }
            }
        }
        Self {
            weights,
            samples,
            commits,
        }
    }
    pub fn predict(&self, c: &Corpus, files: &[String]) -> Json {
        let mut given: Vec<_> = files.iter().filter_map(|p| c.file(p)).collect();
        given.sort_unstable();
        given.dedup();
        let h = History::full(c);
        let ranked = if given.is_empty() {
            vec![]
        } else {
            rank(c, &h, &given)
        };
        self.rerank(c, &h, &given, &ranked)
    }

    pub(super) fn rerank(
        &self,
        c: &Corpus,
        h: &History,
        given: &[usize],
        ranked: &[Candidate],
    ) -> Json {
        let mut scored: Vec<_> = ranked
            .iter()
            .enumerate()
            .map(|(index, e)| {
                let x = features(c, h, given, e);
                let score = if self.samples < 12 {
                    e.score
                } else {
                    0.4 * e.score + product(&self.weights, &x)
                };
                (score, index, e, x)
            })
            .collect();
        scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let rows:Vec<_>=scored.iter().take(5).map(|(_,index,e,x)|{
        let mut terms:Vec<_>=(0..N).map(|k|(k,self.weights[k]*x[k])).filter(|(_,v)|*v>0.05).collect();
        terms.sort_by(|a,b|b.1.total_cmp(&a.1));
        let drivers:Vec<_>=terms.iter().take(3).map(|(k,_)|NAMES[*k]).collect();
        json!({"file":c.paths[e.file],"rank":index+1,"drivers":drivers,"why":reasons(e),
            "without_history_rank":null,"import_links":e.import_links,"call_links":e.call_links,
            "hidden":is_hidden(e),"commits":e.commits,"evidence":planning::evidence(c,h,given,e.file)})
    }).collect();
        json!({"samples":self.samples,"commits":self.commits,"fitted":self.samples>=12,"top":rows})
    }
}

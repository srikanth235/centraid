//! TEMPERATURE AND TOP-P SAMPLING, for rollouts (#1171, M7). The phone decodes greedily and never calls this: a
//! generation with `temperature == 0.0` takes the engine's greedy path unchanged. A rollout asks for `temperature > 0`
//! and the engine picks with [`pick`] from the tokens the grammar (if any) allows.
//!
//! Pure and engine-free so it is built, linted and tested without llama.cpp.

/// A small seeded generator (splitmix64): the same seed gives the same decodes, which is what makes a rollout
/// reproducible. Not for anything that needs to be unpredictable.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        // 53 random bits: the mantissa of an f64
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// How many of the best tokens the nucleus is cut from. The mass beyond 256 tokens of a model this size is noise, and
/// sorting a 248K vocabulary at every token is not free.
pub const POOL: usize = 256;

/// The softmax probability of the token at `best`, and the denominator relative to it. A logit more
/// than 40 below `best` adds under `e^-40`, too little over a whole vocabulary to move the `f32`.
pub fn prob_and_denom(logits: &[f32], best: f32) -> (f32, f64) {
    let mut denom = 0.0f64;
    for &logit in logits {
        let below = logit - best;
        if logit.is_finite() && below >= -40.0 {
            denom += f64::from(below).exp();
        }
    }
    let prob = if denom > 0.0 && denom.is_finite() {
        (1.0 / denom) as f32
    } else {
        1.0
    };
    (prob, denom)
}

/// Pick one of `candidates` (`(id, logit)`, disallowed tokens already left out): softmax at `temperature`, keep the
/// smallest set of best tokens whose probability reaches `top_p` (`>= 1.0` keeps all of the pool), draw one.
/// Returns the id, or `None` when there is no candidate. `temperature <= 0` is the greedy pick (the first of equals).
pub fn pick(
    candidates: &[(usize, f32)],
    temperature: f32,
    top_p: f32,
    rng: &mut Rng,
) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    let mut pool: Vec<(usize, f32)> = candidates.to_vec();
    let by_logit = |a: &(usize, f32), b: &(usize, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
    if pool.len() > POOL {
        pool.select_nth_unstable_by(POOL - 1, by_logit);
        pool.truncate(POOL);
    }
    pool.sort_unstable_by(by_logit);
    if temperature <= 0.0 {
        return pool.first().map(|c| c.0);
    }
    let best = pool[0].1;
    let mut weights: Vec<f64> = pool
        .iter()
        .map(|c| f64::from((c.1 - best) / temperature).exp())
        .collect();
    let total: f64 = weights.iter().sum();
    weights.iter_mut().for_each(|w| *w /= total);
    let mut keep = pool.len();
    if top_p < 1.0 {
        let mut mass = 0.0;
        for (i, w) in weights.iter().enumerate() {
            mass += w;
            if mass >= f64::from(top_p) {
                keep = i + 1;
                break;
            }
        }
    }
    let kept: f64 = weights[..keep].iter().sum();
    let mut draw = rng.unit() * kept;
    for (c, w) in pool[..keep].iter().zip(&weights) {
        if draw < *w {
            return Some(c.0);
        }
        draw -= w;
    }
    Some(pool[keep - 1].0)
}

/// One candidate token with its raw logit and softmax probability.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoredToken {
    pub id: usize,
    pub logit: f32,
    pub prob: f32,
}

/// Computes numerically stable softmax probabilities over `candidates` and returns the top `k`.
#[must_use]
pub fn top_k_probs(candidates: &[(usize, f32)], k: usize) -> Vec<ScoredToken> {
    if candidates.is_empty() || k == 0 {
        return Vec::new();
    }
    let max_logit = candidates
        .iter()
        .map(|(_, l)| *l)
        .fold(f32::NEG_INFINITY, f32::max);
    if !max_logit.is_finite() {
        return Vec::new();
    }
    let mut denom = 0.0f64;
    for &(_, logit) in candidates {
        if logit.is_finite() {
            denom += f64::from(logit - max_logit).exp();
        }
    }
    if denom <= 0.0 || !denom.is_finite() {
        return Vec::new();
    }
    let mut pool: Vec<(usize, f32)> = candidates
        .iter()
        .copied()
        .filter(|(_, l)| l.is_finite())
        .collect();
    let by_logit = |a: &(usize, f32), b: &(usize, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
    let take = k.min(pool.len());
    if take < pool.len() {
        pool.select_nth_unstable_by(take - 1, by_logit);
        pool.truncate(take);
    }
    pool.sort_unstable_by(by_logit);
    pool.into_iter()
        .map(|(id, logit)| ScoredToken {
            id,
            logit,
            prob: (f64::from(logit - max_logit).exp() / denom) as f32,
        })
        .collect()
}

#[cfg(any(feature = "engine", test))]
pub(crate) fn top_k_logits(logits: &[f32], k: usize) -> Vec<(usize, f32)> {
    if k == 0 || logits.is_empty() {
        return Vec::new();
    }
    let find_worst = |items: &[(usize, f32)]| -> usize {
        let mut worst_pos = 0;
        for (pos, &(idx, val)) in items.iter().enumerate().skip(1) {
            let (w_idx, w_val) = items[worst_pos];
            if val < w_val || (val == w_val && idx > w_idx) {
                worst_pos = pos;
            }
        }
        worst_pos
    };
    let mut top = Vec::with_capacity(k.min(logits.len()));
    let mut worst_pos = 0;
    for (idx, &val) in logits.iter().enumerate() {
        if !val.is_finite() {
            continue;
        }
        if top.len() < k {
            top.push((idx, val));
            if top.len() == k {
                worst_pos = find_worst(&top);
            }
        } else {
            let (w_idx, w_val) = top[worst_pos];
            if val > w_val || (val == w_val && idx < w_idx) {
                top[worst_pos] = (idx, val);
                worst_pos = find_worst(&top);
            }
        }
    }
    top.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    top
}

/// Greedy argmax over `logits`, blocking any next token that would repeat an existing
/// `ngram_size`-token span in `history`. Falls back to plain argmax if every finite token is banned.
#[must_use]
pub fn best_without_ngram_repeat(
    logits: &[f32],
    history: &[i32],
    ngram_size: usize,
) -> Option<(usize, f32)> {
    let mut banned = Vec::new();
    if ngram_size >= 2 && history.len() >= ngram_size - 1 {
        let prefix = &history[history.len() - (ngram_size - 1)..];
        for win in history.windows(ngram_size) {
            if &win[..ngram_size - 1] == prefix
                && let Ok(idx) = usize::try_from(win[ngram_size - 1])
                && idx < logits.len()
                && !banned.contains(&idx)
            {
                banned.push(idx);
            }
        }
    }

    let mut fallback: Option<(usize, f32)> = None;
    let mut best: Option<(usize, f32)> = None;
    for (id, &raw) in logits.iter().enumerate() {
        if !raw.is_finite() {
            continue;
        }
        if fallback.is_none_or(|(_, b)| raw > b) {
            fallback = Some((id, raw));
        }
        if !banned.is_empty() && banned.contains(&id) {
            continue;
        }
        if best.is_none_or(|(_, b)| raw > b) {
            best = Some((id, raw));
        }
    }
    best.or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> Vec<(usize, f32)> {
        vec![(7, 1.0), (3, 5.0), (9, 4.9), (1, -2.0)]
    }

    #[test]
    fn zero_temperature_is_the_best_token() {
        assert_eq!(pick(&tokens(), 0.0, 1.0, &mut Rng::new(1)), Some(3));
        assert_eq!(pick(&[], 0.0, 1.0, &mut Rng::new(1)), None);
    }

    #[test]
    fn a_seed_repeats_and_seeds_differ() {
        let run = |seed| {
            let mut rng = Rng::new(seed);
            (0..64)
                .map(|_| pick(&tokens(), 1.0, 1.0, &mut rng).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(run(5), run(5));
        assert_ne!(run(5), run(6));
    }

    #[test]
    fn top_p_cuts_the_tail() {
        // 3 and 9 hold nearly all the mass; a nucleus of 0.9 never reaches 7 or 1
        let mut rng = Rng::new(11);
        for _ in 0..500 {
            let id = pick(&tokens(), 1.0, 0.9, &mut rng).unwrap();
            assert!(id == 3 || id == 9, "{id}");
        }
    }

    #[test]
    fn a_low_temperature_is_nearly_greedy_and_a_high_one_spreads() {
        let count = |temperature| {
            let mut rng = Rng::new(2);
            (0..400)
                .filter(|_| pick(&tokens(), temperature, 1.0, &mut rng) == Some(3))
                .count()
        };
        assert_eq!(count(0.01), 400);
        assert!(count(3.0) < 300);
    }

    #[test]
    fn a_long_list_is_cut_to_the_pool() {
        let many: Vec<(usize, f32)> = (0..2000).map(|i| (i, -(i as f32))).collect();
        let mut rng = Rng::new(3);
        for _ in 0..50 {
            assert!(pick(&many, 2.0, 1.0, &mut rng).unwrap() < POOL);
        }
    }

    #[test]
    fn top_k_logits_orders_descending_breaks_ties_and_skips_non_finite() {
        let logits = [
            1.0,
            f32::NAN,
            3.0,
            f32::NEG_INFINITY,
            3.0,
            2.5,
            f32::INFINITY,
            -4.0,
        ];
        assert_eq!(top_k_logits(&logits, 0), Vec::<(usize, f32)>::new());
        assert_eq!(top_k_logits(&[], 4), Vec::<(usize, f32)>::new());
        assert_eq!(top_k_logits(&logits, 3), vec![(2, 3.0), (4, 3.0), (5, 2.5)]);
        assert_eq!(
            top_k_logits(&logits, 10),
            vec![(2, 3.0), (4, 3.0), (5, 2.5), (0, 1.0), (7, -4.0)]
        );
    }

    #[test]
    fn ngram_repeat_blocker_preserves_unlooped_topic_words_and_blocks_exact_loops() {
        let logits = [f32::NAN, 3.0, 2.8, f32::INFINITY, 2.5];
        // Normal reuse of token 1 without forming a repeated 4-gram receives zero penalty.
        assert_eq!(
            best_without_ngram_repeat(&logits, &[1, 2, 3, 4], 4),
            Some((1, 3.0))
        );
        // Repeating 4-gram [1, 2, 4, 1] blocks `1` when history ends with [1, 2, 4].
        assert_eq!(
            best_without_ngram_repeat(&logits, &[1, 2, 4, 1, 99, 1, 2, 4], 4),
            Some((2, 2.8))
        );
        // Fallback if all finite tokens are banned returns plain argmax.
        let tiny = [5.0, 2.0];
        assert_eq!(
            best_without_ngram_repeat(&tiny, &[0, 0, 1, 0, 0, 1], 4),
            Some((1, 2.0))
        );
        assert_eq!(
            best_without_ngram_repeat(&tiny, &[0, 1, 0, 0, 1, 1, 0, 1], 4),
            Some((0, 5.0))
        );
    }

    #[test]
    fn leaving_out_negligible_logits_changes_no_probability() {
        let mut logits = vec![
            12.5,
            11.0,
            -3.0,
            -27.4,
            -27.6,
            -80.0,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NAN,
        ];
        logits.extend((0..50_000).map(|i| -30.0 - (i % 97) as f32));
        let finite = || logits.iter().copied().filter(|l| l.is_finite());
        for best in [12.5_f32, 11.0, -3.0] {
            let full: f64 = finite().map(|l| f64::from(l - best).exp()).sum();
            let (prob, denom) = prob_and_denom(&logits, best);
            assert_eq!(prob, (1.0 / full) as f32);
            assert!((denom - full).abs() <= full * 1e-10);
        }
    }
}

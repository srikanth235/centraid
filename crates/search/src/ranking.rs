use centraid_ontology::text::{fold_like_index, search_index_words};

pub const WEIGHTS: [f64; 8] = [8.0, 6.0, 3.0, 1.0, 0.6, 3.0, 0.75, 0.5];

pub struct Features<'a> {
    pub title: &'a str,
    pub facets: &'a str,
    pub words: &'a [String],
    pub folded_query: &'a str,
    pub text_relevance: f64,
    pub sort_at: i64,
    pub newest: i64,
    pub flags: i64,
    pub kind: &'a str,
    pub corrected: bool,
}

pub fn score(features: &Features<'_>) -> i64 {
    let Features {
        title,
        facets,
        words,
        folded_query,
        text_relevance,
        sort_at,
        newest,
        flags,
        kind,
        corrected,
    } = *features;
    let title_words = search_index_words(title);
    let facet_words = search_index_words(facets);
    let exact = words.iter().all(|w| title_words.contains(w));
    let folded = fold_like_index(title);
    let mut score = if exact && !corrected { WEIGHTS[0] } else { 0.0 };
    if !corrected && folded.starts_with(folded_query) {
        score += WEIGHTS[1];
    }
    if !corrected && folded.contains(folded_query) {
        score += WEIGHTS[2];
    }
    for word in words {
        if title_words.contains(word) || facet_words.contains(word) {
            score += if corrected { 0.4 } else { WEIGHTS[3] };
        } else if title_words
            .iter()
            .chain(&facet_words)
            .any(|w| w.starts_with(word))
        {
            score += WEIGHTS[4];
        }
    }
    score += WEIGHTS[5] * text_relevance.clamp(0.0, 1.0);
    let age_days = (newest.saturating_sub(sort_at).max(0) as f64) / 86_400_000.0;
    score += WEIGHTS[6] / (1.0 + age_days.ln_1p());
    if flags & 4 != 0 {
        score += WEIGHTS[7];
    }
    score += if flags & 1 != 0 || kind == "person" {
        1.0
    } else if kind == "note" {
        0.5
    } else {
        0.0
    };
    (score * 1_000_000.0).round() as i64
}

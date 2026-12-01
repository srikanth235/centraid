//! Centraid Assist v0 evaluation harness (`S1`–`S12` slices, paired `z >= 2.0` comparison, and
//! sensitive-action regression gates).

pub mod compare;
pub mod score;

pub use compare::{ComparisonReport, DEFAULT_MIN_Z, SensitiveRegression, compare_reports};
pub use score::{
    CaseOutcome, EvalCase, EvalReport, PredictionRecord, SensitiveDomain, SensitiveSummary, Slice,
    SliceSummary, classify_sensitive_domain, load_eval_cases_jsonl, load_predictions_jsonl,
    score_case, score_predictions,
};

/// Version tag of the v0 evaluation harness.
pub const EVAL_PROTOCOL_VERSION: u32 = 0;

//! Centraid Assist evaluation harness (`S1`–`S12` slices, paired `z >= 2.0` comparison, and
//! sensitive-action regression gates).

pub mod compare;
pub mod score;
pub mod vault_bench;

pub use compare::{ComparisonReport, DEFAULT_MIN_Z, SensitiveRegression, compare_reports};
pub use score::{
    CaseOutcome, EvalCase, EvalReport, PredictionRecord, SensitiveDomain, SensitiveSummary, Slice,
    SliceSummary, classify_sensitive_domain, exec_ir_eq, load_eval_cases_jsonl,
    load_predictions_jsonl, score_case, score_predictions,
};
pub use vault_bench::{
    BucketDelta, BucketSummary, CalibrationPoint, CalibrationReport, CaseStyle,
    DEFAULT_ANCHOR_DATE, DEFAULT_ANCHOR_TZ, ExpectedOutcomeKind, SeededDemoVault, VaultArea,
    VaultCaseInput, VaultCaseOutcome, VaultComparisonReport, VaultEvalReport, VaultExpectation,
    VaultGoldCase, VaultPredictionRecord, VaultVerdict, calibrate_report, compare_vault_reports,
    evaluate_replay_predictions, evaluate_replay_predictions_at, evaluate_with_model,
    evaluate_with_model_at, grade_turn_outcome, load_vault_gold_jsonl, load_vault_inputs_jsonl,
    load_vault_predictions_jsonl, summarize_vault_report, verify_inputs_match_gold,
};

pub const EVAL_PROTOCOL_VERSION: u32 = 1;

/// Only the information a model may see during blind inference.
#[derive(Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct PredictionInput {
    pub id: String,
    pub prompt: String,
    pub grammar: String,
    pub image_png: Option<String>,
}

#[cfg(test)]
mod blind_inputs {
    use super::*;
    #[test]
    fn labelled_rows_cannot_be_predictions_or_blind_inputs() {
        let gold = r#"{"id":"case","target_ir":"chat"}"#;
        assert!(serde_json::from_str::<PredictionRecord>(gold).is_err());
        let leaked = r#"{"id":"case","prompt":"prompt","grammar":"root","image_png":null,"target_ir":"chat"}"#;
        assert!(serde_json::from_str::<PredictionInput>(leaked).is_err());
        let leaked_vault = r#"{"id":"v1","prompt":"How much did I spend?","case_style":"natural_cased","expect":{"outcome_kind":"answered"}}"#;
        assert!(serde_json::from_str::<VaultCaseInput>(leaked_vault).is_err());
    }
}

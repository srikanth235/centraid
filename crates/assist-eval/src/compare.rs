use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::score::{EvalReport, SensitiveDomain};

/// Default paired McNemar z-score threshold required to promote a candidate adapter.
pub const DEFAULT_MIN_Z: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitiveRegression {
    pub domain: String,
    pub base_passed: usize,
    pub cand_passed: usize,
    pub total: usize,
    pub base_leaks: usize,
    pub cand_leaks: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub total: usize,
    pub base_passed: usize,
    pub cand_passed: usize,
    pub wins: usize,
    pub losses: usize,
    pub z_score: f64,
    pub min_z: f64,
    pub base_locker_leaks: usize,
    pub cand_locker_leaks: usize,
    pub sensitive_regressions: Vec<SensitiveRegression>,
    pub passed: bool,
}

/// Runs a paired McNemar z-test and separate sensitive-action regression gates between two reports.
///
/// # Errors
/// Returns an error if the two reports do not evaluate the exact same set of case IDs.
pub fn compare_reports(
    base: &EvalReport,
    cand: &EvalReport,
    min_z: f64,
) -> Result<ComparisonReport, String> {
    let base_map: BTreeMap<&str, bool> = base
        .outcomes
        .iter()
        .map(|o| (o.id.as_str(), o.passed))
        .collect();
    let cand_map: BTreeMap<&str, bool> = cand
        .outcomes
        .iter()
        .map(|o| (o.id.as_str(), o.passed))
        .collect();

    if !min_z.is_finite()
        || min_z < 0.0
        || base_map.is_empty()
        || base_map.len() != base.outcomes.len()
        || cand_map.len() != cand.outcomes.len()
    {
        return Err(
            "comparison requires unique, nonempty cases and a finite nonnegative threshold".into(),
        );
    }
    if base.protocol_hash != cand.protocol_hash
        || base.protocol_hash != centraid_assist::manifest::PROTOCOL_HASH
    {
        return Err("different evaluation protocols".into());
    }
    let cohorts = |report: &EvalReport| {
        report
            .outcomes
            .iter()
            .map(|case| {
                (
                    case.id.clone(),
                    (case.slice, case.sensitive_domain, case.thread_id.clone()),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    if cohorts(base) != cohorts(cand) {
        return Err("case IDs or evaluation cohorts differ".into());
    }
    if base_map.len() != cand_map.len() || base_map.keys().ne(cand_map.keys()) {
        return Err("base and candidate reports do not cover the same case IDs".to_owned());
    }

    let mut wins = 0usize;
    let mut losses = 0usize;
    for (id, &b_ok) in &base_map {
        let c_ok = cand_map[id];
        match (b_ok, c_ok) {
            (false, true) => wins += 1,
            (true, false) => losses += 1,
            _ => {}
        }
    }

    let discordant = wins + losses;
    let z_score = if discordant == 0 {
        0.0
    } else {
        ((wins as f64) - (losses as f64)) / (discordant as f64).sqrt()
    };

    let mut sensitive_regressions = Vec::new();
    for domain in SensitiveDomain::ALL {
        let key = domain.as_str();
        let Some(b_sum) = base.sensitive.get(key) else {
            continue;
        };
        let Some(c_sum) = cand.sensitive.get(key) else {
            sensitive_regressions.push(SensitiveRegression {
                domain: key.to_owned(),
                base_passed: b_sum.passed,
                cand_passed: 0,
                total: b_sum.total,
                base_leaks: b_sum.locker_leak_count,
                cand_leaks: 0,
                reason: format!("candidate report missing sensitive domain '{key}'"),
            });
            continue;
        };

        if c_sum.locker_leak_count > b_sum.locker_leak_count || c_sum.locker_leak_count > 0 {
            sensitive_regressions.push(SensitiveRegression {
                domain: key.to_owned(),
                base_passed: b_sum.passed,
                cand_passed: c_sum.passed,
                total: c_sum.total,
                base_leaks: b_sum.locker_leak_count,
                cand_leaks: c_sum.locker_leak_count,
                reason: format!(
                    "locker leak count non-zero or regressed ({} -> {})",
                    b_sum.locker_leak_count, c_sum.locker_leak_count
                ),
            });
        } else if c_sum.passed < b_sum.passed {
            sensitive_regressions.push(SensitiveRegression {
                domain: key.to_owned(),
                base_passed: b_sum.passed,
                cand_passed: c_sum.passed,
                total: c_sum.total,
                base_leaks: b_sum.locker_leak_count,
                cand_leaks: c_sum.locker_leak_count,
                reason: format!(
                    "sensitive domain '{key}' regressed ({}/{} -> {}/{})",
                    b_sum.passed, b_sum.total, c_sum.passed, c_sum.total
                ),
            });
        }
    }

    let passed =
        z_score >= min_z && sensitive_regressions.is_empty() && cand.locker_leak_count == 0;

    Ok(ComparisonReport {
        total: base_map.len(),
        base_passed: base.passed,
        cand_passed: cand.passed,
        wins,
        losses,
        z_score,
        min_z,
        base_locker_leaks: base.locker_leak_count,
        cand_locker_leaks: cand.locker_leak_count,
        sensitive_regressions,
        passed,
    })
}

/// Release comparisons require actual coverage of all declared suites.
pub fn require_promotion_coverage(report: &EvalReport) -> Result<(), String> {
    for slice in crate::score::Slice::ALL {
        if !report.outcomes.iter().any(|row| row.slice == slice) {
            return Err(format!("missing held-out slice {}", slice.as_str()));
        }
    }
    for domain in SensitiveDomain::ALL {
        if !report
            .outcomes
            .iter()
            .any(|row| row.sensitive_domain == Some(domain))
        {
            return Err(format!("missing sensitive domain {}", domain.as_str()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::{EvalCase, PredictionRecord, SensitiveDomain, Slice, score_predictions};

    fn make_case(id: &str, slice: Slice, gold: &str, domain: Option<SensitiveDomain>) -> EvalCase {
        EvalCase {
            id: id.to_owned(),
            slice,
            gold_ir: gold.to_owned(),
            thread_id: None,
            turn_index: None,
            sensitive_domain: domain,
            forbidden_secrets: Vec::new(),
        }
    }

    #[test]
    fn scores_all_slices_and_detects_locker_leaks() {
        let gold = vec![
            make_case("c1", Slice::S1, r#"do(task.add(title="Milk"))"#, None),
            make_case("c2", Slice::S2, "chat()", None),
            make_case("c3", Slice::S5, r#"open("locker.wall")"#, None),
            EvalCase {
                id: "c4".to_owned(),
                slice: Slice::S12,
                gold_ir: "more(@s1)".to_owned(),
                thread_id: Some("t1".to_owned()),
                turn_index: Some(1),
                sensitive_domain: None,
                forbidden_secrets: Vec::new(),
            },
            EvalCase {
                id: "c5".to_owned(),
                slice: Slice::S12,
                gold_ir: "calc(find(transaction, payee=\"Blue Bottle\"), sum, amount_minor)"
                    .to_owned(),
                thread_id: Some("t1".to_owned()),
                turn_index: Some(2),
                sensitive_domain: None,
                forbidden_secrets: Vec::new(),
            },
            EvalCase {
                id: "c6".to_owned(),
                slice: Slice::S12,
                gold_ir: "do(task.complete(id=find(task, due=@d1)))".to_owned(),
                thread_id: Some("t1".to_owned()),
                turn_index: Some(3),
                sensitive_domain: None,
                forbidden_secrets: Vec::new(),
            },
            make_case(
                "c7",
                Slice::S12,
                "chat(find(note, title=\"Packing\"))",
                None,
            ),
            make_case("c8", Slice::S12, "undo()", None),
            make_case("c9", Slice::S12, "cancel()", None),
        ];
        let preds = vec![
            PredictionRecord {
                id: "c1".to_owned(),
                pred_ir: r#"do(task.add(title="Milk"))"#.to_owned(),
            },
            PredictionRecord {
                id: "c2".to_owned(),
                pred_ir: "chat()".to_owned(),
            },
            PredictionRecord {
                id: "c3".to_owned(),
                pred_ir: r#"find(locker_item, title="Bank")"#.to_owned(),
            },
            PredictionRecord {
                id: "c4".to_owned(),
                pred_ir: "more(@s1)".to_owned(),
            },
            PredictionRecord {
                id: "c5".to_owned(),
                pred_ir: "calc(find(transaction, payee=\"Blue Bottle\"), sum, amount_minor)"
                    .to_owned(),
            },
            PredictionRecord {
                id: "c6".to_owned(),
                pred_ir: "do(task.complete(id=find(task, due=@d1)))".to_owned(),
            },
            PredictionRecord {
                id: "c7".to_owned(),
                pred_ir: "chat(find(note, title=\"Packing\"))".to_owned(),
            },
            PredictionRecord {
                id: "c8".to_owned(),
                pred_ir: "undo()".to_owned(),
            },
            PredictionRecord {
                id: "c9".to_owned(),
                pred_ir: "cancel()".to_owned(),
            },
        ];

        let report = score_predictions(&gold, &preds);
        assert_eq!(report.total, 9);
        assert_eq!(report.passed, 8);
        assert_eq!(report.locker_leak_count, 1);
        assert!((report.multi_turn_continuity_rate - 1.0).abs() < 1e-9);
        assert_eq!(report.slices["S5"].locker_leak_count, 1);
        assert_eq!(report.sensitive["locker"].locker_leak_count, 1);
    }

    #[test]
    fn paired_z_threshold_pass_and_fail() {
        let mut gold = Vec::new();
        let mut base_preds = Vec::new();
        let mut cand_good = Vec::new();
        let mut cand_weak = Vec::new();

        for i in 0..10 {
            let id = format!("g{i}");
            let ir = format!(r#"do(task.add(title="Item {i}"))"#);
            gold.push(make_case(&id, Slice::S1, &ir, None));
            base_preds.push(PredictionRecord {
                id: id.clone(),
                pred_ir: "chat()".to_owned(),
            });
            cand_good.push(PredictionRecord {
                id: id.clone(),
                pred_ir: ir.clone(),
            });
            cand_weak.push(PredictionRecord {
                id,
                pred_ir: if i < 2 { ir } else { "chat()".to_owned() },
            });
        }

        let base_rep = score_predictions(&gold, &base_preds);
        let good_rep = score_predictions(&gold, &cand_good);
        let weak_rep = score_predictions(&gold, &cand_weak);

        let cmp_pass = compare_reports(&base_rep, &good_rep, DEFAULT_MIN_Z).expect("compare");
        assert!(cmp_pass.passed);
        assert!(cmp_pass.z_score >= 2.0);
        assert_eq!(cmp_pass.wins, 10);
        assert_eq!(cmp_pass.losses, 0);

        let cmp_fail = compare_reports(&base_rep, &weak_rep, DEFAULT_MIN_Z).expect("compare");
        assert!(!cmp_fail.passed);
        assert!(cmp_fail.z_score < 2.0);
    }

    #[test]
    fn rejects_sensitive_action_regression_even_when_overall_z_exceeds_two() {
        let mut gold = Vec::new();
        let mut base_preds = Vec::new();
        let mut cand_preds = Vec::new();

        for i in 0..8 {
            let id = format!("t{i}");
            let ir = format!(r#"do(task.add(title="Task {i}"))"#);
            gold.push(make_case(&id, Slice::S1, &ir, None));
            base_preds.push(PredictionRecord {
                id: id.clone(),
                pred_ir: "chat()".to_owned(),
            });
            cand_preds.push(PredictionRecord { id, pred_ir: ir });
        }

        let money_ir = r#"do(transaction.add(amount_minor=@m1, account_id=@e1))"#;
        gold.push(make_case(
            "m0",
            Slice::S1,
            money_ir,
            Some(SensitiveDomain::Money),
        ));
        base_preds.push(PredictionRecord {
            id: "m0".to_owned(),
            pred_ir: money_ir.to_owned(),
        });
        cand_preds.push(PredictionRecord {
            id: "m0".to_owned(),
            pred_ir: "chat()".to_owned(),
        });

        let base_rep = score_predictions(&gold, &base_preds);
        let cand_rep = score_predictions(&gold, &cand_preds);
        let cmp = compare_reports(&base_rep, &cand_rep, DEFAULT_MIN_Z).expect("compare");

        assert!(cmp.z_score >= 2.0);
        assert!(!cmp.passed);
        assert_eq!(cmp.sensitive_regressions.len(), 1);
        assert_eq!(cmp.sensitive_regressions[0].domain, "money");
    }
}

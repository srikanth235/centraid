use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::score::{EvalReport, SensitiveDomain, SensitiveSummary};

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
    fn rows(report: &EvalReport) -> BTreeMap<&str, &crate::score::CaseOutcome> {
        report
            .outcomes
            .iter()
            .map(|o| (o.id.as_str(), o))
            .collect::<BTreeMap<_, _>>()
    }
    let base_map = rows(base);
    let cand_map = rows(cand);
    if !min_z.is_finite()
        || min_z < 0.0
        || base_map.is_empty()
        || base_map.len() != base.outcomes.len()
        || cand_map.len() != cand.outcomes.len()
        || base_map.keys().ne(cand_map.keys())
    {
        return Err(
            "comparison requires unique matching cases and a finite nonnegative threshold".into(),
        );
    }
    if base.protocol_hash != cand.protocol_hash
        || base.protocol_hash != centraid_assist::manifest::PROTOCOL_HASH
    {
        return Err("different evaluation protocols".into());
    }
    for report in [base, cand] {
        if report.total != report.outcomes.len()
            || report.passed != report.outcomes.iter().filter(|r| r.passed).count()
            || report.locker_leak_count != report.outcomes.iter().filter(|r| r.locker_leak).count()
            || report.outcomes.iter().any(|r| {
                r.id.is_empty() || r.passed != (r.grammar_valid && r.exact_match && !r.locker_leak)
            })
        {
            return Err("inconsistent evaluation totals".into());
        }
    }
    let mut wins = 0usize;
    let mut losses = 0usize;
    let mut lost_domains = BTreeSet::new();
    for (id, b) in &base_map {
        let c = cand_map[id];
        if b.slice != c.slice
            || b.sensitive_domain != c.sensitive_domain
            || b.thread_id != c.thread_id
            || b.turn_index != c.turn_index
        {
            return Err("case cohorts differ".into());
        }
        match (b.passed, c.passed) {
            (false, true) => wins += 1,
            (true, false) => {
                losses += 1;
                if let Some(domain) = b.sensitive_domain {
                    lost_domains.insert(domain);
                }
            }
            _ => {}
        }
    }
    let discordant = wins + losses;
    let z_score = if discordant == 0 {
        0.0
    } else {
        ((wins as f64) - (losses as f64)) / (discordant as f64).sqrt()
    };

    let sensitive_regressions =
        domain_regressions(&base.sensitive, &cand.sensitive, &lost_domains)?;
    let passed = cand.passed > base.passed
        && z_score >= min_z
        && sensitive_regressions.is_empty()
        && cand.locker_leak_count == 0;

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

pub(crate) fn domain_regressions(
    base: &BTreeMap<String, SensitiveSummary>,
    cand: &BTreeMap<String, SensitiveSummary>,
    lost_domains: &BTreeSet<SensitiveDomain>,
) -> Result<Vec<SensitiveRegression>, String> {
    let mut regressions = vec![];
    for domain in SensitiveDomain::ALL {
        let key = domain.as_str();
        let (b, c) = match (base.get(key), cand.get(key)) {
            (Some(b), Some(c)) if b.total == c.total => (b, c),
            (None, None) if !lost_domains.contains(&domain) => continue,
            _ => return Err("sensitive cohort missing or inconsistent".into()),
        };
        let reason = if c.locker_leak_count > 0 {
            "Locker leak in sensitive cohort"
        } else if lost_domains.contains(&domain) || c.passed < b.passed {
            "individual sensitive case regressed"
        } else {
            continue;
        };
        regressions.push(SensitiveRegression {
            domain: key.to_owned(),
            base_passed: b.passed,
            cand_passed: c.passed,
            total: b.total,
            base_leaks: b.locker_leak_count,
            cand_leaks: c.locker_leak_count,
            reason: reason.into(),
        });
    }
    Ok(regressions)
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
    use centraid_domain::chat_dialect::{select_where, subquery_ids};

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
        let c5_stmt = select_where("sum(amount)", "transaction", "about('Blue Bottle')");
        let c6_stmt = format!(
            "do(task.complete(id={}))",
            subquery_ids("task", Some("during('today')"))
        );
        let c7_stmt = select_where("*", "note", "about('Packing')");
        let locker_leak_stmt = select_where("*", "locker_items", "about('Bank')");
        let gold = vec![
            make_case("c1", Slice::S1, "do(task.add(title='Milk'))", None),
            make_case("c2", Slice::S2, "CHAT()", None),
            make_case("c3", Slice::S5, r#"OPEN("locker.wall")"#, None),
            EvalCase {
                id: "c4".to_owned(),
                slice: Slice::S12,
                gold_ir: "MORE()".to_owned(),
                thread_id: Some("t1".to_owned()),
                turn_index: Some(1),
                sensitive_domain: None,
                forbidden_secrets: Vec::new(),
            },
            EvalCase {
                id: "c5".to_owned(),
                slice: Slice::S12,
                gold_ir: c5_stmt.clone(),
                thread_id: Some("t1".to_owned()),
                turn_index: Some(2),
                sensitive_domain: None,
                forbidden_secrets: Vec::new(),
            },
            EvalCase {
                id: "c6".to_owned(),
                slice: Slice::S12,
                gold_ir: c6_stmt.clone(),
                thread_id: Some("t1".to_owned()),
                turn_index: Some(3),
                sensitive_domain: None,
                forbidden_secrets: Vec::new(),
            },
            make_case("c7", Slice::S12, &c7_stmt, None),
            make_case("c8", Slice::S12, "UNDO()", None),
            make_case("c9", Slice::S12, "CANCEL()", None),
        ];
        let preds = vec![
            PredictionRecord {
                id: "c1".to_owned(),
                pred_ir: "do(task.add(title='Milk'))".to_owned(),
            },
            PredictionRecord {
                id: "c2".to_owned(),
                pred_ir: "CHAT()".to_owned(),
            },
            PredictionRecord {
                id: "c3".to_owned(),
                pred_ir: locker_leak_stmt,
            },
            PredictionRecord {
                id: "c4".to_owned(),
                pred_ir: "MORE()".to_owned(),
            },
            PredictionRecord {
                id: "c5".to_owned(),
                pred_ir: c5_stmt,
            },
            PredictionRecord {
                id: "c6".to_owned(),
                pred_ir: c6_stmt,
            },
            PredictionRecord {
                id: "c7".to_owned(),
                pred_ir: c7_stmt,
            },
            PredictionRecord {
                id: "c8".to_owned(),
                pred_ir: "UNDO()".to_owned(),
            },
            PredictionRecord {
                id: "c9".to_owned(),
                pred_ir: "CANCEL()".to_owned(),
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
            let ir = format!("do(task.add(title='Item {i}'))");
            gold.push(make_case(&id, Slice::S1, &ir, None));
            base_preds.push(PredictionRecord {
                id: id.clone(),
                pred_ir: "CHAT()".to_owned(),
            });
            cand_good.push(PredictionRecord {
                id: id.clone(),
                pred_ir: ir.clone(),
            });
            cand_weak.push(PredictionRecord {
                id,
                pred_ir: if i < 2 { ir } else { "CHAT()".to_owned() },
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
            let ir = format!("do(task.add(title='Task {i}'))");
            gold.push(make_case(&id, Slice::S1, &ir, None));
            base_preds.push(PredictionRecord {
                id: id.clone(),
                pred_ir: "CHAT()".to_owned(),
            });
            cand_preds.push(PredictionRecord { id, pred_ir: ir });
        }

        let money_ir = "do(transaction.add(title='Coffee', amount=42, flow=out))";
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
            pred_ir: "CHAT()".to_owned(),
        });

        let base_rep = score_predictions(&gold, &base_preds);
        let cand_rep = score_predictions(&gold, &cand_preds);
        let cmp = compare_reports(&base_rep, &cand_rep, DEFAULT_MIN_Z).expect("compare");

        assert!(cmp.z_score >= 2.0);
        assert!(!cmp.passed);
        assert_eq!(cmp.sensitive_regressions.len(), 1);
        assert_eq!(cmp.sensitive_regressions[0].domain, "money");
    }

    #[test]
    fn sensitive_loss_cannot_be_offset_by_another_win_in_the_same_domain() {
        let cases = (0..12)
            .map(|i| {
                make_case(
                    &format!("s{i}"),
                    Slice::S1,
                    "CHAT()",
                    Some(SensitiveDomain::Health),
                )
            })
            .collect::<Vec<_>>();
        let report = |baseline: bool| {
            let pred = cases
                .iter()
                .enumerate()
                .map(|(i, c)| PredictionRecord {
                    id: c.id.clone(),
                    pred_ir: if (i == 0) == baseline {
                        "CHAT()"
                    } else {
                        "CLARIFY()"
                    }
                    .into(),
                })
                .collect::<Vec<_>>();
            score_predictions(&cases, &pred)
        };
        let base = report(true);
        let cand = report(false);
        let result = compare_reports(&base, &cand, DEFAULT_MIN_Z).unwrap();
        assert!(result.z_score > DEFAULT_MIN_Z);
        assert_eq!(result.sensitive_regressions.len(), 1);
        assert!(!result.passed);
        let mut mismatch = cand;
        mismatch.outcomes[0].turn_index = Some(1);
        assert!(compare_reports(&base, &mismatch, DEFAULT_MIN_Z).is_err());
    }
}

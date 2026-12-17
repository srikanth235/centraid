# Integrate and verify

1. Collect each report, its revision, the interface it consumed and the files it changed. Apply the [review checklist](review.md) to the actual diff.
2. Integrate producers before consumers. Ask the responsible session to fix an incorrect interface or behaviour. When two edits overlap, preserve unrelated changes and use the owning contract to reconcile intent. Escalate an unresolved product choice to [the owner](owner.md).
3. Regenerate shared files from the integrated sources once. Compare both callers and fixtures with the resulting wire or schema. Resolve conflicts at the source.
4. Re-run the [affected checks](../land/verification.md) and matching gate on the combined revision. A prior passing result covers only its own revision. Record checks still owed to a device or CI.
5. Match every row to evidence and a delivered result. Update the [issue](issue.md) when authorised. Include open decisions, missing proof and any deferred row in the [final report](../land/report.md).

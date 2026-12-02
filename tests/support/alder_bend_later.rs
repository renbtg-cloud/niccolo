use super::*;

pub(super) async fn replay_renewal_summary(
    audit: &Audit,
    baseline: &Analysis,
    police: &Case,
    pickup: &Analysis,
) -> Analysis {
    let case = &audit.case;
    let summary = case
        .node(
            "PROPOSITION",
            "The renewal package attributes a recommendation to renew to Ruth.",
            "Ruth receives the administrative package that members were given.",
        )
        .await;
    case.source(
        summary,
        "Renewal package circulated to members",
        "County contract office",
        "Audit recommends renewing the Vale contract. Source: Ruth Bell's email.",
    )
    .await;
    let publication = case
        .node(
            "FINDING",
            "The circulated packet presents a recommendation to renew.",
            "The finding concerns the text circulated to members.",
        )
        .await;
    let preliminary = case
        .node(
            "HYPOTHESIS",
            "Ruth recommended proceeding with renewal on the present record.",
            "A preliminary interpretation based on the package's summary of her recommendation.",
        )
        .await;
    let published = case
        .support(
            publication,
            &[summary],
            "Read the assertion in the distributed packet.",
        )
        .await;
    let tentative = case
        .support(
            preliminary,
            &[summary],
            "The packet attributes the recommendation to Ruth.",
        )
        .await;
    let circulated = case.analyze(Some(baseline.id)).await;
    circulated.check_added_routes(baseline, &[published, tentative]);

    const EMAIL: &str = "Keep the renewal on the agenda. Withhold my recommendation on renewal until we have a completion record for the quarry charge.";
    let original = case
        .node("PROPOSITION", "Ruth's sent email asks to keep the item on the agenda and withhold her recommendation.",
            "Ruth made the original sent email available for comparison with the packet.")
        .await;
    let email = case.record_passage(original, "EMAIL", "Ruth's sent email about renewal", json!({
        "representation_type":"HUMAN_TRANSCRIPTION","producer_type":"USER",
        "producer_label":"Ruth Bell","content":EMAIL,"completeness_status":"PARTIAL",
        "production_method":"Ruth supplied the paragraph from her own sent email for the audit file.",
        "scope_locator":"Paragraph on the agenda and the quarry completion condition"
    })).await;
    let condition = case
        .node(
            "FINDING",
            "Ruth's email withholds her recommendation pending a quarry completion record.",
            "Ruth separates scheduling the item from her recommendation on renewal.",
        )
        .await;
    let mismatch = case
        .node("FINDING", "The packet omits Ruth's condition and attributes a recommendation she withheld in the email.",
            "Compare the text of the renewal summary with the cited paragraph.")
        .await;
    let condition_route = case
        .support(
            condition,
            &[original],
            "Cite Ruth's wording in her sent email.",
        )
        .await;
    let mismatch_route = case
        .support(
            mismatch,
            &[summary, original],
            "Use both passages to establish the difference.",
        )
        .await;
    let suspension = case.decide(tentative, "SUSPEND", None, &[summary, original],
        "The attributed recommendation in the packet conflicts with the paragraph it summarizes.").await;
    let reviewed = case.analyze(Some(circulated.id)).await;
    for route in [
        published,
        condition_route,
        mismatch_route,
        audit.billed_route,
    ] {
        reviewed.check_route(route, None);
    }
    reviewed.check_route(tentative, Some(suspension));
    assert_eq!(reviewed.received(email).unwrap()["content"], EMAIL);
    assert!(baseline.received(email).is_none());
    assert!(circulated.received(email).is_none());
    circulated.check_archive(case).await;
    police.expect_missing(&email.path()).await;
    pickup.check_archive(police).await;
    let workbench = case.get("epistemic/workbench").await;
    assert_eq!(
        case_row(&workbench, "nodes", "object_id", audit.execution_gap)["kind"],
        "INFORMATION_GAP"
    );
    reviewed
}

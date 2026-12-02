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

pub(super) async fn replay_parking_camera(police: &Case, pickup: &Analysis) -> Analysis {
    const AVAILABLE: &str = "2026-12-07";
    let desk = police
        .node(
            "PROPOSITION",
            "The parking desk shutter drops in the clip.",
            "The observer locates the end of the closing round in the camera view.",
        )
        .await;
    let boarding = police
        .node(
            "PROPOSITION",
            "A person enters the rear of a dark station wagon in the clip.",
            "The observer describes the visible boarding at the outer gate.",
        )
        .await;
    let clip = police.record_passage(boarding, "VIDEO", "Retained parking camera interval",
        json!({
            "representation_type":"HUMAN_DESCRIPTION","producer_type":"THIRD_PARTY_HUMAN",
            "producer_label":"College camera custodian",
            "production_method":"The custodian viewed the retained interval and volunteered this description to Owen.",
            "scope_locator":"Outer gate and parking desk, from shutter closure through boarding",
            "content":"First Inez lowers the shutter. Later a person enters the back of a dark station wagon beside the gate. I could not see the person's face or read a plate.",
            "completeness_status":"PARTIAL",
            "limitations":"The crossing, face, plate and the departure of Sam's car are outside the observed scope. The clock overlay has not been checked."
        })).await;
    police.attach(desk, clip.representation).await;
    let time_source = Passage {
        object: desk,
        ..clip
    };
    let order = Uuid::new_v4();
    police.create(&format!("epistemic/chronology/order-reports/{order}"), json!({
        "earlier":time_source.anchor(),"later":clip.anchor(),"source":clip.anchor(),"available_on":AVAILABLE
    })).await;
    for (cutoff, expected) in [
        ("2026-12-06", "UNDETERMINED"),
        (AVAILABLE, "LEFT_BEFORE_RIGHT"),
    ] {
        let comparison = police.post("epistemic/chronology/compare", json!({
            "left":time_source.anchor(),"right":clip.anchor(),"report_ids":[order],"known_through":cutoff
        }), StatusCode::OK).await;
        assert_eq!(comparison["order"], expected);
    }
    let event = police.node("FINDING", "The custodian saw someone enter a station wagon after the parking desk closed.",
        "The visible order is within one excerpt. The passenger, driver and plate remain unidentified.").await;
    let observed = police
        .support(
            event,
            &[desk, boarding],
            "Use the observed sequence within the one clip.",
        )
        .await;
    let analysis = police.analyze(Some(pickup.id)).await;
    analysis.check_added_routes(pickup, &[observed]);
    let supplied = analysis.received(clip).unwrap();
    assert_eq!(supplied["producer_label"], "College camera custodian");
    assert_eq!(supplied["artifact_was_parsed"], false);
    assert!(pickup.received(clip).is_none());
    pickup.check_archive(police).await;
    analysis
}

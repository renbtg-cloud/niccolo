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

pub(super) async fn replay_excluded_tip(police: &Case, camera: &Analysis) -> Analysis {
    let tip = police.node("PROPOSITION", "An unsigned cover note attributes the wagon to the Vale fleet.",
        "Owen received a cover note referring to a fleet roster export. Only the cover note's lead is entered.").await;
    police.source(tip, "Intake note about the unverified fleet tip", "Owen Pike",
        "The sender claims that a roster export identifies the vehicle as part of Vale's fleet. The export is held out of the case material.").await;
    let attribution = police
        .node(
            "HYPOTHESIS",
            "The wagon seen by the gate might belong to the Vale fleet.",
            "A provisional lead drawn from an unsigned tip about an externally held export.",
        )
        .await;
    let tip_route = police
        .support(
            attribution,
            &[tip],
            "Record the proposed lead while awaiting the scope review.",
        )
        .await;
    let triage = police.analyze(Some(camera.id)).await;
    triage.check_added_routes(camera, &[tip_route]);

    let rule = police.node("PROPOSITION", "The college release covers the selected camera interval and excludes the fleet roster.",
        "Review the signed scope of the campus disclosure.").await;
    police.source(rule, "Campus disclosure scope", "College records office",
        "The release covers the selected parking camera interval. No fleet roster or roster-derived vehicle identification was released to the inquiry.").await;
    let ruling = police.node("PROPOSITION", "The disclosure supervisor excludes the unapproved export and its attribution from use in linking the wagon to Vale.",
        "The supervisor confirmed that the attachment came from an internal roster export outside the approved release.").await;
    police.source(ruling, "Supervisor's case-file scope decision", "Disclosure supervisor",
        "Keep the intake and decision history. Exclude the roster export and the identification derived from it from the investigative basis. The released camera excerpt may still be used.").await;
    let owen = police.actor("Owen Pike").await;
    let supervisor = police.actor("Disclosure supervisor").await;
    let authorization = Uuid::new_v4();
    let recorded = police.create(&format!("epistemic/normative-assessments/{authorization}"), json!({
        "subject_actor_id":owen,"issuer_actor_id":supervisor,
        "action_object_id":tip,"norm_object_id":rule,"dimension":"AUTHORIZATION",
        "judgment":"NOT_INDICATED","context":"Review of the fleet-roster tip for the disappearance inquiry",
        "temporal_scope":"The college disclosure and the supervisor's review",
        "rationale":"The roster attribution was outside the selected release. The supervisor excluded it from this inquiry."
    })).await;
    assert_eq!(recorded["assessment"]["event_id"], json!(authorization));
    let suspended = police.decide(tip_route, "SUSPEND", None, &[rule, ruling],
        "Follow the supervisor's scoped decision. Keep the authorized camera observation available.").await;
    let analysis = police.analyze(Some(triage.id)).await;
    analysis.check_route(tip_route, Some(suspended));
    let routes = analysis.support["routes"].as_array().unwrap();
    assert_eq!(
        routes.len(),
        camera.support["routes"].as_array().unwrap().len() + 1
    );
    assert!(
        camera.support["routes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|route| routes.contains(route))
    );
    triage.check_archive(police).await;
    analysis
}

pub(super) async fn replay_driver_and_welfare_check(police: &Case, prior: &Analysis) -> Analysis {
    let driver = police.node("PROPOSITION", "Marta says she drove Daniel away from the outer gate in her own dark station wagon.",
        "Marta responds directly to a request for witnesses who stopped by the outer gate. Owen interviews her separately.").await;
    police.source(driver, "Marta's voluntary interview", "Marta Solis",
        "I stopped in my own dark station wagon after the desk shut. Daniel asked me for a lift and got into the back. He asked for time to make contact himself.").await;
    let account = police
        .node(
            "FINDING",
            "Marta reported picking Daniel up in her station wagon.",
            "Her account gives a named witness to a possible explanation of the observed boarding.",
        )
        .await;
    let driver_route = police
        .support(account, &[driver], "Attribute the pickup account to Marta.")
        .await;
    let driver_review = police.analyze(Some(prior.id)).await;
    driver_review.check_added_routes(prior, &[driver_route]);

    let statement = police.node("PROPOSITION", "Daniel tells Owen he asked Marta for a lift and left voluntarily in her car.",
        "Daniel describes the departure during a separate conversation, without hearing Marta's statement first.").await;
    let daniel = police.source(statement, "Daniel's limited interview about the departure", "Daniel Price",
        "I asked Marta for the ride at the outer gate and took the back seat in her wagon. I left by choice. You may tell them I have been located and am safe.").await;
    let check = police.node("PROPOSITION", "Owen met Daniel in person and confirmed his identity and welfare at the time of the meeting.",
        "The retained record is limited to the fact of contact and the welfare check.").await;
    let welfare = police.source(check, "Owen's limited welfare check record", "Owen Pike",
        "Met Daniel and confirmed his identity. He is safe as of this contact. He permitted a status update. Location and unrelated details are outside the retained account.").await;
    let ride = police
        .node(
            "FINDING",
            "Marta and Daniel both describe her picking him up at the outer gate.",
            "Separate accounts by both participants agree on the driver, vehicle and boarding.",
        )
        .await;
    let current = police
        .node(
            "FINDING",
            "Owen confirmed contact with Daniel and his welfare at the meeting.",
            "This finding is limited to the in-person contact.",
        )
        .await;
    let choice = police
        .node(
            "FINDING",
            "Daniel said that he left by choice.",
            "Daniel states his own decision to leave in the limited interview.",
        )
        .await;
    let corroboration = police
        .support(
            ride,
            &[driver, statement],
            "Use the two participant accounts collected individually.",
        )
        .await;
    let verified_contact = police
        .support(current, &[check], "Use Owen's first-hand welfare check.")
        .await;
    let stated_choice = police
        .support(
            choice,
            &[statement],
            "Use Daniel's account of his own decision.",
        )
        .await;
    let analysis = police.analyze(Some(driver_review.id)).await;
    analysis.check_added_routes(
        &driver_review,
        &[corroboration, verified_contact, stated_choice],
    );
    assert!(driver_review.received(daniel).is_none());
    assert!(driver_review.received(welfare).is_none());
    assert!(analysis.received(daniel).is_some());
    assert!(analysis.received(welfare).is_some());
    driver_review.check_archive(police).await;
    analysis
}

pub(super) async fn replay_quarry_completion(
    audit: &Audit,
    renewal: &Analysis,
    police: &Case,
    welfare: &Analysis,
) -> Analysis {
    let case = &audit.case;
    let arrival = case
        .node(
            "PROPOSITION",
            "The quarry gate book logs unit 07 arriving for work order Q-41.",
            "Ruth receives the dated entry from the quarry records office.",
        )
        .await;
    case.source(arrival, "Quarry gate book, November 17", "Quarry records office",
        "November 17, 20:24. Vale unit 07 signed in. Job Q-41, collect disabled pump cart from the quarry.").await;
    let recorded_arrival = case
        .node(
            "FINDING",
            "The gate book records an arrival for the quarry removal.",
            "The scope of the book entry is sign-in.",
        )
        .await;
    let arrival_route = case
        .support(
            recorded_arrival,
            &[arrival],
            "Cite the arrival entry as a gate record.",
        )
        .await;
    let gate_review = case.analyze(Some(renewal.id)).await;
    gate_review.check_added_routes(renewal, &[arrival_route]);

    let mapping = case
        .node(
            "PROPOSITION",
            "The county order register links the quarry invoice line to work order Q-41.",
            "Ruth matches the contractor, date, site and line in the register.",
        )
        .await;
    case.source(mapping, "County work order register", "County contract office",
        "Q-41 is the Vale removal of the disabled pump cart at the quarry on November 17. This order corresponds to the Vale invoice line marked quarry, unit 07.").await;
    let accepted = case.node("PROPOSITION", "The separate receiving yard signed for the disabled pump cart from the quarry under Q-41.",
        "The custodian supplied the receiving copy kept at the yard, separate from the contractor's paperwork.").await;
    let receipt = case.source(accepted, "Signed copy retained at the receiving yard", "Receiving yard custodian",
        "November 17, 20:52. Received the disabled pump cart from the quarry, Q-41. Cart placed in service cage. Signed by the yard receiver.").await;
    let completed = case.node("FINDING", "The removal corresponding to the billed quarry work order was performed.",
        "The county order identifies the billed service and the receiving record documents delivery for that order.").await;
    let delivery = case
        .support(
            completed,
            &[mapping, accepted],
            "Reconcile the work order with the yard's own receiving record.",
        )
        .await;
    let discrepancy = case.node("FINDING", "The yard acceptance is recorded at a different time from the invoice line.",
        "The invoice says 20:00 and the receiving record says 20:52. The relationship between the clock fields requires review.").await;
    let timing = case
        .support(
            discrepancy,
            &[audit.invoice, accepted],
            "Preserve the two recorded times and the context of each field.",
        )
        .await;
    let analysis = case.analyze(Some(gate_review.id)).await;
    analysis.check_added_routes(&gate_review, &[delivery, timing]);
    analysis.check_route(audit.billed_route, None);
    for route in [
        audit.old_sighting_route,
        audit.call_route,
        audit.exclusive_route,
    ] {
        let row = case_row(
            &analysis.support,
            "routes",
            "grounding_set_id",
            route.grounding_set_id,
        );
        assert!(row["suspended_by_decision_id"].is_string());
    }
    assert!(gate_review.received(receipt).is_none());
    assert!(analysis.received(receipt).is_some());
    gate_review.check_archive(case).await;
    police.expect_missing(&receipt.path()).await;
    welfare.check_archive(police).await;
    analysis
}

pub(super) async fn replay_final_decisions(
    police: &Case,
    welfare: &Analysis,
    audit: &Case,
    quarry: &Analysis,
) {
    let correction = audit.node("PROPOSITION", "The contract office circulated a correction to the renewal summary.",
        "The signed correction distinguishes Ruth's original position from the later Q-41 findings.").await;
    let notice = audit.source(correction, "Circulated correction to the renewal packet", "County contract office",
        "Ruth asked that the renewal stay on the agenda and withheld a recommendation at the time. Q-41 was later matched to a receiving record. Refer the invoice time field for clarification.").await;
    let updated = audit.node("FINDING", "The contract office corrected the account of Ruth's recommendation.",
        "The correction records what the office told members and the separate later evidence of delivery.").await;
    let corrected = audit
        .support(
            updated,
            &[correction],
            "Cite the correction as a later institutional action.",
        )
        .await;
    let corrected_packet = audit.analyze(Some(quarry.id)).await;
    corrected_packet.check_added_routes(quarry, &[corrected]);
    assert!(quarry.received(notice).is_none());
    assert!(corrected_packet.received(notice).is_some());
    police.expect_missing(&notice.path()).await;

    record_closure(police, welfare, Closure {
        subject: "Daniel's whereabouts review",
        question: "Can Owen close the missing-person review after direct contact?",
        selection: "Close the whereabouts review and limit any status update to located and safe as of contact.",
        basis: "Owen verified Daniel's identity and welfare in person. Daniel consented to a limited status update.",
        unknowns: "Daniel's unrelated private circumstances and the identity of the tow truck driver.",
        reopen: "Credible new information contradicting the welfare check or indicating coercion or danger.",
    }).await;
    record_closure(audit, &corrected_packet, Closure {
        subject: "Whether the Q-41 removal occurred",
        question: "Can Ruth close the review of whether the billed service occurred?",
        selection: "Close the occurrence question and keep the invoice time and equipment use on separate follow-up.",
        basis: "The county work order matches the charge to the signed yard acceptance. Members also received the correction.",
        unknowns: "The reason for the time discrepancy, the actual driver and the equipment used for each part of the job.",
        reopen: "An authenticated correction to the matched work order or the receiving record.",
    }).await;
    welfare.check_archive(police).await;
    quarry.check_archive(audit).await;
    corrected_packet.check_archive(audit).await;
}

struct Closure {
    subject: &'static str,
    question: &'static str,
    selection: &'static str,
    basis: &'static str,
    unknowns: &'static str,
    reopen: &'static str,
}

async fn record_closure(case: &Case, analysis: &Analysis, closure: Closure) {
    let decision = Uuid::new_v4();
    let option = Uuid::new_v4();
    let root = format!("analysis-snapshots/{}/decision-points", analysis.id);
    let path = format!("{root}/{decision}");
    case.create(
        &path,
        json!({"question":closure.question,"context_note":closure.basis}),
    )
    .await;
    case.create(
        &format!("{path}/options/{option}"),
        json!({"ordinal":1,"text":closure.selection}),
    )
    .await;
    let readiness = case.create(&format!("{path}/readiness/{}", Uuid::new_v4()), json!({
        "subject_label":closure.subject,"readiness":"READY","rationale":closure.basis,
        "unresolved_unknowns":closure.unknowns,
        "reversal_conditions":[{"condition_id":Uuid::new_v4(),"condition_text":closure.reopen,"impact":"MAY_REVERSE"}]
    })).await;
    assert_eq!(readiness["readiness"], "READY");
    assert_eq!(readiness["human_owns_decision"], true);
    assert_eq!(
        readiness["reversal_conditions"][0]["condition_text"],
        closure.reopen
    );
    let before = case.get(&root).await;
    let before = case_row(&before, "decisions", "decision_id", decision);
    assert_eq!(before["current_state"], "OPEN");
    assert!(before["selected_option_id"].is_null());
    let event = Uuid::new_v4();
    let saved = case
        .create(
            &format!("{path}/selections/{event}"),
            json!({
                "kind":"SELECTED","option_id":option,"note":closure.basis
            }),
        )
        .await;
    assert_eq!(saved["event_id"], json!(event));
    assert_eq!(saved["selection_means_executed"], false);
    let package = case.get(&root).await;
    let selected = case_row(&package, "decisions", "decision_id", decision);
    assert_eq!(selected["selected_option_id"], json!(option));
    assert_eq!(selected["current_state"], "SELECTED");
    assert_eq!(package["package_executes_actions"], false);
}

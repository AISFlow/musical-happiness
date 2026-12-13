use super::*;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;
const TIB: u64 = 1024 * 1024 * 1024 * 1024;

/// A tier's values with every numeric cap at `count`, `trash_retention_days = Some(7)`,
/// and every boolean capability disabled.
fn tier_of(count: u64) -> Entitlements {
    Entitlements {
        max_members: Limit::AtMost(count),
        max_storage_bytes: Limit::AtMost(count),
        max_file_bytes: Limit::AtMost(count),
        form_submissions_per_month: Limit::AtMost(count),
        workspace_mail_per_month: Limit::AtMost(count),
        can_require_sso: false,
        max_api_tokens_per_member: Limit::AtMost(count),
        max_org_webhooks: Limit::AtMost(count),
        can_hide_form_badge: false,
        can_export_audit_log: false,
        trash_retention_days: Some(7),
        can_use_byok_embeddings: false,
        can_use_hosted_embeddings: false,
        can_enforce_private_embeddings: false,
        can_use_hwp_rag: false,
        can_edit_hwp_studio: false,
        can_ingest_doi_arxiv: false,
        can_use_fsrs: false,
        can_seal_revisions: false,
        can_use_board_automations: false,
        can_use_org_webhooks: false,
        can_manage_enterprise_policies: false,
    }
}

fn edu_pro_flat() -> (Entitlements, PerSeatScaling) {
    let flat = Entitlements {
        max_members: Limit::Unlimited,
        max_storage_bytes: Limit::AtMost(300 * GIB),
        max_file_bytes: Limit::AtMost(5 * GIB),
        form_submissions_per_month: Limit::AtMost(10_000),
        workspace_mail_per_month: Limit::AtMost(10_000),
        can_require_sso: false,
        max_api_tokens_per_member: Limit::Unlimited,
        max_org_webhooks: Limit::AtMost(0),
        can_hide_form_badge: true,
        can_export_audit_log: true,
        trash_retention_days: Some(180),
        can_use_byok_embeddings: true,
        can_use_hosted_embeddings: true,
        can_enforce_private_embeddings: false,
        can_use_hwp_rag: true,
        can_edit_hwp_studio: true,
        can_ingest_doi_arxiv: true,
        can_use_fsrs: true,
        can_seal_revisions: true,
        can_use_board_automations: false,
        can_use_org_webhooks: false,
        can_manage_enterprise_policies: false,
    };
    let scaling = PerSeatScaling {
        break_even_seats: 7,
        storage_bytes: 40 * GIB,
        mail_per_month: 1_500,
        forms_per_month: 1_500,
    };
    (flat, scaling)
}

fn team_flat() -> (Entitlements, PerSeatScaling) {
    let flat = Entitlements {
        max_members: Limit::Unlimited,
        max_storage_bytes: Limit::AtMost(500 * GIB),
        max_file_bytes: Limit::AtMost(5 * GIB),
        form_submissions_per_month: Limit::AtMost(20_000),
        workspace_mail_per_month: Limit::AtMost(20_000),
        can_require_sso: false,
        max_api_tokens_per_member: Limit::Unlimited,
        max_org_webhooks: Limit::Unlimited,
        can_hide_form_badge: true,
        can_export_audit_log: false,
        trash_retention_days: Some(90),
        can_use_byok_embeddings: true,
        can_use_hosted_embeddings: true,
        can_enforce_private_embeddings: false,
        can_use_hwp_rag: true,
        can_edit_hwp_studio: true,
        can_ingest_doi_arxiv: true,
        can_use_fsrs: true,
        can_seal_revisions: false,
        can_use_board_automations: true,
        can_use_org_webhooks: true,
        can_manage_enterprise_policies: false,
    };
    let scaling = PerSeatScaling {
        break_even_seats: 5,
        storage_bytes: 50 * GIB,
        mail_per_month: 2_500,
        forms_per_month: 2_500,
    };
    (flat, scaling)
}

fn team_pro_flat() -> (Entitlements, PerSeatScaling) {
    let flat = Entitlements {
        max_members: Limit::Unlimited,
        max_storage_bytes: Limit::AtMost(TIB),
        max_file_bytes: Limit::AtMost(5 * GIB),
        form_submissions_per_month: Limit::AtMost(50_000),
        workspace_mail_per_month: Limit::AtMost(50_000),
        can_require_sso: true,
        max_api_tokens_per_member: Limit::Unlimited,
        max_org_webhooks: Limit::Unlimited,
        can_hide_form_badge: true,
        can_export_audit_log: true,
        trash_retention_days: Some(365),
        can_use_byok_embeddings: true,
        can_use_hosted_embeddings: true,
        can_enforce_private_embeddings: false,
        can_use_hwp_rag: true,
        can_edit_hwp_studio: true,
        can_ingest_doi_arxiv: true,
        can_use_fsrs: true,
        can_seal_revisions: true,
        can_use_board_automations: true,
        can_use_org_webhooks: true,
        can_manage_enterprise_policies: false,
    };
    let scaling = PerSeatScaling {
        break_even_seats: 6,
        storage_bytes: 120 * GIB,
        mail_per_month: 6_000,
        forms_per_month: 6_000,
    };
    (flat, scaling)
}

#[test]
fn every_word_reads_back_as_its_value() {
    assert_eq!(Tier::ALL.len(), 6);
    for tier in Tier::ALL {
        assert_eq!(tier.as_str().parse(), Ok(tier), "{tier:?}");
        assert_eq!(tier.can_self_verify_edu(), tier == Tier::Free, "{tier:?}");
    }
    for mode in BillingMode::ALL {
        assert_eq!(mode.as_str().parse(), Ok(mode), "{mode:?}");
    }
    for capability in Capability::ALL {
        assert_eq!(
            capability.as_str().parse(),
            Ok(capability),
            "{capability:?}"
        );
    }
    for mode in EntitlementMode::ALL {
        assert_eq!(mode.as_str().parse(), Ok(mode), "{mode:?}");
    }
    assert!("FREE".parse::<Tier>().is_err(), "the words are lowercase");
    assert!("".parse::<EntitlementMode>().is_err());
    assert!("seat".parse::<BillingMode>().is_err());
}

#[test]
fn auto_snap_normalizes_break_even_seats_to_flat_and_rejects_invalid_selections() {
    for (tier, break_even) in [(Tier::EduPro, 7), (Tier::Team, 5), (Tier::TeamPro, 6)] {
        for seats in 1..break_even {
            let sel = BillingSelection::normalize(tier, BillingMode::PerSeat, Some(seats))
                .expect("below break-even stays per_seat");
            assert_eq!(sel.billing_mode, BillingMode::PerSeat, "{tier:?} {seats}");
            assert_eq!(sel.licensed_seats, Some(seats), "{tier:?} {seats}");
        }
        for seats in [break_even, break_even + 1, 100] {
            let snapped = BillingSelection::normalize(tier, BillingMode::PerSeat, Some(seats))
                .expect("at or above break-even snaps to flat");
            assert_eq!(snapped, BillingSelection::FLAT, "{tier:?} {seats}");
        }
        assert_eq!(
            BillingSelection::normalize(tier, BillingMode::PerSeat, None),
            Err(InvalidBillingSelection::SeatsRequired)
        );
        assert_eq!(
            BillingSelection::normalize(tier, BillingMode::PerSeat, Some(0)),
            Err(InvalidBillingSelection::SeatsOutOfRange)
        );
        // Flat mode rejects an explicit seat count.
        assert_eq!(
            BillingSelection::normalize(tier, BillingMode::Flat, Some(3)),
            Err(InvalidBillingSelection::SeatsWithoutPerSeat)
        );
        assert_eq!(
            BillingSelection::normalize(tier, BillingMode::Flat, None),
            Ok(BillingSelection::FLAT)
        );
    }
    for flat_only in [Tier::Free, Tier::Edu, Tier::Enterprise] {
        assert_eq!(
            BillingSelection::normalize(flat_only, BillingMode::PerSeat, Some(2)),
            Err(InvalidBillingSelection::UnsupportedTier(flat_only))
        );
        assert_eq!(
            BillingSelection::normalize(flat_only, BillingMode::Flat, None),
            Ok(BillingSelection::FLAT)
        );
    }
}

#[test]
fn per_seat_scaling_matches_exact_formulas_and_preserves_all_tier_capabilities() {
    let cases = [
        (Tier::EduPro, edu_pro_flat()),
        (Tier::Team, team_flat()),
        (Tier::TeamPro, team_pro_flat()),
    ];
    for (tier, (flat, scaling)) in cases {
        for seats in 1..scaling.break_even_seats {
            let sel = BillingSelection::normalize(tier, BillingMode::PerSeat, Some(seats))
                .expect("valid per_seat");
            let resolved = Entitlements::resolve(
                EntitlementMode::On,
                OrgKind::Shared,
                &flat,
                sel,
                Some(scaling),
                &EntitlementOverrides::default(),
            );
            let n = u64::from(seats);
            assert_eq!(resolved.max_members, Limit::AtMost(n), "{tier:?} {seats}");
            assert_eq!(
                resolved.max_storage_bytes,
                Limit::AtMost(n * scaling.storage_bytes).min(flat.max_storage_bytes),
                "{tier:?} {seats}"
            );
            assert_eq!(resolved.max_file_bytes, Limit::AtMost(5 * GIB));
            assert_eq!(
                resolved.workspace_mail_per_month,
                Limit::AtMost(n * scaling.mail_per_month).min(flat.workspace_mail_per_month),
                "{tier:?} {seats}"
            );
            assert_eq!(
                resolved.form_submissions_per_month,
                Limit::AtMost(n * scaling.forms_per_month).min(flat.form_submissions_per_month),
                "{tier:?} {seats}"
            );
            assert_eq!(resolved.trash_retention_days, flat.trash_retention_days);
            // Strict capability separation: 1-seat paid org keeps 100% of tier booleans.
            assert_eq!(resolved.can_require_sso, flat.can_require_sso);
            assert_eq!(resolved.can_hide_form_badge, flat.can_hide_form_badge);
            assert_eq!(resolved.can_export_audit_log, flat.can_export_audit_log);
            assert_eq!(
                resolved.can_use_byok_embeddings,
                flat.can_use_byok_embeddings
            );
            assert_eq!(
                resolved.can_use_hosted_embeddings,
                flat.can_use_hosted_embeddings
            );
            assert_eq!(
                resolved.can_enforce_private_embeddings,
                flat.can_enforce_private_embeddings
            );
            assert_eq!(resolved.can_use_hwp_rag, flat.can_use_hwp_rag);
            assert_eq!(resolved.can_edit_hwp_studio, flat.can_edit_hwp_studio);
            assert_eq!(resolved.can_ingest_doi_arxiv, flat.can_ingest_doi_arxiv);
            assert_eq!(resolved.can_use_fsrs, flat.can_use_fsrs);
            assert_eq!(resolved.can_seal_revisions, flat.can_seal_revisions);
            assert_eq!(
                resolved.can_use_board_automations,
                flat.can_use_board_automations
            );
            assert_eq!(resolved.can_use_org_webhooks, flat.can_use_org_webhooks);
            assert_eq!(
                resolved.can_manage_enterprise_policies,
                flat.can_manage_enterprise_policies
            );
        }
        // At break-even, resolution matches flat identically.
        let snapped =
            BillingSelection::normalize(tier, BillingMode::PerSeat, Some(scaling.break_even_seats))
                .expect("auto-snap");
        let resolved_snapped = Entitlements::resolve(
            EntitlementMode::On,
            OrgKind::Shared,
            &flat,
            snapped,
            Some(scaling),
            &EntitlementOverrides::default(),
        );
        assert_eq!(resolved_snapped, flat, "{tier:?} snapped to flat");
    }
}

#[test]
fn a_limit_admits_as_many_as_it_allows_and_the_tighter_one_wins() {
    assert!(Limit::AtMost(7).admits(7));
    assert!(!Limit::AtMost(7).admits(8));
    assert!(Limit::Unlimited.admits(u64::MAX));
    assert_eq!(Limit::AtMost(3).min(Limit::Unlimited), Limit::AtMost(3));
    assert_eq!(Limit::Unlimited.min(Limit::AtMost(3)), Limit::AtMost(3));
    assert_eq!(Limit::AtMost(3).min(Limit::AtMost(2)), Limit::AtMost(2));
    assert_eq!(Limit::of(None), Limit::Unlimited);
    assert_eq!(Limit::of(Some(0)).get(), Some(0));
}

#[test]
fn with_the_plans_off_every_organization_may_do_everything() {
    for kind in OrgKind::ALL {
        let resolved = Entitlements::resolve(
            EntitlementMode::Off,
            kind,
            &tier_of(1),
            BillingSelection::FLAT,
            None,
            &EntitlementOverrides::default(),
        );
        assert_eq!(resolved, Entitlements::UNLIMITED, "{kind:?}");
    }
}

#[test]
fn an_override_takes_the_place_of_its_tiers_value_up_or_down() {
    let overrides = EntitlementOverrides {
        max_members: Some(5_000),
        max_file_bytes: Some(10),
        trash_retention_days: Some(30),
        can_require_sso: Some(true),
        can_use_board_automations: Some(true),
        ..EntitlementOverrides::default()
    };
    let resolved = Entitlements::resolve(
        EntitlementMode::On,
        OrgKind::Shared,
        &tier_of(1_000),
        BillingSelection::FLAT,
        None,
        &overrides,
    );
    assert_eq!(resolved.max_members, Limit::AtMost(5_000), "raised");
    assert_eq!(resolved.max_file_bytes, Limit::AtMost(10), "lowered");
    assert_eq!(resolved.max_storage_bytes, Limit::AtMost(1_000), "kept");
    assert_eq!(resolved.trash_retention_days, Some(30), "overridden");
    assert!(resolved.can_require_sso, "granted");
    assert!(resolved.can_use_board_automations, "granted");
}

#[test]
fn the_servers_ceilings_bound_storage_and_a_file_whatever_the_plan() {
    let ceilings = Ceilings {
        max_file_bytes: 50,
        max_storage_bytes: 5_000,
    };
    let within = tier_of(100).within(ceilings);
    assert_eq!(within.max_file_bytes, Limit::AtMost(50));
    assert_eq!(within.max_storage_bytes, Limit::AtMost(100));
    assert_eq!(within.max_members, Limit::AtMost(100));
    let unlimited = Entitlements::UNLIMITED.within(ceilings);
    assert_eq!(unlimited.max_file_bytes, Limit::AtMost(50));
    assert_eq!(unlimited.max_storage_bytes, Limit::AtMost(5_000));
}

#[test]
fn a_space_uses_free_storage_file_and_retention_and_blocks_hosted_or_org_features() {
    let free = Entitlements {
        max_storage_bytes: Limit::AtMost(2 * GIB),
        max_file_bytes: Limit::AtMost(50 * MIB),
        trash_retention_days: Some(7),
        ..tier_of(3)
    };
    let overrides = EntitlementOverrides {
        max_storage_bytes: Some(1),
        max_members: Some(1),
        can_use_hosted_embeddings: Some(true),
        ..EntitlementOverrides::default()
    };
    let resolved = Entitlements::resolve(
        EntitlementMode::On,
        OrgKind::Personal,
        &free,
        BillingSelection::FLAT,
        None,
        &overrides,
    );
    assert_eq!(resolved.max_storage_bytes, Limit::AtMost(2 * GIB));
    assert_eq!(resolved.max_file_bytes, Limit::AtMost(50 * MIB));
    assert_eq!(resolved.trash_retention_days, Some(7));
    assert!(!resolved.can_use_hosted_embeddings);
    assert!(!resolved.can_require_sso);
    assert!(!resolved.can_use_org_webhooks);
    assert!(!resolved.can_manage_enterprise_policies);
    assert_eq!(resolved.max_members, Limit::Unlimited);
    assert_eq!(resolved.form_submissions_per_month, Limit::Unlimited);
    assert_eq!(resolved.workspace_mail_per_month, Limit::Unlimited);
}

#[test]
fn grant_validation_checks_alpha_tiers_billing_and_retention_overrides() {
    for eligible in [Tier::EduPro, Tier::Team, Tier::TeamPro] {
        let req = EntitlementGrantRequest {
            tier: Some(eligible),
            alpha_early_adopter: true,
            reason: "alpha".to_owned(),
            ..EntitlementGrantRequest::default()
        };
        let grant = req.checked().expect("eligible alpha tier");
        assert_eq!(grant.tier_over(Tier::Free), eligible);
    }
    for ineligible in [Tier::Free, Tier::Edu, Tier::Enterprise] {
        let req = EntitlementGrantRequest {
            tier: Some(ineligible),
            alpha_early_adopter: true,
            reason: "alpha".to_owned(),
            ..EntitlementGrantRequest::default()
        };
        assert_eq!(req.checked(), Err(InvalidGrant::AlphaTier));
    }
    let bad_retention = EntitlementGrantRequest {
        overrides: EntitlementOverrides {
            trash_retention_days: Some(0),
            ..EntitlementOverrides::default()
        },
        reason: "bad retention".to_owned(),
        ..EntitlementGrantRequest::default()
    };
    assert_eq!(
        bad_retention.checked(),
        Err(InvalidGrant::Override(Capability::TrashRetentionDays))
    );
    let seats_without_mode = EntitlementGrantRequest {
        tier: Some(Tier::Team),
        licensed_seats: Some(3),
        reason: "missing mode".to_owned(),
        ..EntitlementGrantRequest::default()
    };
    assert_eq!(
        seats_without_mode.checked(),
        Err(InvalidGrant::Billing(
            InvalidBillingSelection::SeatsWithoutPerSeat
        ))
    );
    let seats_with_flat = EntitlementGrantRequest {
        tier: Some(Tier::Team),
        billing_mode: Some(BillingMode::Flat),
        licensed_seats: Some(3),
        reason: "flat with seats".to_owned(),
        ..EntitlementGrantRequest::default()
    };
    assert_eq!(
        seats_with_flat.checked(),
        Err(InvalidGrant::Billing(
            InvalidBillingSelection::SeatsWithoutPerSeat
        ))
    );
}

#[test]
fn same_tier_grant_without_billing_mode_preserves_per_seat_while_tier_change_resets_to_flat() {
    let current = BillingSelection::from_stored(BillingMode::PerSeat, Some(3));
    let same_tier = EntitlementGrantRequest {
        tier: Some(Tier::Team),
        reason: "adjust override only".to_owned(),
        ..EntitlementGrantRequest::default()
    }
    .checked()
    .expect("valid grant");
    assert_eq!(
        same_tier.billing_over(Tier::Team, current, Tier::Team, Some(5)),
        Ok(current),
        "restating the current tier without billing_mode keeps per_seat"
    );

    let changed_tier = EntitlementGrantRequest {
        tier: Some(Tier::TeamPro),
        reason: "upgrade tier".to_owned(),
        ..EntitlementGrantRequest::default()
    }
    .checked()
    .expect("valid grant");
    assert_eq!(
        changed_tier.billing_over(Tier::Team, current, Tier::TeamPro, Some(6)),
        Ok(BillingSelection::FLAT),
        "changing tiers without billing_mode defaults to flat"
    );
}

#[test]
fn a_form_takes_a_tenth_more_rounded_down() {
    assert_eq!(form_grace(100), 10);
    assert_eq!(form_grace(2_000), 200);
    assert_eq!(form_grace(7), 0);
}

#[test]
fn a_period_is_the_utc_month_of_an_instant_and_resets_at_the_next() {
    let last_of_november = 1_796_083_199_999;
    let november = PeriodYm::of_millis(last_of_november).expect("an instant in range");
    let december = PeriodYm::of_millis(last_of_november + 1).expect("an instant in range");
    assert_eq!(november.to_string(), "2026-11");
    assert_eq!(december.to_string(), "2026-12");
    assert_eq!(november.resets_at_millis(), last_of_november + 1);
    let january: PeriodYm = "2027-01".parse().expect("a month");
    assert_eq!(december.resets_at_millis(), 1_798_761_600_000);
    assert!(january > december);
    assert!(november < december && december < january);
}

#[test]
fn a_period_is_read_from_yyyy_mm_alone() {
    for text in ["2026-12", "0001-01", "9998-12"] {
        let period: PeriodYm = text.parse().expect(text);
        assert_eq!(period.to_string(), text);
    }
    for text in [
        "2026-13", "2026-00", "2026-1", "26-01", "2026/01", "9999-01", "+026-01", "",
    ] {
        assert!(text.parse::<PeriodYm>().is_err(), "{text:?}");
    }
    assert!(PeriodYm::of_millis(i64::MAX).is_err());
}

#[test]
fn tier_entitlements_expose_server_owned_per_seat_and_alpha_flags() {
    for tier in Tier::ALL {
        let per_seat = match tier {
            Tier::EduPro => Some(edu_pro_flat().1),
            Tier::Team => Some(team_flat().1),
            Tier::TeamPro => Some(team_pro_flat().1),
            Tier::Free | Tier::Edu | Tier::Enterprise => None,
        };
        let row = TierEntitlements::from_parts(tier, tier_of(10), per_seat);
        let expected = matches!(tier, Tier::EduPro | Tier::Team | Tier::TeamPro);
        assert_eq!(
            row.supports_per_seat, expected,
            "{tier:?} supports_per_seat"
        );
        assert_eq!(
            row.allows_alpha_early_adopter, expected,
            "{tier:?} allows_alpha_early_adopter"
        );
    }
}

#[test]
fn plan_quote_resolves_per_seat_auto_snap_ceilings_and_errors() {
    let (flat, scaling) = team_flat();
    let ceilings = Ceilings {
        max_file_bytes: 2 * GIB,
        max_storage_bytes: 400 * GIB,
    };

    // Below break-even (5): stays per_seat, scales pools, applies ceilings.
    let quoted = PlanQuote::resolve(
        PlanQuoteRequest {
            tier: Tier::Team,
            billing_mode: BillingMode::PerSeat,
            seats: Some(3),
        },
        flat,
        Some(scaling),
        ceilings,
    )
    .expect("valid 3-seat Team quote");
    assert_eq!(quoted.billing_mode, BillingMode::PerSeat);
    assert_eq!(quoted.licensed_seats, Some(3));
    assert!(!quoted.snapped_to_flat);
    assert_eq!(quoted.break_even_seats, Some(5));
    assert_eq!(quoted.entitlements.max_members, Some(3));
    assert_eq!(quoted.entitlements.max_storage_bytes, Some(150 * GIB));
    assert_eq!(quoted.entitlements.max_file_bytes, Some(2 * GIB));
    assert_eq!(quoted.entitlements.form_submissions_per_month, Some(7_500));
    assert_eq!(quoted.entitlements.workspace_mail_per_month, Some(7_500));

    // At break-even (5): snaps to flat and caps storage to server ceiling (400 GiB < 500 GiB).
    let snapped = PlanQuote::resolve(
        PlanQuoteRequest {
            tier: Tier::Team,
            billing_mode: BillingMode::PerSeat,
            seats: Some(5),
        },
        flat,
        Some(scaling),
        ceilings,
    )
    .expect("auto-snapped 5-seat Team quote");
    assert_eq!(snapped.billing_mode, BillingMode::Flat);
    assert_eq!(snapped.licensed_seats, None);
    assert!(snapped.snapped_to_flat);
    assert_eq!(snapped.break_even_seats, Some(5));
    assert_eq!(snapped.entitlements.max_members, None);
    assert_eq!(snapped.entitlements.max_storage_bytes, Some(400 * GIB));

    // Explicit flat request does not mark snapped_to_flat.
    let explicit_flat = PlanQuote::resolve(
        PlanQuoteRequest {
            tier: Tier::Team,
            billing_mode: BillingMode::Flat,
            seats: None,
        },
        flat,
        Some(scaling),
        ceilings,
    )
    .expect("flat Team quote");
    assert!(!explicit_flat.snapped_to_flat);
    assert_eq!(explicit_flat.billing_mode, BillingMode::Flat);

    // Invalid selections are refused cleanly.
    assert_eq!(
        PlanQuote::resolve(
            PlanQuoteRequest {
                tier: Tier::Free,
                billing_mode: BillingMode::PerSeat,
                seats: Some(2),
            },
            tier_of(10),
            None,
            ceilings,
        ),
        Err(InvalidBillingSelection::UnsupportedTier(Tier::Free))
    );
    assert_eq!(
        PlanQuote::resolve(
            PlanQuoteRequest {
                tier: Tier::Team,
                billing_mode: BillingMode::PerSeat,
                seats: Some(0),
            },
            flat,
            Some(scaling),
            ceilings,
        ),
        Err(InvalidBillingSelection::SeatsOutOfRange)
    );
    assert_eq!(
        PlanQuote::resolve(
            PlanQuoteRequest {
                tier: Tier::Team,
                billing_mode: BillingMode::Flat,
                seats: Some(2),
            },
            flat,
            Some(scaling),
            ceilings,
        ),
        Err(InvalidBillingSelection::SeatsWithoutPerSeat)
    );
}

#[test]
fn usage_meters_respect_form_grace_and_all_four_states() {
    let ents = Entitlements {
        max_members: Limit::AtMost(10),
        max_storage_bytes: Limit::Unlimited,
        form_submissions_per_month: Limit::AtMost(200), // form_grace(200) == 20 -> hard_cap 220
        workspace_mail_per_month: Limit::AtMost(0),
        ..tier_of(10)
    };
    let meters = UsageMeter::for_usage(
        &ents,
        &UsageMeters {
            members: 8,
            storage_bytes: 5 * GIB,
            // Inside form_grace (200 <= 210 < 220): must be Near, NOT Over!
            form_submissions: 210,
            workspace_mail: 0,
        },
    );
    assert_eq!(meters.len(), 4);
    assert_eq!(
        meters[0],
        UsageMeter {
            capability: Capability::MaxMembers,
            used: 8,
            limit: Some(10),
            percent: Some(80),
            state: MeterState::Near,
        }
    );
    assert_eq!(
        meters[1],
        UsageMeter {
            capability: Capability::MaxStorageBytes,
            used: 5 * GIB,
            limit: None,
            percent: None,
            state: MeterState::Ok,
        }
    );
    assert_eq!(
        meters[2],
        UsageMeter {
            capability: Capability::FormSubmissionsPerMonth,
            used: 210,
            limit: Some(200),
            percent: Some(100),
            state: MeterState::Near,
        },
        "forms inside form_grace must report Near, not Over"
    );
    assert_eq!(
        meters[3],
        UsageMeter {
            capability: Capability::WorkspaceMailPerMonth,
            used: 0,
            limit: Some(0),
            percent: Some(0),
            state: MeterState::Blocked,
        }
    );
}

#[test]
fn usage_meter_floors_percent_and_enforces_grace_thresholds() {
    // Percent is floored so 199/200 reports 99% (never a full 100% bar before reaching cap).
    let almost = UsageMeter::compute(
        Capability::FormSubmissionsPerMonth,
        199,
        Limit::AtMost(200),
        form_grace(200),
    );
    assert_eq!(almost.percent, Some(99), "199/200 floors to 99%");
    assert_eq!(almost.state, MeterState::Near);

    // At nominal cap (200) forms are still inside grace (Near); at 220 they are Over; at 221 Blocked.
    assert_eq!(
        UsageMeter::compute(
            Capability::FormSubmissionsPerMonth,
            200,
            Limit::AtMost(200),
            form_grace(200),
        )
        .state,
        MeterState::Near
    );
    assert_eq!(
        UsageMeter::compute(
            Capability::FormSubmissionsPerMonth,
            220,
            Limit::AtMost(200),
            form_grace(200),
        )
        .state,
        MeterState::Over
    );
    assert_eq!(
        UsageMeter::compute(
            Capability::FormSubmissionsPerMonth,
            221,
            Limit::AtMost(200),
            form_grace(200),
        )
        .state,
        MeterState::Blocked
    );

    // Non-form capability has 0 grace: at cap -> Over, past cap -> Blocked.
    assert_eq!(
        UsageMeter::compute(Capability::MaxMembers, 7, Limit::AtMost(10), 0).state,
        MeterState::Ok
    );
    assert_eq!(
        UsageMeter::compute(Capability::MaxMembers, 10, Limit::AtMost(10), 0).state,
        MeterState::Over
    );
    assert_eq!(
        UsageMeter::compute(Capability::MaxMembers, 11, Limit::AtMost(10), 0).state,
        MeterState::Blocked
    );
}

#[test]
fn edu_status_resolves_all_four_states() {
    assert_eq!(
        EduStatus::resolve(
            Tier::Edu,
            EduRequestState::Ineligible,
            Some(1_700_000_000_000)
        ),
        EduStatus::Verified
    );
    assert_eq!(
        EduStatus::resolve(Tier::Free, EduRequestState::Pending, None),
        EduStatus::Pending
    );
    assert_eq!(
        EduStatus::resolve(Tier::Free, EduRequestState::Requestable, None),
        EduStatus::Requestable
    );
    assert_eq!(
        EduStatus::resolve(Tier::Free, EduRequestState::Ineligible, None),
        EduStatus::None
    );
    assert_eq!(
        EduStatus::resolve(
            Tier::Team,
            EduRequestState::Ineligible,
            Some(1_700_000_000_000)
        ),
        EduStatus::None
    );
    assert_eq!(
        EduStatus::resolve(Tier::Edu, EduRequestState::Ineligible, None),
        EduStatus::None
    );
}

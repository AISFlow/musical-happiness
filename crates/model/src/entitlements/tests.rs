use super::*;

/// A tier's values with every number at `count`, and nothing it lets an organization do.
fn tier_of(count: u64) -> Entitlements {
    Entitlements {
        max_members: Limit::AtMost(count),
        max_storage_bytes: Limit::AtMost(count),
        max_file_bytes: Limit::AtMost(count),
        form_submissions_per_month: Limit::AtMost(count),
        workspace_mail_per_month: Limit::AtMost(count),
        can_hide_form_badge: false,
        can_require_sso: false,
        can_export_audit_log: false,
        max_api_tokens_per_member: Limit::AtMost(count),
        max_org_webhooks: Limit::AtMost(count),
    }
}

#[test]
fn every_word_reads_back_as_its_value() {
    for tier in Tier::ALL {
        assert_eq!(tier.as_str().parse(), Ok(tier), "{tier:?}");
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
            &EntitlementOverrides::default(),
        );
        assert_eq!(resolved, Entitlements::UNLIMITED, "{kind:?}");
        for capability in Capability::ALL {
            assert!(resolved.allows(capability), "{kind:?} {capability:?}");
        }
    }
}

#[test]
fn an_override_takes_the_place_of_its_tiers_value_up_or_down() {
    let overrides = EntitlementOverrides {
        max_members: Some(5_000),
        max_file_bytes: Some(10),
        can_require_sso: Some(true),
        ..EntitlementOverrides::default()
    };
    let resolved = Entitlements::resolve(
        EntitlementMode::On,
        OrgKind::Shared,
        &tier_of(1_000),
        &overrides,
    );
    assert_eq!(resolved.max_members, Limit::AtMost(5_000), "raised");
    assert_eq!(resolved.max_file_bytes, Limit::AtMost(10), "lowered");
    assert_eq!(resolved.max_storage_bytes, Limit::AtMost(1_000), "kept");
    assert!(resolved.can_require_sso, "granted");
    assert!(!resolved.can_export_audit_log, "kept");
}

#[test]
fn the_servers_ceilings_bound_storage_and_a_file_whatever_the_plan() {
    let ceilings = Ceilings {
        max_file_bytes: 50,
        max_storage_bytes: 5_000,
    };
    let within = tier_of(100).within(ceilings);
    assert_eq!(
        within.max_file_bytes,
        Limit::AtMost(50),
        "the server's is tighter"
    );
    assert_eq!(
        within.max_storage_bytes,
        Limit::AtMost(100),
        "the plan's is"
    );
    assert_eq!(within.max_members, Limit::AtMost(100), "no ceiling");
    let unlimited = Entitlements::UNLIMITED.within(ceilings);
    assert_eq!(unlimited.max_file_bytes, Limit::AtMost(50));
    assert_eq!(unlimited.max_storage_bytes, Limit::AtMost(5_000));
}

#[test]
fn a_space_is_bounded_in_storage_and_file_size_alone() {
    let overrides = EntitlementOverrides {
        max_storage_bytes: Some(1),
        max_members: Some(1),
        ..EntitlementOverrides::default()
    };
    let resolved = Entitlements::resolve(
        EntitlementMode::On,
        OrgKind::Personal,
        &tier_of(9),
        &overrides,
    );
    assert_eq!(
        resolved.max_storage_bytes,
        Limit::AtMost(9),
        "no override reaches it"
    );
    assert_eq!(resolved.max_file_bytes, Limit::AtMost(9));
    assert_eq!(resolved.max_members, Limit::Unlimited);
    assert_eq!(resolved.form_submissions_per_month, Limit::Unlimited);
    assert_eq!(resolved.workspace_mail_per_month, Limit::Unlimited);
    assert!(resolved.allows(Capability::CanRequireSso));
}

#[test]
fn a_number_of_zero_lets_nothing() {
    let mut tier = tier_of(0);
    tier.max_org_webhooks = Limit::Unlimited;
    assert!(!tier.allows(Capability::MaxApiTokensPerMember));
    assert!(tier.allows(Capability::MaxOrgWebhooks));
    assert!(!tier.allows(Capability::CanHideFormBadge));
    assert_eq!(tier.limit(Capability::CanHideFormBadge), Limit::Unlimited);
}

#[test]
fn a_form_takes_a_tenth_more_rounded_down() {
    assert_eq!(form_grace(100), 10);
    assert_eq!(form_grace(2_000), 200);
    assert_eq!(form_grace(7), 0);
}

#[test]
fn a_period_is_the_utc_month_of_an_instant_and_resets_at_the_next() {
    // 2026-11-30T23:59:59.999Z and 2026-12-01T00:00:00Z.
    let last_of_november = 1_796_083_199_999;
    let november = PeriodYm::of_millis(last_of_november).expect("an instant in range");
    let december = PeriodYm::of_millis(last_of_november + 1).expect("an instant in range");
    assert_eq!(november.to_string(), "2026-11");
    assert_eq!(december.to_string(), "2026-12");
    assert_eq!(november.resets_at_millis(), last_of_november + 1);
    assert_eq!(december.starts_at_millis(), last_of_november + 1);
    let january: PeriodYm = "2027-01".parse().expect("a month");
    assert_eq!(december.resets_at_millis(), january.starts_at_millis());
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

use super::{
    AdminPrivilegeChannel, ConsentSource, OPERATOR_REASON_MAX_CHARS, OperatorAuditChannel,
    OperatorAuditOutcome, PrivacyDestructionChannel, PrivacyDestructionKind, operator_reason,
};
use crate::RefusalReason;

#[test]
fn operator_reason_trims_and_enforces_bounds() {
    assert_eq!(
        operator_reason("  PIPA Art. 35 request #12  ").expect("valid reason"),
        "PIPA Art. 35 request #12"
    );
    assert_eq!(
        operator_reason("   ").expect_err("blank").reason(),
        RefusalReason::Required
    );
    let too_long = "가".repeat(OPERATOR_REASON_MAX_CHARS + 1);
    assert_eq!(
        operator_reason(&too_long).expect_err("too long").reason(),
        RefusalReason::TooLong
    );
    assert_eq!(
        operator_reason("bad\0reason")
            .expect_err("control char")
            .reason(),
        RefusalReason::InvalidCharacters
    );
}

#[test]
fn compliance_enums_round_trip() {
    for s in [
        ConsentSource::Signup,
        ConsentSource::InviteAccept,
        ConsentSource::Reconsent,
    ] {
        assert_eq!(s.as_str().parse::<ConsentSource>(), Ok(s));
    }
    for c in [
        OperatorAuditChannel::WebAdmin,
        OperatorAuditChannel::UnixSocket,
        OperatorAuditChannel::OrgAdmin,
        OperatorAuditChannel::Housekeeping,
    ] {
        assert_eq!(c.as_str().parse::<OperatorAuditChannel>(), Ok(c));
    }
    for o in [
        OperatorAuditOutcome::Succeeded,
        OperatorAuditOutcome::Refused,
        OperatorAuditOutcome::Failed,
    ] {
        assert_eq!(o.as_str().parse::<OperatorAuditOutcome>(), Ok(o));
    }
    for c in [
        AdminPrivilegeChannel::Bootstrap,
        AdminPrivilegeChannel::WebAdmin,
        AdminPrivilegeChannel::UnixSocket,
        AdminPrivilegeChannel::Erasure,
    ] {
        assert_eq!(c.as_str().parse::<AdminPrivilegeChannel>(), Ok(c));
    }
    for k in [
        PrivacyDestructionKind::AccountErasedGrace,
        PrivacyDestructionKind::AccountErasedOperator,
        PrivacyDestructionKind::AccountErasedSelf,
        PrivacyDestructionKind::WaitlistErased,
        PrivacyDestructionKind::ExpiredSignupPurged,
        PrivacyDestructionKind::OrgPurgedGrace,
        PrivacyDestructionKind::OrgPurgedOperator,
    ] {
        assert_eq!(k.as_str().parse::<PrivacyDestructionKind>(), Ok(k));
    }
    assert!(
        "organization_erased"
            .parse::<PrivacyDestructionKind>()
            .is_err()
    );
    for c in [
        PrivacyDestructionChannel::Housekeeping,
        PrivacyDestructionChannel::WebAdmin,
        PrivacyDestructionChannel::UnixSocket,
        PrivacyDestructionChannel::SelfService,
    ] {
        assert_eq!(c.as_str().parse::<PrivacyDestructionChannel>(), Ok(c));
    }
    assert!("org_admin".parse::<PrivacyDestructionChannel>().is_err());
}

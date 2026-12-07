//! The descriptions of the reasons of the accounting data module.

use crate::error::Reason;

/// The descriptions of the reasons of the accounting data module.
pub(super) fn describe_accounting(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::AccountingBridgeUnavailable => {
            "Status 503 from the accounting data routes of a workspace whose organization has \
             the module on: the server's operator configured no accounting data service \
             (`FVOCI_ACCOUNTING_DATA_URL`), or it could not be reached, did not answer in \
             time, or answered what its protocol does not say. Nothing of its answer is \
             passed on. Try again later."
        }
        Reason::AccountingRequestRefused => {
            "Status 400 from `previewAccountingExtraction`, `exportAccountingExtraction` and \
             `resolveAccountingLineage`: the accounting data service refused the extraction \
             as it was asked, as for a view, variable or observation it does not know. \
             Read the dictionary (`getAccountingDictionary`) again and ask anew."
        }
        _ => return None,
    })
}

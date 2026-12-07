//! The secret accounting data module: what a workspace of an organization the server's
//! operator turned it on for (`secretAccountingEnabled`) asks of the accounting data
//! service the operator runs beside the server, and the operator's switch of it.
//!
//! The service is another program, private to the operator. This crate knows no dataset,
//! variable, table or rule of it: a request names what it wants by identifiers the
//! service gave out (`getAccountingDictionary`), and is checked here for its shape and
//! its bounds alone. What the service answers is passed on as it answered it.

use serde::{Deserialize, Serialize};

use crate::JsonMap;

/// The most rows a preview asks of the service.
pub const ACCOUNTING_PREVIEW_MAX_ROWS: u32 = 500;
/// The most variables one extraction names.
pub const ACCOUNTING_MAX_VARIABLES: usize = 64;
/// The most entities one extraction names.
pub const ACCOUNTING_MAX_CORP_CODES: usize = 1000;
/// The most characters of an identifier the service gave out (a view, a variable, a
/// table, an observation, a policy).
pub const ACCOUNTING_TOKEN_MAX_CHARS: usize = 128;
/// The most characters of a locator of raw bytes (`resolveAccountingLineage`).
pub const ACCOUNTING_LOCATOR_MAX_CHARS: usize = 512;
/// The most bytes of the TOML text of an extraction's specification.
pub const ACCOUNTING_SPEC_TOML_MAX_BYTES: usize = 64 * 1024;
/// The most bytes an export stores in the workspace (50 MiB).
pub const ACCOUNTING_EXPORT_MAX_BYTES: u64 = 50 * 1024 * 1024;

/// The operator's switch of an organization's secret modules
/// (`operatorSetOrgSecretModules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperatorSecretModulesRequest {
    /// Whether the organization's members see the accounting data module.
    pub secret_accounting_enabled: bool,
    /// Why (1-500 characters), recorded in `operator_audit_log`.
    pub reason: String,
}

/// An organization's secret modules, as its operator reads and sets them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OperatorSecretModules {
    /// The organization's identifier.
    pub org_id: String,
    /// The organization's name.
    pub name: String,
    /// Whether the organization's members see the accounting data module.
    pub secret_accounting_enabled: bool,
}

/// The declarative specification of an extraction, as the accounting data service reads
/// it (`spec`): its variables, and where given the release, curated view, period, entities
/// and how observations are chosen. Every identifier is one the service gave out
/// (`getAccountingDictionary`); the service refuses what it does not know.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountingSpec {
    /// The variables to extract, 1 to 64, each once.
    pub variables: Vec<String>,
    /// The release to extract from; the current one where left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_id: Option<String>,
    /// The curated view to extract through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curated_view: Option<String>,
    /// The first period: a year (`YYYY`), a month (`YYYY-MM`) or a day (`YYYY-MM-DD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_from: Option<String>,
    /// The last period, written as `periodFrom` is and not before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_to: Option<String>,
    /// The entities to extract, up to 1,000; all where left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corp_codes: Vec<String>,
    /// The basis of the statements.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    /// Whether values are taken as they were known at each period (`true`) or as last
    /// corrected (`false`, the default).
    #[serde(default)]
    pub point_in_time: bool,
    /// How one observation is chosen among several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_policy: Option<String>,
    /// What becomes of a row missing a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_policy: Option<String>,
    /// The dictionary version the specification was written against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary_version: Option<String>,
}

/// What an extraction takes: a specification (`spec`), or its TOML text written by hand
/// (`specToml`), exactly one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountingExtraction {
    /// The specification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<AccountingSpec>,
    /// The specification as TOML text, at most 64 KiB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_toml: Option<String>,
}

/// A preview of an extraction (`previewAccountingExtraction`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountingPreviewRequest {
    /// What to extract.
    pub extraction: AccountingExtraction,
    /// The most rows to preview, 1 to 500.
    pub limit: u32,
    /// Whether data of a licensed class may be shown; false unless asked.
    #[serde(default)]
    pub allow_licensed: bool,
}

/// The format of an exported extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AccountingExportFormat {
    /// Comma-separated values, UTF-8.
    Csv,
    /// Apache Parquet.
    Parquet,
}

impl AccountingExportFormat {
    /// The extension of a file of this format, with its dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Csv => ".csv",
            Self::Parquet => ".parquet",
        }
    }
}

/// An extraction to store as a file of a board of the workspace
/// (`exportAccountingExtraction`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountingExportRequest {
    /// What to extract.
    pub extraction: AccountingExtraction,
    /// The format of the file.
    pub format: AccountingExportFormat,
    /// The name of the file; the format's extension is added where it is missing.
    pub file_name: String,
    /// The board the file is stored with, as a new card that has it attached.
    pub container_id: String,
    /// Whether data of a licensed class may be exported; false unless asked.
    #[serde(default)]
    pub allow_licensed: bool,
}

/// What an export stored (`exportAccountingExtraction`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountingExport {
    /// The stored file's identifier.
    pub file_id: String,
    /// The board the file is stored with.
    pub container_id: String,
    /// The card made on that board with the file attached.
    pub card_id: String,
    /// The file's name.
    pub name: String,
    /// The file's size in bytes.
    pub size: u64,
    /// The file's format.
    pub format: AccountingExportFormat,
    /// The release of the data the service extracted from.
    pub release_id: String,
    /// The licence class of the extracted data, as the service names it.
    pub license_class: String,
    /// The SHA-256 of the canonical specification of the extraction, in hex.
    pub spec_sha256: String,
    /// The rows the service said it extracted, if it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
}

/// Where a value came from (`resolveAccountingLineage`): an observation of a table, or
/// raw bytes at a locator read by a resolver.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountingLineageRequest {
    /// The table of the observation, with `obsId`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    /// The observation, with `table`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub obs_id: Option<String>,
    /// The raw document, with `locator`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_id: Option<String>,
    /// Where in the raw document, with `rawId` and `resolver`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// How the locator is read, with `rawId` and `locator`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolver: Option<String>,
    /// Whether to show the bytes of licensed sources too; false unless asked.
    pub allow_licensed: bool,
}

/// What the service answered, as it answered it: an object the server passes on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = Object)]
pub struct AccountingDocument(pub JsonMap);

/// Whether the accounting data service is there, and what it serves
/// (`getAccountingDataStatus`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountingDataStatus {
    /// Whether the server's operator configured the service
    /// (`FVOCI_ACCOUNTING_DATA_URL`). When false, nothing else is said.
    pub configured: bool,
    /// The service's answer about its health.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<AccountingDocument>,
    /// The release the service serves now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<AccountingDocument>,
}

/// A request member that is not as it must be: its name and why.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct InvalidAccountingRequest {
    /// The member, as the wire names it.
    pub field: &'static str,
    /// What is wrong with it.
    pub message: &'static str,
}

const fn invalid(field: &'static str, message: &'static str) -> InvalidAccountingRequest {
    InvalidAccountingRequest { field, message }
}

/// Whether `text` is an identifier the service may have given out: 1 to 128 ASCII
/// letters, digits, and `_`, `-`, `.`, `:`, `/`.
#[must_use]
pub fn is_accounting_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= ACCOUNTING_TOKEN_MAX_CHARS
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':' | b'/'))
}

fn token(field: &'static str, text: &str) -> Result<(), InvalidAccountingRequest> {
    if is_accounting_token(text) {
        Ok(())
    } else {
        Err(invalid(
            field,
            "must be 1-128 ASCII letters, digits, '_', '-', '.', ':' or '/'",
        ))
    }
}

fn optional_token(
    field: &'static str,
    text: Option<&String>,
) -> Result<(), InvalidAccountingRequest> {
    text.map_or(Ok(()), |text| token(field, text))
}

/// Whether `text` is a period: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`, in digits.
fn is_period(text: &str) -> bool {
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    let mut parts = text.split('-');
    let year = parts.next().is_some_and(|year| digits(year, 4));
    let rest: Vec<&str> = parts.collect();
    year && rest.len() <= 2 && rest.iter().all(|part| digits(part, 2))
}

/// Refuses a list that is empty or longer than `most`, or names an item twice or one
/// that is no identifier.
fn tokens(
    field: &'static str,
    items: &[String],
    most: usize,
) -> Result<(), InvalidAccountingRequest> {
    if items.len() > most {
        return Err(invalid(field, "names too many"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for item in items {
        token(field, item)?;
        if !seen.insert(item.as_str()) {
            return Err(invalid(field, "must name each once"));
        }
    }
    Ok(())
}

impl AccountingSpec {
    /// Checks the specification's shape and bounds.
    ///
    /// # Errors
    ///
    /// Returns the first member that is not as it must be.
    pub fn check(&self) -> Result<(), InvalidAccountingRequest> {
        if self.variables.is_empty() {
            return Err(invalid("variables", "must name 1-64 variables"));
        }
        tokens("variables", &self.variables, ACCOUNTING_MAX_VARIABLES)?;
        tokens("corpCodes", &self.corp_codes, ACCOUNTING_MAX_CORP_CODES)?;
        optional_token("releaseId", self.release_id.as_ref())?;
        optional_token("curatedView", self.curated_view.as_ref())?;
        optional_token("basis", self.basis.as_ref())?;
        optional_token("selectionPolicy", self.selection_policy.as_ref())?;
        optional_token("missingPolicy", self.missing_policy.as_ref())?;
        optional_token("dictionaryVersion", self.dictionary_version.as_ref())?;
        for (field, period) in [
            ("periodFrom", &self.period_from),
            ("periodTo", &self.period_to),
        ] {
            if period.as_deref().is_some_and(|period| !is_period(period)) {
                return Err(invalid(field, "must be YYYY, YYYY-MM or YYYY-MM-DD"));
            }
        }
        if let (Some(from), Some(to)) = (&self.period_from, &self.period_to)
            && (from.len() != to.len() || from > to)
        {
            return Err(invalid(
                "periodTo",
                "must be written as periodFrom is, and not before it",
            ));
        }
        Ok(())
    }
}

impl AccountingExtraction {
    /// Checks that the extraction has a specification or its TOML text, not both, and
    /// that it is within its bounds.
    ///
    /// # Errors
    ///
    /// Returns the first member that is not as it must be.
    pub fn check(&self) -> Result<(), InvalidAccountingRequest> {
        match (&self.spec, &self.spec_toml) {
            (Some(spec), None) => spec.check(),
            (None, Some(text)) => {
                let fits = !text.trim().is_empty()
                    && text.len() <= ACCOUNTING_SPEC_TOML_MAX_BYTES
                    && !text.contains('\0');
                if fits {
                    Ok(())
                } else {
                    Err(invalid(
                        "specToml",
                        "must be 1 byte to 64 KiB of text without NUL",
                    ))
                }
            }
            _ => Err(invalid("spec", "give either spec or specToml")),
        }
    }
}

impl AccountingPreviewRequest {
    /// Checks the extraction and the limit.
    ///
    /// # Errors
    ///
    /// Returns the first member that is not as it must be.
    pub fn check(&self) -> Result<(), InvalidAccountingRequest> {
        self.extraction.check()?;
        if self.limit == 0 || self.limit > ACCOUNTING_PREVIEW_MAX_ROWS {
            return Err(invalid("limit", "must be 1-500"));
        }
        Ok(())
    }
}

impl AccountingLineageRequest {
    /// Checks that the request names an observation of a table, or raw bytes at a
    /// locator with its resolver, and not both.
    ///
    /// # Errors
    ///
    /// Returns the first member that is not as it must be.
    pub fn check(&self) -> Result<(), InvalidAccountingRequest> {
        let raw = (&self.raw_id, &self.locator, &self.resolver);
        match (&self.table, &self.obs_id, raw) {
            (Some(table), Some(obs_id), (None, None, None)) => {
                token("table", table)?;
                token("obsId", obs_id)
            }
            (None, None, (Some(raw_id), Some(locator), Some(resolver))) => {
                token("rawId", raw_id)?;
                token("resolver", resolver)?;
                let fits = !locator.is_empty()
                    && locator.chars().count() <= ACCOUNTING_LOCATOR_MAX_CHARS
                    && !locator.chars().any(char::is_control);
                if fits {
                    Ok(())
                } else {
                    Err(invalid(
                        "locator",
                        "must be 1-512 characters without control characters",
                    ))
                }
            }
            _ => Err(invalid(
                "table",
                "name either table and obsId, or rawId, locator and resolver",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> AccountingSpec {
        AccountingSpec {
            variables: vec!["v1".to_owned(), "v2".to_owned()],
            curated_view: Some("panel_a".to_owned()),
            period_from: Some("2020".to_owned()),
            period_to: Some("2023".to_owned()),
            ..AccountingSpec::default()
        }
    }

    #[test]
    fn a_spec_is_held_to_its_shape_and_bounds() {
        assert_eq!(spec().check(), Ok(()));
        let cases: [(&str, fn(&mut AccountingSpec)); 8] = [
            ("curatedView", |s| s.curated_view = Some("a b".to_owned())),
            ("variables", |s| s.variables.clear()),
            ("variables", |s| s.variables.push("v1".to_owned())),
            ("variables", |s| {
                s.variables = (0..65).map(|n| format!("v{n}")).collect();
            }),
            ("corpCodes", |s| s.corp_codes = vec!["C1".to_owned(); 2]),
            ("periodFrom", |s| s.period_from = Some("20".to_owned())),
            ("periodTo", |s| s.period_to = Some("2019".to_owned())),
            ("periodTo", |s| s.period_to = Some("2023-01".to_owned())),
        ];
        for (field, change) in cases {
            let mut asked = spec();
            change(&mut asked);
            assert_eq!(asked.check().map_err(|e| e.field), Err(field), "{asked:?}");
        }
    }

    #[test]
    fn an_extraction_is_a_spec_or_its_text_and_not_both() {
        let of = |spec: Option<AccountingSpec>, text: Option<&str>| AccountingExtraction {
            spec,
            spec_toml: text.map(str::to_owned),
        };
        assert!(of(Some(spec()), None).check().is_ok());
        assert!(of(None, Some("[spec]")).check().is_ok());
        for wrong in [
            of(None, None),
            of(Some(spec()), Some("[spec]")),
            of(None, Some(" ")),
        ] {
            assert!(wrong.check().is_err(), "{wrong:?}");
        }
        let long = "x".repeat(ACCOUNTING_SPEC_TOML_MAX_BYTES + 1);
        assert!(of(None, Some(&long)).check().is_err());
    }

    #[test]
    fn a_preview_asks_one_to_five_hundred_rows() {
        let preview = |limit| AccountingPreviewRequest {
            extraction: AccountingExtraction {
                spec: Some(spec()),
                spec_toml: None,
            },
            limit,
            allow_licensed: false,
        };
        assert!(preview(1).check().is_ok());
        assert!(preview(ACCOUNTING_PREVIEW_MAX_ROWS).check().is_ok());
        for limit in [0, ACCOUNTING_PREVIEW_MAX_ROWS + 1] {
            assert_eq!(preview(limit).check().map_err(|e| e.field), Err("limit"));
        }
    }

    #[test]
    fn a_lineage_names_an_observation_or_raw_bytes_and_not_both() {
        let observation = AccountingLineageRequest {
            table: Some("t".to_owned()),
            obs_id: Some("o-1".to_owned()),
            ..AccountingLineageRequest::default()
        };
        assert!(observation.check().is_ok());
        let raw = AccountingLineageRequest {
            raw_id: Some("raw:demo/r-1".to_owned()),
            locator: Some("/doc/part[2]@12..40".to_owned()),
            resolver: Some("xml_path".to_owned()),
            ..AccountingLineageRequest::default()
        };
        assert!(raw.check().is_ok());
        let both = AccountingLineageRequest {
            raw_id: raw.raw_id.clone(),
            locator: raw.locator.clone(),
            resolver: raw.resolver.clone(),
            ..observation.clone()
        };
        assert!(both.check().is_err());
        assert!(AccountingLineageRequest::default().check().is_err());
        let no_resolver = AccountingLineageRequest {
            resolver: None,
            ..raw.clone()
        };
        assert!(no_resolver.check().is_err());
        let control = AccountingLineageRequest {
            locator: Some("a\nb".to_owned()),
            ..raw
        };
        assert_eq!(control.check().map_err(|e| e.field), Err("locator"));
    }
}

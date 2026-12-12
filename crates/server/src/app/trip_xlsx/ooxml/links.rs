//! The links of a sheet's cells (`<hyperlinks>`): which cell names which web address.

use std::collections::HashMap;
use std::sync::Arc;

use fvoci_model::is_web_url;

use super::{charge, find_tag_start, xml_attr};
use crate::error::AppError;

/// The web address each cell of `xml` links to through the sheet's relationships `rels`.
///
/// An address is made once and shared by every cell that names it, so a sheet that
/// links many cells to one long address holds it once; and each cell's entry is charged
/// against `budget` as it is kept, as the cells themselves are.
///
/// # Errors
///
/// Refuses the workbook (422) once the entries pass what is left of `budget`.
pub(super) fn parse_sheet_hyperlinks(
    xml: &str,
    rels: &HashMap<String, String>,
    budget: &mut usize,
) -> Result<HashMap<String, Arc<str>>, AppError> {
    let mut targets: HashMap<&str, Arc<str>> = HashMap::new();
    let mut links = HashMap::new();
    let mut rest = xml;
    while let Some(pos) = find_tag_start(rest, "hyperlink") {
        rest = &rest[pos..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..=end];
        if let (Some(cell_ref), Some(rid)) = (xml_attr(tag, "ref"), xml_attr(tag, "r:id"))
            && let Some(target) = rels.get(&rid).map(|target| target.trim())
            && is_web_url(target)
        {
            let target = Arc::clone(targets.entry(target).or_insert_with(|| Arc::from(target)));
            charge(budget, cell_ref.len() + size_of::<(String, Arc<str>)>())?;
            links.insert(cell_ref.to_ascii_uppercase(), target);
        }
        rest = &rest[end + 1..];
    }
    Ok(links)
}

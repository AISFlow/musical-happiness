//! Atomic document-order `PROPPATCH` handler and shared live/dead property validation.

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use fvoci_webdav::{
    DavSegment, Href, LiveName, MultiStatus, Precondition, Prop, PropResult, Property,
    PropertyChange, PropertyUpdate, Status,
};

use super::if_guard::{LockTarget, Taken, check_if_and_locks};
use super::{
    DavContext, ancestor_href_map, body_error_response, dav_precondition_response, href_for_node,
    read_bounded_xml, xml_response,
};
use crate::app::dav::{DavDeadPropOp, DavLiveUpdate, DavProppatchOutcome, DisplayNameChange};

/// Handles `PROPPATCH` atomically in document order, returning `207 Multi-Status` with
/// `403 <D:cannot-modify-protected-property/>` or `507 <D:sufficient-disk-space/>` +
/// `424 Failed Dependency` on any rejection.
pub(super) async fn handle_proppatch(
    ctx: &DavContext,
    req_headers: &HeaderMap,
    body: Body,
) -> Response {
    if !ctx.root_access.can_write {
        return StatusCode::FORBIDDEN.into_response();
    }
    let raw = match read_bounded_xml(body).await {
        Ok(bytes) => bytes,
        Err(resp) => return resp.into_response(),
    };
    let update = match PropertyUpdate::parse(&raw) {
        Ok(u) => u,
        Err(err) => return body_error_response(&err),
    };
    let resolved = match ctx.resolve_target().await {
        Ok(r) => r,
        Err(resp) => return resp.into_response(),
    };
    let Some(target) = &resolved.node else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let href = match href_for_node(ctx, &ctx.segments, target.kind) {
        Ok(h) => h,
        Err(resp) => return resp.into_response(),
    };
    let lock_target = LockTarget {
        taken: Taken::Node,
        ancestor_ids: &resolved.ancestor_ids,
        node: Some(target),
        check_subtree: false,
        check_parent_membership: false,
        fallback_href: href.clone(),
        href_map: ancestor_href_map(ctx, &resolved.ancestor_ids, Some((target, &href))),
        name: &target.name,
    };
    let checks = match check_if_and_locks(ctx, req_headers, &resolved, &[lock_target]).await {
        Ok(checks) => checks,
        Err(resp) => return resp.into_response(),
    };
    let targets = checks.targets();

    let mut ops: Vec<DavDeadPropOp<'_>> = Vec::new();
    let mut live_display = DisplayNameChange::Keep;
    let mut live_ct: Option<String> = None;
    for (idx, change) in update.changes().iter().enumerate() {
        if let Err((status, pre)) =
            validate_prop_change(change, &mut ops, &mut live_display, &mut live_ct)
        {
            return proppatch_failure_response(&href, update.changes(), idx, status, pre.as_ref());
        }
    }

    let live_patch = DavLiveUpdate {
        display_name: &live_display,
        content_type: live_ct.as_deref(),
    };
    match ctx
        .org_app()
        .proppatch_dav_node(&target.id, &ops, live_patch, &checks.guard(&targets))
        .await
    {
        Ok(DavProppatchOutcome::Applied) => {
            let results: Vec<PropResult<'_>> = update
                .changes()
                .iter()
                .map(|c| PropResult {
                    prop: Prop::Name(c.name()),
                    status: Status::Ok,
                    error: None,
                })
                .collect();
            finish_multistatus(&href, &results)
        }
        Ok(DavProppatchOutcome::PropsTooLarge) => {
            let last_idx = update.changes().len().saturating_sub(1);
            proppatch_failure_response(
                &href,
                update.changes(),
                last_idx,
                Status::InsufficientStorage,
                Some(&Precondition::SufficientDiskSpace),
            )
        }
        Err(err) => ctx.write_failed(err),
    }
}

/// Validates one `PROPPATCH` or extended `MKCOL` property instruction in document order.
pub(super) fn validate_prop_change<'a>(
    change: &'a PropertyChange,
    ops: &mut Vec<DavDeadPropOp<'a>>,
    live_display: &mut DisplayNameChange,
    live_ct: &mut Option<String>,
) -> Result<(), (Status, Option<Precondition>)> {
    match change {
        PropertyChange::TooLarge(_) => Err((
            Status::InsufficientStorage,
            Some(Precondition::SufficientDiskSpace),
        )),
        PropertyChange::Set(prop) => {
            if let Some(live) = prop.name().live() {
                return validate_live_set(live, prop, live_display, live_ct);
            }
            if prop.name().local_name().chars().count() > DavDeadPropOp::MAX_NAME_CHARS {
                return Err((Status::BadRequest, None));
            }
            ops.push(DavDeadPropOp::Set {
                namespace: prop.name().namespace(),
                local_name: prop.name().local_name(),
                value_xml: prop.as_xml(),
            });
            Ok(())
        }
        PropertyChange::Remove(name) => {
            if let Some(live) = name.live() {
                if live == LiveName::DisplayName {
                    *live_display = DisplayNameChange::Clear;
                    return Ok(());
                }
                return Err((
                    Status::Forbidden,
                    Some(Precondition::CannotModifyProtectedProperty),
                ));
            }
            ops.push(DavDeadPropOp::Remove {
                namespace: name.namespace(),
                local_name: name.local_name(),
            });
            Ok(())
        }
    }
}

fn validate_live_set(
    live: LiveName,
    prop: &Property,
    live_display: &mut DisplayNameChange,
    live_ct: &mut Option<String>,
) -> Result<(), (Status, Option<Precondition>)> {
    match live {
        LiveName::DisplayName => {
            let raw = prop.text().ok_or((Status::Conflict, None))?;
            if raw.is_empty() {
                *live_display = DisplayNameChange::Clear;
                return Ok(());
            }
            let clean =
                DavSegment::parse_name_write(raw).map_err(|_| (Status::BadRequest, None))?;
            *live_display = DisplayNameChange::Set(clean.into_string());
            Ok(())
        }
        LiveName::GetContentType => {
            let raw = prop.text().ok_or((Status::Conflict, None))?.trim();
            if raw.is_empty() || raw.len() > 255 || raw.chars().any(char::is_control) {
                return Err((Status::BadRequest, None));
            }
            *live_ct = Some(raw.to_owned());
            Ok(())
        }
        _ => Err((
            Status::Forbidden,
            Some(Precondition::CannotModifyProtectedProperty),
        )),
    }
}

fn proppatch_failure_response(
    href: &Href,
    changes: &[PropertyChange],
    failed_idx: usize,
    status: Status,
    pre: Option<&Precondition>,
) -> Response {
    let results: Vec<PropResult<'_>> = changes
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if i == failed_idx {
                PropResult {
                    prop: Prop::Name(c.name()),
                    status,
                    error: pre.cloned(),
                }
            } else {
                PropResult {
                    prop: Prop::Name(c.name()),
                    status: Status::FailedDependency,
                    error: None,
                }
            }
        })
        .collect();
    finish_multistatus(href, &results)
}

fn finish_multistatus(href: &Href, results: &[PropResult<'_>]) -> Response {
    let mut ms = MultiStatus::new();
    if ms.properties(href, results).is_err() {
        return dav_precondition_response(
            StatusCode::INSUFFICIENT_STORAGE,
            &Precondition::SufficientDiskSpace,
        );
    }
    match ms.finish() {
        Ok(bytes) => xml_response(StatusCode::MULTI_STATUS, bytes),
        Err(_) => dav_precondition_response(
            StatusCode::INSUFFICIENT_STORAGE,
            &Precondition::SufficientDiskSpace,
        ),
    }
}

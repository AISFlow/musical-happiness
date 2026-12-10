//! Page and container appearances: bounded emoji/icon tokens, closed semantic gradient
//! presets, and magic-byte-verified uploaded cover images with vertical focal position.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::refusal::{RefusalReason, Refusals};

/// Maximum Unicode scalar count for an appearance icon (`char_length(icon) <= 32`).
pub const APPEARANCE_ICON_MAX_CHARS: usize = 32;

/// Maximum uploaded cover image byte size (`5 MiB`).
pub const COVER_MAX_BYTES: u64 = 5 * 1024 * 1024;

/// Default vertical focal position (`50%`).
pub const DEFAULT_COVER_POSITION: u8 = 50;

/// Maximum vertical focal position (`100%`).
pub const MAX_COVER_POSITION: u8 = 100;

/// What an appearance row decorates (`container` or `block`).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceTargetKind {
    /// A workspace container (`Wiki`, `Board`, `Course`, `Diary`, `Trip`).
    Container,
    /// A block (`Page`, `Card`, `Unit`, `Entry`).
    Block,
}

/// Error parsing [`AppearanceTargetKind`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown appearance target kind {0:?}")]
pub struct UnknownAppearanceTargetKind(pub String);

words!(
    AppearanceTargetKind,
    UnknownAppearanceTargetKind,
    Container => "container",
    Block => "block",
);

/// Which kind of cover banner an appearance displays.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CoverKind {
    /// No cover banner.
    #[default]
    None,
    /// One of the 10 closed semantic gradient presets.
    Gradient,
    /// A refcounted uploaded image blob.
    Blob,
}

/// Error parsing [`CoverKind`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown cover kind {0:?}")]
pub struct UnknownCoverKind(pub String);

words!(
    CoverKind,
    UnknownCoverKind,
    None => "none",
    Gradient => "gradient",
    Blob => "blob",
);

/// Closed whitelist of 10 semantic gradient cover tokens mapped to theme CSS variables.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CoverPreset {
    /// Cool neutral slate gradient.
    Slate,
    /// Warm paper sand gradient.
    Sand,
    /// Terracotta sunset gradient.
    Sunset,
    /// Golden amber gradient.
    Amber,
    /// Soft botanical sage gradient.
    Sage,
    /// Deep pine forest gradient.
    Forest,
    /// Calm coastal ocean gradient.
    Ocean,
    /// Twilight indigo gradient.
    Indigo,
    /// Muted plum gradient.
    Plum,
    /// Dusty rose gradient.
    Rose,
}

/// Error parsing [`CoverPreset`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unknown cover preset {0:?}")]
pub struct UnknownCoverPreset(pub String);

words!(
    CoverPreset,
    UnknownCoverPreset,
    Slate => "slate",
    Sand => "sand",
    Sunset => "sunset",
    Amber => "amber",
    Sage => "sage",
    Forest => "forest",
    Ocean => "ocean",
    Indigo => "indigo",
    Plum => "plum",
    Rose => "rose",
);

/// Closed set of raster image MIME types accepted for cover uploads (SVG excluded).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    utoipa::ToSchema,
)]
pub enum CoverMime {
    /// `image/png`
    #[serde(rename = "image/png")]
    Png,
    /// `image/jpeg`
    #[serde(rename = "image/jpeg")]
    Jpeg,
    /// `image/webp`
    #[serde(rename = "image/webp")]
    Webp,
    /// `image/gif`
    #[serde(rename = "image/gif")]
    Gif,
    /// `image/avif`
    #[serde(rename = "image/avif")]
    Avif,
}

/// Error parsing [`CoverMime`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unsupported cover image type {0:?}")]
pub struct UnknownCoverMime(pub String);

words!(
    CoverMime,
    UnknownCoverMime,
    Png => "image/png",
    Jpeg => "image/jpeg",
    Webp => "image/webp",
    Gif => "image/gif",
    Avif => "image/avif",
);

impl CoverMime {
    /// Sniffs the leading magic bytes of an uploaded cover image, rejecting SVG/XML/HTML
    /// and unknown formats regardless of declared `Content-Type`.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::Png);
        }
        if bytes.starts_with(b"\xff\xd8\xff") {
            return Some(Self::Jpeg);
        }
        if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return Some(Self::Webp);
        }
        if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            return Some(Self::Gif);
        }
        if bytes.len() >= 12
            && &bytes[4..8] == b"ftyp"
            && matches!(&bytes[8..12], b"avif" | b"avis")
        {
            return Some(Self::Avif);
        }
        None
    }
}

/// Appearance state of a container or block (`icon` + `cover`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PageAppearance {
    /// Workspace identifier owning the target.
    pub workspace_id: String,
    /// Target kind (`container` or `block`).
    pub target_kind: AppearanceTargetKind,
    /// Target identifier.
    pub target_id: String,
    /// Optional emoji or short icon token (`1..=32` chars).
    pub icon: Option<String>,
    /// Active cover banner mode (`none`, `gradient`, or `blob`).
    pub cover_kind: CoverKind,
    /// Gradient preset when `cover_kind == CoverKind::Gradient`.
    pub cover_preset: Option<CoverPreset>,
    /// Verified raster MIME type when `cover_kind == CoverKind::Blob`.
    pub cover_mime: Option<CoverMime>,
    /// Vertical focal point percentage (`0..=100`, default `50`).
    #[schema(minimum = 0, maximum = 100)]
    pub cover_position: u8,
    /// Last update timestamp in milliseconds since the Unix epoch (`0` when unset).
    pub updated_at: i64,
}

impl PageAppearance {
    /// Default unset appearance for a target (`icon = null`, `coverKind = "none"`, `50%`).
    #[must_use]
    pub fn empty(
        workspace_id: impl Into<String>,
        target_kind: AppearanceTargetKind,
        target_id: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            target_kind,
            target_id: target_id.into(),
            icon: None,
            cover_kind: CoverKind::None,
            cover_preset: None,
            cover_mime: None,
            cover_position: DEFAULT_COVER_POSITION,
            updated_at: 0,
        }
    }
}

/// Request body for `PUT /w/{workspaceId}/appearances/{targetKind}/{targetId}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutAppearanceRequest {
    /// Optional icon update: omitted keeps current icon, `null` or `""` clears it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<String>)]
    pub icon: Option<Option<String>>,
    /// Optional cover mode update (`none`, `gradient`, or `blob` when retaining existing blob).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_kind: Option<CoverKind>,
    /// Optional gradient preset (`null` clears; setting a preset implies `gradient` unless `coverKind` overrides).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<CoverPreset>)]
    pub cover_preset: Option<Option<CoverPreset>>,
    /// Optional vertical focal position (`0..=100`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 0, maximum = 100)]
    pub cover_position: Option<u8>,
}

/// Whether the target currently has an uploaded cover blob attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExistingCoverBlob {
    /// An uploaded cover blob is currently attached.
    Present,
    /// No uploaded cover blob is currently attached.
    Absent,
}

/// Validated target state produced by applying [`PutAppearanceRequest`] to existing fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAppearancePut {
    /// Resulting icon (`None` clears).
    pub icon: Option<String>,
    /// Resulting cover mode.
    pub cover_kind: CoverKind,
    /// Resulting gradient preset (`Some` iff `cover_kind == Gradient`).
    pub cover_preset: Option<CoverPreset>,
    /// Resulting vertical focal position (`0..=100`).
    pub cover_position: u8,
}

impl PutAppearanceRequest {
    /// Resolves and validates this patch against the target's current stored appearance.
    ///
    /// # Errors
    ///
    /// Returns field-level [`Refusals`] if `icon` exceeds 32 chars or contains control/bidi
    /// characters, `cover_position > 100`, `cover_kind = gradient` lacks a preset, or
    /// `cover_kind = blob` is requested when no cover blob is currently attached.
    pub fn resolve(
        &self,
        current_icon: Option<&str>,
        current_kind: CoverKind,
        current_preset: Option<CoverPreset>,
        existing_blob: ExistingCoverBlob,
        current_position: u8,
    ) -> Result<ResolvedAppearancePut, Refusals> {
        let mut refusals = Refusals::new();
        let icon = match &self.icon {
            None => current_icon.map(str::to_owned),
            Some(None) => None,
            Some(Some(raw)) => validate_appearance_icon(raw, &mut refusals),
        };
        let cover_position = match self.cover_position {
            None => current_position,
            Some(pos) if pos <= MAX_COVER_POSITION => pos,
            Some(_) => {
                refusals.refuse(
                    "coverPosition",
                    RefusalReason::Invalid,
                    "coverPosition must be between 0 and 100",
                );
                current_position
            }
        };
        let next_kind = self.cover_kind.unwrap_or(match &self.cover_preset {
            Some(Some(_)) => CoverKind::Gradient,
            Some(None) if current_kind == CoverKind::Gradient => CoverKind::None,
            _ => current_kind,
        });
        let cover_preset = match next_kind {
            CoverKind::None => None,
            CoverKind::Gradient => {
                let candidate = match self.cover_preset {
                    Some(opt) => opt,
                    None => current_preset,
                };
                if candidate.is_none() {
                    refusals.refuse(
                        "coverPreset",
                        RefusalReason::Required,
                        "coverPreset is required when coverKind is 'gradient'",
                    );
                }
                candidate
            }
            CoverKind::Blob => {
                if existing_blob == ExistingCoverBlob::Absent {
                    refusals.refuse(
                        "coverKind",
                        RefusalReason::Invalid,
                        "upload a cover image before setting coverKind to 'blob'",
                    );
                }
                None
            }
        };
        refusals.into_result()?;
        Ok(ResolvedAppearancePut {
            icon,
            cover_kind: next_kind,
            cover_preset,
            cover_position,
        })
    }
}

/// Validates and trims an appearance icon token (`<= 32` scalar values, no control/bidi spoofing).
pub fn validate_appearance_icon(raw: &str, refusals: &mut Refusals) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() > APPEARANCE_ICON_MAX_CHARS {
        refusals.refuse(
            "icon",
            RefusalReason::TooLong,
            format!("icon is at most {APPEARANCE_ICON_MAX_CHARS} characters"),
        );
        return None;
    }
    if trimmed.chars().any(is_disallowed_in_icon) {
        refusals.refuse(
            "icon",
            RefusalReason::InvalidCharacters,
            "icon contains control or direction-override characters",
        );
        return None;
    }
    Some(trimmed.to_owned())
}

const fn is_disallowed_in_icon(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_raster_magic_bytes_and_rejects_svg() {
        assert_eq!(
            CoverMime::sniff(b"\x89PNG\r\n\x1a\nrest"),
            Some(CoverMime::Png)
        );
        assert_eq!(
            CoverMime::sniff(b"\xff\xd8\xff\xe0rest"),
            Some(CoverMime::Jpeg)
        );
        assert_eq!(
            CoverMime::sniff(b"RIFF\x24\x00\x00\x00WEBPVP8 "),
            Some(CoverMime::Webp)
        );
        assert_eq!(CoverMime::sniff(b"GIF89a..."), Some(CoverMime::Gif));
        assert_eq!(
            CoverMime::sniff(b"\x00\x00\x00\x1cftypavif\x00\x00\x00\x00"),
            Some(CoverMime::Avif)
        );
        assert_eq!(
            CoverMime::sniff(b"<svg xmlns=\"http://www.w3.org/2000/svg\">"),
            None
        );
        assert_eq!(CoverMime::sniff(b"<!DOCTYPE html>"), None);
    }

    #[test]
    fn allows_zwj_emoji_and_rejects_overlong_or_bidi_icons() {
        let mut ok = Refusals::new();
        assert_eq!(
            validate_appearance_icon(" 👩🏽‍💻 ", &mut ok).as_deref(),
            Some("👩🏽‍💻")
        );
        assert!(ok.into_result().is_ok());

        let mut bad = Refusals::new();
        assert_eq!(validate_appearance_icon(&"a".repeat(33), &mut bad), None);
        assert!(bad.into_result().is_err());

        let mut bidi = Refusals::new();
        assert_eq!(validate_appearance_icon("📄\u{202E}evil", &mut bidi), None);
        assert!(bidi.into_result().is_err());
    }
}

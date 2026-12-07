//! 1-click atomic workspace starter templates (`EDU`, `IRB`, `TEAM`).

use serde::{Deserialize, Serialize};

use crate::board_form::BoardForm;
use crate::container::{Container, ContainerVisibility};

/// Built-in multi-container starter template presets created atomically in one click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StarterTemplatePreset {
    /// Academic lab seminar schedule board + lab handbook & reading-group wiki.
    EduLabSeminar,
    /// University IRB non-PII participant screening board + immutable consent intake form + protocol wiki.
    IrbRecruitment,
    /// Engineering/team sprint kanban board + ADR decisions & incident runbook wiki.
    TeamProject,
}

impl StarterTemplatePreset {
    /// Stable `snake_case` wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EduLabSeminar => "edu_lab_seminar",
            Self::IrbRecruitment => "irb_recruitment",
            Self::TeamProject => "team_project",
        }
    }
}

/// Request payload for creating a 1-click atomic starter template kit in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateStarterTemplateRequest {
    /// Starter kit preset to materialize atomically.
    pub preset: StarterTemplatePreset,
    /// Optional visibility applied to all created containers (defaults to `private`).
    #[serde(default)]
    pub visibility: Option<ContainerVisibility>,
}

/// Containers and optional intake form atomically materialized by a starter template.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StarterTemplateCreated {
    /// The preset that was materialized.
    pub preset: StarterTemplatePreset,
    /// Newly created containers in creation order (primary board first, followed by wiki).
    pub containers: Vec<Container>,
    /// Preconfigured immutable-consent intake form (present for `irb_recruitment`).
    pub form: Option<BoardForm>,
}

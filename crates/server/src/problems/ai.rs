//! The descriptions of the reasons of the AI assistant.

use crate::error::Reason;

/// The descriptions of the reasons of the AI assistant.
pub(super) fn describe_ai(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::AiDisabled => {
            "Status 403 from `aiAssist`, `aiAskWorkspace` and `aiAutofillBoard`: the \
             organization's administrators have not turned the AI assistant on \
             (`putOrgAiSettings`), or a user's own space, which has none. Nothing was sent to \
             the provider."
        }
        Reason::AiNotConfigured => {
            "Status 503 from `aiAssist`, `aiAskWorkspace` and `aiAutofillBoard`: the \
             organization turned the assistant on, but stores no API key of its own and the \
             server's operator gives none (`anthropic_api_key`). An administrator stores one; \
             nothing was sent."
        }
        Reason::AiKeyUnreadable => {
            "Status 503 from `aiAssist`, `aiAskWorkspace`, `aiAutofillBoard` and `testOrgAi`: \
             the organization's API key was \
             sealed with another `FVOCI_SECRET_KEY` than the server has now, and does not \
             open. The operator's key is not used in its place. An administrator stores \
             the key again."
        }
        Reason::AiUnavailable => {
            "Status 503 from `aiAssist` before the answer begins, `aiAskWorkspace`, or \
             `aiAutofillBoard` when no card got an answer: the provider could not be reached, \
             did not answer in time, refused the key, knows no such model, or asks to try \
             later. In a stream that began, an `error` event with this reason; for a card of \
             an autofill that others were answered for, the card's `reason`. Nothing of the \
             block was changed; try again later. The server's log says which, by name."
        }
        Reason::AiRefused => {
            "Status 409 from `aiAssist` or `aiAskWorkspace`, or from `aiAutofillBoard` when \
             no card got an answer (otherwise a card's `reason`), or an `error` event of a \
             stream: the model declined to answer the request, and no fallback model did. \
             What was streamed before is not to be used. Nothing of the block was changed."
        }
        Reason::AiRateLimited => {
            "Status 429 from `aiAssist`, `aiAskWorkspace` (every ask, also one that matches \
             nothing), `aiAutofillBoard` (each card asked) and `testOrgAi`: the person (in \
             every organization \
             together, `ai_requests_per_user_hour`) or the organization's members together \
             (`ai_requests_per_org_hour`) asked the assistant as often in the last hour as \
             they may. `Retry-After` says when there is room again."
        }
        Reason::AiUrlRefused => {
            "Status 400 from `putOrgAiSettings` or `testOrgAi`: the base URL for an \
             organization's `openai_compatible` provider is not an HTTPS URL without \
             credentials, query, or fragment, points to a non-public address, or points to \
             a disallowed host. Nothing was stored or sent."
        }
        Reason::AiProviderNotAllowed => {
            "Status 403 from `putOrgAiSettings`, `testOrgAi`, `aiAssist`, `aiAskWorkspace`, \
             or `aiAutofillBoard`: the `opencode` provider is only allowed for the instance \
             organization or organizations holding an active written approval from OpenCode. \
             Nothing was stored or sent."
        }
        Reason::AiMemberRequired => {
            "Status 403 from `aiAssist`, `aiAskWorkspace`, or `aiAutofillBoard`: only \
             members of the organization may use the organization's `opencode` provider."
        }
        Reason::AiModelNotAllowed => {
            "Status 403 from `aiAssist`, `aiAskWorkspace`, or `aiAutofillBoard`: the \
             provider refused the model from this client (for example `OpenCode` free-tier \
             models that only answer inside OpenCode itself)."
        }
        _ => return None,
    })
}

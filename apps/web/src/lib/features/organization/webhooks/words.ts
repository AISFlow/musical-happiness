/** What the webhooks screen calls an event, a delivery's state, a failure and a refusal. */
import { m } from '$lib/i18n/paraglide/messages.js';
import { isBackendError } from '$lib/state/backend.ts';
import type {
  WebhookDeliveryError,
  WebhookDeliveryState,
  WebhookEventType,
  WebhookPayloadFormat,
} from '$lib/state/org-webhooks.ts';

const EVENTS: Record<WebhookEventType | 'webhook.test', () => string> = {
  'card.created': m.org_webhooks_event_card_created,
  'card.updated': m.org_webhooks_event_card_updated,
  'card.deleted': m.org_webhooks_event_card_deleted,
  'comment.added': m.org_webhooks_event_comment_added,
  'form.submitted': m.org_webhooks_event_form_submitted,
  'member.joined': m.org_webhooks_event_member_joined,
  'member.left': m.org_webhooks_event_member_left,
  'webhook.test': m.org_webhooks_event_test,
};

/** An event's name; one the app does not know by its wire name. */
export function eventLabel(type: string): string {
  return type in EVENTS ? EVENTS[type as keyof typeof EVENTS]() : type;
}

const FORMATS: Record<WebhookPayloadFormat, () => string> = {
  fvoci: m.org_webhooks_format_fvoci,
  slack: m.org_webhooks_format_slack,
  discord: m.org_webhooks_format_discord,
};

export function formatLabel(format: WebhookPayloadFormat): string {
  return FORMATS[format]();
}

const FORMAT_HINTS: Record<WebhookPayloadFormat, () => string> = {
  fvoci: m.org_webhooks_format_hint_fvoci,
  slack: m.org_webhooks_format_hint_slack,
  discord: m.org_webhooks_format_hint_discord,
};

export function formatHint(format: WebhookPayloadFormat): string {
  return FORMAT_HINTS[format]();
}

const STATES: Record<WebhookDeliveryState, () => string> = {
  pending: m.org_webhooks_delivery_pending,
  delivered: m.org_webhooks_delivery_delivered,
  failed: m.org_webhooks_delivery_failed,
};

export function stateLabel(state: WebhookDeliveryState): string {
  return STATES[state]();
}

const ERRORS: Record<WebhookDeliveryError, () => string> = {
  timeout: m.org_webhooks_error_timeout,
  unreachable: m.org_webhooks_error_unreachable,
  refused_address: m.org_webhooks_error_refused_address,
  status: m.org_webhooks_error_status,
  redirect: m.org_webhooks_error_redirect,
  secret_unreadable: m.org_webhooks_error_secret_unreadable,
};

export function errorLabel(error: WebhookDeliveryError): string {
  return ERRORS[error]();
}

/** Why a change was refused, as the screen tells it. */
export function refusalOf(error: unknown): string {
  if (!isBackendError(error)) return m.org_webhooks_refused_failed();
  switch (error.reason) {
    case 'webhook_url_refused':
      return m.org_webhooks_refused_url();
    case 'webhook_limit':
      return m.org_webhooks_refused_limit();
    // The plan's: webhooks not in it (an endpoint made or tested), or its own number of endpoints,
    // which is lower than the ten of every organization.
    case 'plan_limit':
      return m.org_webhooks_refused_plan_limit();
    case 'secret_key_required':
      return m.org_webhooks_refused_secret_key();
    case 'webhook_redeliveries_pending':
      return m.org_webhooks_refused_redeliveries();
    case 'webhook_test_pending':
      return m.org_webhooks_refused_test_pending();
    default:
  }
  if (error.status === 409) return m.org_webhooks_refused_off();
  if (error.status === 400) return m.org_webhooks_refused_invalid();
  if (error.status === 404) return m.org_webhooks_refused_missing();
  return m.org_webhooks_refused_failed();
}

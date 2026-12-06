/**
 * The webhooks of an organization, for its administrators: endpoints that are
 * posted its events, signed with a secret told once, and the log of what was
 * posted to each. Only the server has them; each call rejects with a
 * `BackendError`, and is 404 for anybody but an administrator.
 */

/** What an endpoint may hear of. Members join and leave the organization, not a workspace. */
export type WebhookEventType =
  | 'card.created'
  | 'card.updated'
  | 'card.deleted'
  | 'comment.added'
  | 'form.submitted'
  | 'member.joined'
  | 'member.left';

export const WEBHOOK_EVENT_TYPES: readonly WebhookEventType[] = [
  'card.created',
  'card.updated',
  'card.deleted',
  'comment.added',
  'form.submitted',
  'member.joined',
  'member.left',
];

/** The events an endpoint of one workspace may hear of: none of the organization's members. */
export function isOfAWorkspace(type: WebhookEventType): boolean {
  return !type.startsWith('member.');
}

export type WebhookPayloadFormat = 'fvoci' | 'slack' | 'discord';

export const WEBHOOK_PAYLOAD_FORMATS: readonly WebhookPayloadFormat[] = [
  'fvoci',
  'slack',
  'discord',
];

export interface WebhookEndpoint {
  id: string;
  /** Its one workspace; null for the whole organization. */
  workspaceId: string | null;
  url: string;
  description: string;
  events: WebhookEventType[];
  payloadFormat: WebhookPayloadFormat;
  enabled: boolean;
  /** Why it is off: an administrator turned it off, or it kept failing. */
  disabledReason: 'manual' | 'failing' | null;
  /** How many attempts in a row failed. */
  failures: number;
  createdAt: number;
  updatedAt: number;
  secretRotatedAt: number;
}

/** An endpoint and its secret, told this once. */
export interface IssuedWebhookEndpoint {
  endpoint: WebhookEndpoint;
  secret: string;
}

export interface NewWebhookEndpoint {
  url: string;
  description: string;
  events: WebhookEventType[];
  payloadFormat?: WebhookPayloadFormat;
  workspaceId?: string;
}

export interface WebhookEndpointPatch {
  url?: string;
  description?: string;
  events?: WebhookEventType[];
  payloadFormat?: WebhookPayloadFormat;
  enabled?: boolean;
}

export type WebhookDeliveryState = 'pending' | 'delivered' | 'failed';

export type WebhookDeliveryError =
  'timeout' | 'unreachable' | 'refused_address' | 'status' | 'redirect' | 'secret_unreadable';

/** One event's delivery to an endpoint, and how its latest attempt went. */
export interface WebhookDelivery {
  eventId: string;
  type: string;
  createdAt: number;
  state: WebhookDeliveryState;
  attempts: number;
  nextAttemptAt: number | null;
  lastAttemptAt: number | null;
  lastStatus: number | null;
  lastLatencyMs: number | null;
  lastError: WebhookDeliveryError | null;
  deliveredAt: number | null;
}

/** How many deliveries a page of the log has. */
export const DELIVERIES_PER_PAGE = 20;

export interface OrgWebhooks {
  /** The endpoints, the oldest first. */
  list(orgId: string): Promise<WebhookEndpoint[]>;
  /**
   * 400 `webhook_url_refused` for an address that is not public https, 409
   * `webhook_limit` past the most endpoints, 409 `secret_key_required` on a
   * server without its key.
   */
  create(orgId: string, endpoint: NewWebhookEndpoint): Promise<IssuedWebhookEndpoint>;
  change(orgId: string, endpointId: string, patch: WebhookEndpointPatch): Promise<WebhookEndpoint>;
  remove(orgId: string, endpointId: string): Promise<void>;
  /** A new secret; for a day the old one signs beside it, then it signs nothing. */
  rotateSecret(orgId: string, endpointId: string): Promise<IssuedWebhookEndpoint>;
  /**
   * Owes the endpoint a `webhook.test` event: the one still owed, if there is one. 409
   * if it is off.
   */
  test(orgId: string, endpointId: string): Promise<void>;
  /** One page (from 0) of its log, the newest first. */
  deliveries(orgId: string, endpointId: string, page: number): Promise<WebhookDelivery[]>;
  /**
   * Owes the endpoint the event again, with every attempt. 409 if it is off, or
   * `webhook_test_pending` for a test while another is still owed; 429
   * `webhook_redeliveries_pending` while the organization has 100 owed again.
   */
  redeliver(orgId: string, endpointId: string, eventId: string): Promise<void>;
}

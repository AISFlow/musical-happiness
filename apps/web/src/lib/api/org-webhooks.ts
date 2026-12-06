/** The organization's webhooks on the server (`/org/{orgId}/webhooks`). */
import {
  DELIVERIES_PER_PAGE,
  type IssuedWebhookEndpoint,
  type NewWebhookEndpoint,
  type OrgWebhooks,
  type WebhookDelivery,
  type WebhookEndpoint,
  type WebhookEndpointPatch,
} from '../state/org-webhooks.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

const LIST = '/api/v1/org/{orgId}/webhooks';
const ONE = '/api/v1/org/{orgId}/webhooks/{webhookId}';

export class ServerOrgWebhooks implements OrgWebhooks {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  list(orgId: string): Promise<WebhookEndpoint[]> {
    return this.#http.request<Schemas['WebhookEndpoint'][]>(LIST, { orgId });
  }

  create(orgId: string, endpoint: NewWebhookEndpoint): Promise<IssuedWebhookEndpoint> {
    const json: Schemas['NewWebhookEndpoint'] = endpoint;
    return this.#http.request<Schemas['IssuedWebhookEndpoint']>(
      LIST,
      { orgId },
      { method: 'POST', json },
    );
  }

  change(orgId: string, webhookId: string, patch: WebhookEndpointPatch): Promise<WebhookEndpoint> {
    const json: Schemas['WebhookEndpointPatch'] = patch;
    return this.#http.request<Schemas['WebhookEndpoint']>(
      ONE,
      { orgId, webhookId },
      { method: 'PATCH', json },
    );
  }

  async remove(orgId: string, webhookId: string): Promise<void> {
    await this.#http.request(ONE, { orgId, webhookId }, { method: 'DELETE' });
  }

  rotateSecret(orgId: string, webhookId: string): Promise<IssuedWebhookEndpoint> {
    return this.#http.request<Schemas['IssuedWebhookEndpoint']>(
      `${ONE}/rotate-secret`,
      { orgId, webhookId },
      { method: 'POST' },
    );
  }

  async test(orgId: string, webhookId: string): Promise<void> {
    await this.#http.request(`${ONE}/test`, { orgId, webhookId }, { method: 'POST' });
  }

  deliveries(orgId: string, webhookId: string, page: number): Promise<WebhookDelivery[]> {
    return this.#http.request<Schemas['WebhookDelivery'][]>(
      `${ONE}/deliveries`,
      { orgId, webhookId },
      { query: { page, perPage: DELIVERIES_PER_PAGE } },
    );
  }

  async redeliver(orgId: string, webhookId: string, eventId: string): Promise<void> {
    await this.#http.request(
      `${ONE}/deliveries/{eventId}/redeliver`,
      { orgId, webhookId, eventId },
      { method: 'POST' },
    );
  }
}

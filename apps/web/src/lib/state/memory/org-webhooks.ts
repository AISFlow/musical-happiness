/**
 * The organization's webhooks in memory, for the `?org=1` previews and sweeps of
 * the organization screen: nothing is posted. A test is logged as delivered at
 * once, as a receiver that answers 204 would have it; an address that is not
 * `https` is refused as the server refuses it.
 *
 * It imports no value of `../org-webhooks.ts`, only its types: a value would
 * be a module the lazy section shares with this one, and the backend that
 * every entry before sign-in loads would carry its name.
 */
import type {
  IssuedWebhookEndpoint,
  NewWebhookEndpoint,
  OrgWebhooks,
  WebhookDelivery,
  WebhookEndpoint,
  WebhookEndpointPatch,
} from '../org-webhooks.ts';
import { BackendError } from '../problems.ts';

import type { World } from './world.ts';

/** As many as the server lets an organization have. */
const MOST_ENDPOINTS = 10;

/** As many deliveries as a page of the log has: `DELIVERIES_PER_PAGE`, which a test holds it to. */
export const MEMORY_DELIVERIES_PER_PAGE = 20;

function refused(status: 400 | 409, reason: string, detail: string): BackendError {
  return new BackendError(status, { detail, reason });
}

/** What `work` answers or throws, as a promise: the backend's calls reject, never throw. */
function settle<T>(work: () => T): Promise<T> {
  try {
    return Promise.resolve(work());
  } catch (error) {
    return Promise.reject(error instanceof Error ? error : new Error(String(error)));
  }
}

function checkUrl(url: string): void {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw refused(400, 'webhook_url_refused', 'the address is not a URL with a host');
  }
  if (parsed.protocol !== 'https:') {
    throw refused(400, 'webhook_url_refused', 'the address is not https');
  }
}

export class MemoryOrgWebhooks implements OrgWebhooks {
  readonly #world: World;
  #endpoints: WebhookEndpoint[] = [];
  readonly #log = new Map<string, WebhookDelivery[]>();

  constructor(world: World) {
    this.#world = world;
  }

  #secret(): string {
    return `whsec_${this.#world.newId().replaceAll('-', '')}`;
  }

  #one(endpointId: string): WebhookEndpoint {
    const found = this.#endpoints.find((one) => one.id === endpointId);
    if (!found) throw new BackendError(404, { detail: 'webhook endpoint not found' });
    return found;
  }

  #put(endpoint: WebhookEndpoint): WebhookEndpoint {
    this.#endpoints = this.#endpoints.map((one) => (one.id === endpoint.id ? endpoint : one));
    return endpoint;
  }

  list(): Promise<WebhookEndpoint[]> {
    return Promise.resolve([...this.#endpoints]);
  }

  create(_orgId: string, made: NewWebhookEndpoint): Promise<IssuedWebhookEndpoint> {
    return settle(() => {
      checkUrl(made.url);
      const ofMembers = made.events.some((type) => type.startsWith('member.'));
      if (made.events.length === 0 || (made.workspaceId && ofMembers)) {
        throw refused(400, 'invalid_value', 'the events are not those of the endpoint');
      }
      if (this.#endpoints.length >= MOST_ENDPOINTS) {
        throw refused(409, 'webhook_limit', 'the organization has as many endpoints as it may');
      }
      const now = this.#world.now();
      const endpoint: WebhookEndpoint = {
        id: this.#world.newId(),
        workspaceId: made.workspaceId ?? null,
        url: made.url,
        description: made.description,
        events: [...made.events],
        payloadFormat: made.payloadFormat ?? 'fvoci',
        enabled: true,
        disabledReason: null,
        failures: 0,
        createdAt: now,
        updatedAt: now,
        secretRotatedAt: now,
      };
      this.#endpoints = [...this.#endpoints, endpoint];
      return { endpoint, secret: this.#secret() };
    });
  }

  change(
    _orgId: string,
    endpointId: string,
    patch: WebhookEndpointPatch,
  ): Promise<WebhookEndpoint> {
    return settle(() => {
      const endpoint = this.#one(endpointId);
      if (patch.url !== undefined) checkUrl(patch.url);
      const enabled = patch.enabled ?? endpoint.enabled;
      return this.#put({
        ...endpoint,
        ...(patch.url === undefined ? {} : { url: patch.url }),
        ...(patch.description === undefined ? {} : { description: patch.description }),
        ...(patch.events === undefined ? {} : { events: [...patch.events] }),
        ...(patch.payloadFormat === undefined ? {} : { payloadFormat: patch.payloadFormat }),
        enabled,
        disabledReason: enabled
          ? null
          : patch.enabled === false
            ? 'manual'
            : endpoint.disabledReason,
        failures: patch.enabled === true ? 0 : endpoint.failures,
        updatedAt: this.#world.now(),
      });
    });
  }

  remove(_orgId: string, endpointId: string): Promise<void> {
    return settle(() => {
      this.#one(endpointId);
      this.#endpoints = this.#endpoints.filter((one) => one.id !== endpointId);
      this.#log.delete(endpointId);
    });
  }

  rotateSecret(_orgId: string, endpointId: string): Promise<IssuedWebhookEndpoint> {
    return settle(() => {
      const now = this.#world.now();
      const endpoint = this.#put({
        ...this.#one(endpointId),
        secretRotatedAt: now,
        updatedAt: now,
      });
      return { endpoint, secret: this.#secret() };
    });
  }

  test(_orgId: string, endpointId: string): Promise<void> {
    return settle(() => {
      if (!this.#one(endpointId).enabled) {
        throw new BackendError(409, { detail: 'the webhook endpoint is turned off' });
      }
      const now = this.#world.now();
      const delivered: WebhookDelivery = {
        eventId: this.#world.newId(),
        type: 'webhook.test',
        createdAt: now,
        state: 'delivered',
        attempts: 1,
        nextAttemptAt: null,
        lastAttemptAt: now,
        lastStatus: 204,
        lastLatencyMs: 42,
        lastError: null,
        deliveredAt: now,
      };
      this.#log.set(endpointId, [delivered, ...(this.#log.get(endpointId) ?? [])]);
    });
  }

  deliveries(_orgId: string, endpointId: string, page: number): Promise<WebhookDelivery[]> {
    return settle(() => {
      this.#one(endpointId);
      const start = page * MEMORY_DELIVERIES_PER_PAGE;
      return (this.#log.get(endpointId) ?? []).slice(start, start + MEMORY_DELIVERIES_PER_PAGE);
    });
  }

  redeliver(_orgId: string, endpointId: string, eventId: string): Promise<void> {
    return settle(() => {
      if (!this.#one(endpointId).enabled) {
        throw new BackendError(409, { detail: 'the webhook endpoint is turned off' });
      }
      const log = this.#log.get(endpointId) ?? [];
      if (!log.some((one) => one.eventId === eventId)) {
        throw new BackendError(404, { detail: 'webhook delivery not found' });
      }
      const now = this.#world.now();
      this.#log.set(
        endpointId,
        log.map((one) =>
          one.eventId === eventId
            ? { ...one, state: 'delivered', attempts: 1, lastAttemptAt: now, deliveredAt: now }
            : one,
        ),
      );
    });
  }
}

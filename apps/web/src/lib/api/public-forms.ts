/**
 * An intake form's address on the server, without an account: `getPublicForm`
 * and `submitPublicForm` under `/forms/{token}`.
 */
import { isAskedType } from '../logic/intake-form.ts';
import type {
  FormSubmission,
  PublicForm,
  PublicFormField,
  PublicForms,
} from '../state/board-form-types.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

/** The questions of a form the web can ask: one of a type it does not know is left out. */
function fieldsOf(fields: readonly Schemas['PublicFormField'][]): PublicFormField[] {
  const asked: PublicFormField[] = [];
  for (const { type, showWhen, ...field } of fields) {
    if (!isAskedType(type)) continue;
    asked.push(showWhen ? { ...field, type, showWhen } : { ...field, type });
  }
  return asked;
}

const DEFAULT_BADGE_URL = 'https://fvoci.com';
const BADGE_CONFIG_TIMEOUT_MS = 3_000;

/** Validates a badge destination URL: plain HTTPS with no userinfo, query, or fragment. */
function safeBadgeUrl(raw: string | undefined): string {
  if (!raw) return DEFAULT_BADGE_URL;
  try {
    const parsed = new URL(raw);
    if (
      parsed.protocol !== 'https:' ||
      parsed.username !== '' ||
      parsed.password !== '' ||
      parsed.search !== '' ||
      parsed.hash !== ''
    ) {
      return DEFAULT_BADGE_URL;
    }
    return parsed.href;
  } catch {
    return DEFAULT_BADGE_URL;
  }
}

export class ServerPublicForms implements PublicForms {
  readonly #http: Http;
  #badgeUrl: Promise<string> | undefined;

  constructor(http: Http) {
    this.#http = http;
  }

  #readBadgeUrl(): Promise<string> {
    if (!this.#badgeUrl) {
      const controller = new AbortController();
      const timer = setTimeout(() => {
        controller.abort();
      }, BADGE_CONFIG_TIMEOUT_MS);
      this.#badgeUrl = this.#http
        .request<Schemas['ClientConfig']>(
          '/api/v1/client-config',
          {},
          { signal: controller.signal },
        )
        .then((cfg) => safeBadgeUrl(cfg.formBadgeUrl))
        .catch(() => {
          this.#badgeUrl = undefined;
          return DEFAULT_BADGE_URL;
        })
        .finally(() => {
          clearTimeout(timer);
        });
    }
    return this.#badgeUrl;
  }

  async read(token: string, signal?: AbortSignal): Promise<PublicForm> {
    const form = await this.#http.request<Schemas['PublicBoardForm']>(
      '/api/v1/forms/{token}',
      { token },
      signal ? { signal } : {},
    );
    const { consentDigest, ...asked } = form;
    const badgeUrl = form.showBadge ? await this.#readBadgeUrl() : undefined;
    return {
      ...asked,
      fields: fieldsOf(form.fields),
      // Told only while the form asks for consent.
      ...(consentDigest ? { consentDigest } : {}),
      ...(badgeUrl ? { badgeUrl } : {}),
    };
  }

  async submit(token: string, submission: FormSubmission) {
    const json: Schemas['FormSubmission'] = submission;
    const sent = await this.#http.request<Schemas['FormSubmitted']>(
      '/api/v1/forms/{token}/submit',
      { token },
      { method: 'POST', json },
    );
    return { thankYouMessage: sent.thankYouMessage };
  }
}

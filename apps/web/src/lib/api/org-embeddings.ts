/**
 * Server HTTP implementation of `/api/v1/org/{orgId}/embeddings`. Loaded lazily on
 * first use (`ServerOrganizations.embeddings`), so no chunk before the organization
 * screen carries it.
 */
import type {
  EmbeddingsProgress,
  OrgEmbeddings,
  OrgEmbeddingsChange,
  OrgEmbeddingsSettings,
  OrgEmbeddingsTest,
} from '../state/org-embeddings.ts';

import type { Schemas } from './convert.ts';
import type { Http } from './http.ts';

type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
type All<T extends readonly true[]> = T;
export type OrgEmbeddingsTypesAgree = All<
  [
    Same<OrgEmbeddingsSettings, Schemas['OrgEmbeddingsView']>,
    Same<OrgEmbeddingsChange, Schemas['OrgEmbeddingsChange']>,
    Same<OrgEmbeddingsTest, Schemas['OrgEmbeddingsTestResult']>,
    Same<EmbeddingsProgress, Schemas['EmbeddingsProgress']>,
  ]
>;

export class ServerOrgEmbeddings implements OrgEmbeddings {
  readonly #http: Http;

  constructor(http: Http) {
    this.#http = http;
  }

  settings(orgId: string): Promise<OrgEmbeddingsSettings> {
    return this.#http.request<Schemas['OrgEmbeddingsView']>('/api/v1/org/{orgId}/embeddings', {
      orgId,
    });
  }

  save(orgId: string, change: OrgEmbeddingsChange): Promise<OrgEmbeddingsSettings> {
    const json: Schemas['OrgEmbeddingsChange'] = change;
    return this.#http.request<Schemas['OrgEmbeddingsView']>(
      '/api/v1/org/{orgId}/embeddings',
      { orgId },
      { method: 'PUT', json },
    );
  }

  test(orgId: string): Promise<OrgEmbeddingsTest> {
    return this.#http.request<Schemas['OrgEmbeddingsTestResult']>(
      '/api/v1/org/{orgId}/embeddings/test',
      { orgId },
      { method: 'POST' },
    );
  }
}

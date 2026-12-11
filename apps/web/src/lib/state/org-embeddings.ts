/**
 * The embeddings of an organization's search, for its administrators
 * (`/org/{orgId}/embeddings`): who makes the vectors of its text, where its
 * text goes now and why, and how far its vectors have come. A key is sent to
 * be stored and never answered: whether one is stored, and its last
 * characters (`…abcd`).
 */

/** Who makes an organization's embeddings. */
export type EmbeddingsProvider = 'hosted' | 'openai' | 'gemini' | 'voyage' | 'custom';

/** Where an organization's text goes now: nowhere, its search is by its words alone. */
export type EmbeddingsServing = 'platform' | 'own' | 'none';

/** How far its embeddings have come, each count up to `cap`. */
export interface EmbeddingsProgress {
  embeddedChunks: number;
  owed: number;
  failed: number;
  backfilling: boolean;
  cap: number;
}

/** The embeddings of an organization, as the server has them. */
export interface OrgEmbeddingsSettings {
  provider: EmbeddingsProvider;
  /** The provider's model chosen; empty for its default. */
  model: string;
  /** The organization's own endpoint, for `custom`. */
  endpoint?: string | null;
  hasApiKey: boolean;
  keyHint: string;
  privateOnly: boolean;
  /** The providers its plan lets it choose. */
  providers: EmbeddingsProvider[];
  /** Whether its plan lets it refuse the platform's service and use an endpoint of its own. */
  canEnforcePrivate: boolean;
  serving: EmbeddingsServing;
  /** Why its text goes nowhere, where it does not, in a word. */
  whyNone?: string | null;
  /** The model of its vectors now (`provider:model@1024`). */
  activeModel?: string | null;
  progress: EmbeddingsProgress;
  /** Until when its provider is left alone after it failed (ms since the epoch). */
  pausedUntil?: number | null;
  pauseReason?: string | null;
  updatedAt: number;
}

/** A change of them, whole: a key left out stays for the same provider and endpoint. */
export interface OrgEmbeddingsChange {
  provider: EmbeddingsProvider;
  model?: string | null;
  endpoint?: string | null;
  apiKey?: string | null;
  clearApiKey?: boolean;
  privateOnly?: boolean;
}

/** How a try of where the text goes now went: `ok`, or why not in a word. */
export interface OrgEmbeddingsTest {
  outcome: string;
  model?: string | null;
}

/** The embeddings of the organizations the reader administers. */
export interface OrgEmbeddings {
  settings(orgId: string): Promise<OrgEmbeddingsSettings>;
  save(orgId: string, change: OrgEmbeddingsChange): Promise<OrgEmbeddingsSettings>;
  /** Asks where the text goes now for the vector of a text of no member's. */
  test(orgId: string): Promise<OrgEmbeddingsTest>;
}

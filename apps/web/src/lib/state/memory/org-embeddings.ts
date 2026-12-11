/**
 * The embeddings of the memory organization, as the server keeps them: the platform's
 * service until its administrators choose otherwise, a key never answered and kept only
 * for the provider and endpoint it was given for, an endpoint for `custom` alone. A try
 * answers `ok` where the text goes somewhere, and sends nothing anywhere.
 */
import type {
  EmbeddingsProvider,
  OrgEmbeddings,
  OrgEmbeddingsChange,
  OrgEmbeddingsSettings,
  OrgEmbeddingsTest,
} from '../org-embeddings.ts';
import { BackendError } from '../problems.ts';

/** The model the memory platform's service makes its vectors with. */
const PLATFORM_MODEL = 'hosted:multilingual-e5-large@1024';

/** Default model names mirrored from the server for the memory backend. */
const DEFAULT_MODELS: Record<Exclude<EmbeddingsProvider, 'hosted'>, string> = {
  openai: 'text-embedding-3-large',
  gemini: 'gemini-embedding-001',
  voyage: 'voyage-3.5',
  custom: 'BAAI/bge-m3',
};

/** Masks a key like the server's `EmbedKey::hint`: ellipsis alone when shorter than 16 chars. */
function keyHint(key: string): string {
  return key.length < 16 ? '…' : `…${key.slice(-4)}`;
}

/** Active model label for a saved configuration when serving. */
function activeModelOf(provider: EmbeddingsProvider, model: string): string {
  if (provider === 'hosted') return PLATFORM_MODEL;
  return `${provider}:${model || DEFAULT_MODELS[provider]}@1024`;
}

/** Every provider: the memory organization's plan lets it choose any. */
const PROVIDERS: EmbeddingsProvider[] = ['hosted', 'openai', 'gemini', 'voyage', 'custom'];

function refused(message: string): BackendError {
  return new BackendError(400, { detail: message });
}

/** Where `settings` send the text: why nowhere, or `undefined` for somewhere. */
function whyNone(settings: OrgEmbeddingsSettings): string | undefined {
  if (settings.provider === 'hosted') return settings.privateOnly ? 'private_only' : undefined;
  if (!settings.hasApiKey && settings.provider !== 'custom') return 'no_key';
  return undefined;
}

export class MemoryOrgEmbeddings implements OrgEmbeddings {
  #settings: OrgEmbeddingsSettings;
  readonly #now: () => number;

  constructor(now: () => number) {
    this.#now = now;
    this.#settings = {
      provider: 'hosted',
      model: '',
      endpoint: null,
      hasApiKey: false,
      keyHint: '',
      privateOnly: false,
      providers: PROVIDERS,
      canEnforcePrivate: true,
      serving: 'platform',
      whyNone: null,
      activeModel: PLATFORM_MODEL,
      progress: { embeddedChunks: 42, owed: 0, failed: 0, backfilling: false, cap: 100_000 },
      updatedAt: 0,
    };
  }

  settings(): Promise<OrgEmbeddingsSettings> {
    return Promise.resolve(this.#settings);
  }

  save(_orgId: string, change: OrgEmbeddingsChange): Promise<OrgEmbeddingsSettings> {
    const endpoint = change.endpoint?.trim() || null;
    const key = change.apiKey?.trim() ?? '';
    if (change.provider === 'custom' && !endpoint?.startsWith('https://')) {
      return Promise.reject(refused('`custom` asks for an https `endpoint`'));
    }
    if (change.provider !== 'custom' && endpoint) {
      return Promise.reject(refused('an `endpoint` is for `custom` alone'));
    }
    if (change.provider === 'hosted' && (key || change.model?.trim())) {
      return Promise.reject(refused('the platform service takes no key or model'));
    }
    const before = this.#settings;
    const kept =
      before.provider === change.provider && (before.endpoint ?? null) === endpoint
        ? { hasApiKey: before.hasApiKey, keyHint: before.keyHint }
        : { hasApiKey: false, keyHint: '' };
    const keyed = key
      ? { hasApiKey: true, keyHint: keyHint(key) }
      : change.clearApiKey
        ? { hasApiKey: false, keyHint: '' }
        : kept;
    const next: OrgEmbeddingsSettings = {
      ...before,
      provider: change.provider,
      model: change.model?.trim() ?? '',
      endpoint,
      ...keyed,
      privateOnly: change.privateOnly ?? false,
      updatedAt: this.#now(),
    };
    const why = whyNone(next);
    this.#settings = {
      ...next,
      serving: why ? 'none' : change.provider === 'hosted' ? 'platform' : 'own',
      whyNone: why ?? null,
      activeModel: why ? null : activeModelOf(next.provider, next.model),
    };
    return Promise.resolve(this.#settings);
  }

  test(): Promise<OrgEmbeddingsTest> {
    const why = this.#settings.whyNone;
    if (why) return Promise.resolve({ outcome: why, model: null });
    return Promise.resolve({ outcome: 'ok', model: this.#settings.activeModel ?? PLATFORM_MODEL });
  }
}

/**
 * The embeddings of the organization's search on its screen (OrgEmbeddings.svelte):
 * the providers are the plan's; a key is stored for a provider of the organization's own
 * and shown by its last characters only; a change of provider or endpoint that would drop
 * a stored key says so; this service's model is refused only where the plan lets it; a
 * try says how it went; where the text goes nowhere, the section says why.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgEmbeddings from '$lib/features/organization/OrgEmbeddings.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import { BackendError } from '$lib/state/backend.ts';
import { MemoryOrgEmbeddings } from '$lib/state/memory/org-embeddings.ts';
import type {
  OrgEmbeddingsChange,
  OrgEmbeddingsSettings,
  OrgEmbeddingsTest,
} from '$lib/state/org-embeddings.ts';

afterEach(cleanup);

const HOSTED: OrgEmbeddingsSettings = {
  provider: 'hosted',
  model: '',
  endpoint: null,
  hasApiKey: false,
  keyHint: '',
  privateOnly: false,
  providers: ['hosted', 'openai', 'gemini', 'voyage', 'custom'],
  canEnforcePrivate: true,
  serving: 'platform',
  whyNone: null,
  activeModel: 'hosted:multilingual-e5-large@1024',
  progress: { embeddedChunks: 1200, owed: 3, failed: 0, backfilling: false, cap: 100_000 },
  updatedAt: 0,
};

const KEY = 'sk-embed-org-key-0123456789abcd';

function mount(
  stored: OrgEmbeddingsSettings,
  save: (change: OrgEmbeddingsChange) => Promise<OrgEmbeddingsSettings> = () =>
    Promise.resolve(stored),
  test: () => Promise<OrgEmbeddingsTest> = () =>
    Promise.resolve({ outcome: 'ok', model: 'hosted:multilingual-e5-large@1024' }),
) {
  const saved = vi.fn(save);
  const tried = vi.fn(test);
  render(OrgEmbeddings, {
    props: { read: () => Promise.resolve(stored), save: saved, test: tried },
  });
  return { saved, tried };
}

async function choose(provider: string): Promise<void> {
  const select = await screen.findByTestId<HTMLSelectElement>('org-embeddings-provider');
  await fireEvent.change(select, { target: { value: provider } });
}

describe('the embeddings of the organization', () => {
  it('says where the text goes and offers the providers of the plan alone', async () => {
    mount({ ...HOSTED, providers: ['hosted'], canEnforcePrivate: false });
    expect(await screen.findByTestId('org-embeddings-serving')).toHaveTextContent(
      /this service's model/,
    );
    expect(screen.getByTestId('org-embeddings-state')).toHaveTextContent('1,200');
    const options = [...screen.getByTestId<HTMLSelectElement>('org-embeddings-provider').options];
    expect(options.map((option) => option.value)).toEqual(['hosted']);
    expect(screen.queryByTestId('org-embeddings-private-only')).toBeNull();
    expect(screen.queryByTestId('org-embeddings-key')).toBeNull();
  });

  it('stores a key of a provider of its own, shows only its last characters, and empties the field', async () => {
    const { saved } = mount(HOSTED, (change) =>
      Promise.resolve({
        ...HOSTED,
        provider: change.provider,
        endpoint: change.endpoint ?? null,
        hasApiKey: true,
        keyHint: '…abcd',
        serving: 'own',
      }),
    );
    await choose('custom');
    await fireEvent.input(await screen.findByTestId('org-embeddings-endpoint'), {
      target: { value: ' https://embed.example.org/v1/embeddings ' },
    });
    const field = screen.getByTestId<HTMLInputElement>('org-embeddings-key');
    expect(field.type).toBe('password');
    await fireEvent.input(field, { target: { value: `  ${KEY}  ` } });
    await fireEvent.click(screen.getByTestId('org-embeddings-save'));
    await waitFor(() => {
      expect(saved).toHaveBeenCalledWith({
        provider: 'custom',
        endpoint: 'https://embed.example.org/v1/embeddings',
        apiKey: KEY,
        privateOnly: false,
      });
    });
    expect(await screen.findByTestId('org-embeddings-key-state')).toHaveTextContent('…abcd');
    expect(screen.getByTestId<HTMLInputElement>('org-embeddings-key').value).toBe('');
    expect(document.body.textContent).not.toContain(KEY);
  });

  it('says a stored key goes with a change of provider or endpoint', async () => {
    const stored: OrgEmbeddingsSettings = {
      ...HOSTED,
      provider: 'custom',
      endpoint: 'https://embed.example.org/v1/embeddings',
      hasApiKey: true,
      keyHint: '…abcd',
      serving: 'own',
    };
    mount(stored);
    expect(await screen.findByTestId('org-embeddings-key-clear')).toBeInTheDocument();
    expect(screen.queryByTestId('org-embeddings-key-dropped')).toBeNull();
    await fireEvent.input(screen.getByTestId('org-embeddings-endpoint'), {
      target: { value: 'https://other.example.org/v1/embeddings' },
    });
    expect(await screen.findByTestId('org-embeddings-key-dropped')).toBeInTheDocument();
    await fireEvent.input(screen.getByTestId('org-embeddings-endpoint'), {
      target: { value: 'https://embed.example.org/v1/embeddings' },
    });
    await waitFor(() => {
      expect(screen.queryByTestId('org-embeddings-key-dropped')).toBeNull();
    });
    await choose('openai');
    expect(await screen.findByTestId('org-embeddings-key-dropped')).toBeInTheDocument();
  });

  it('says why the text goes nowhere, and what a refusal of the plan is', async () => {
    mount(
      { ...HOSTED, privateOnly: true, serving: 'none', whyNone: 'private_only', activeModel: null },
      () => Promise.reject(new BackendError(403, { reason: 'plan_limit' })),
    );
    expect(await screen.findByTestId('org-embeddings-serving')).toHaveTextContent(/refused/);
    expect(screen.getByTestId<HTMLInputElement>('org-embeddings-private-only').checked).toBe(true);
    const save = screen.getByTestId('org-embeddings-save');
    await waitFor(() => {
      expect(save).toBeEnabled();
    });
    await fireEvent.click(save);
    expect(await screen.findByTestId('org-embeddings-problem')).toHaveTextContent(/plan/);
  });

  it('tries where the text goes now and says how it went', async () => {
    const { tried } = mount(HOSTED, undefined, () =>
      Promise.resolve({ outcome: 'timeout', model: 'hosted:multilingual-e5-large@1024' }),
    );
    const test = await screen.findByTestId('org-embeddings-test');
    await waitFor(() => {
      expect(test).toBeEnabled();
    });
    await fireEvent.click(test);
    expect(await screen.findByTestId('org-embeddings-problem')).toHaveTextContent(/in time/);
    expect(tried).toHaveBeenCalledTimes(1);
  });

  it('clears a pending key and model when destination changes, allows 128-char model, hides expired pause, caps progress with +, and maps test errors distinctly', async () => {
    const { saved } = mount(
      {
        ...HOSTED,
        provider: 'openai',
        model: 'text-embedding-3-small',
        pausedUntil: Date.now() - 60_000,
        pauseReason: 'provider_error',
        progress: { embeddedChunks: 100_000, owed: 0, failed: 0, backfilling: false, cap: 100_000 },
      },
      (change) => Promise.resolve({ ...HOSTED, provider: change.provider }),
      () => Promise.reject(new BackendError(500, { detail: 'boom' })),
    );
    // Expired pause banner must not render.
    await screen.findByTestId('org-embeddings-serving');
    expect(screen.queryByTestId('org-embeddings-paused')).toBeNull();
    // Progress at cap shows '+'.
    expect(screen.getByTestId('org-embeddings-state')).toHaveTextContent('100,000+');
    // Model maxlength matches backend 128 chars.
    const modelInput = screen.getByTestId<HTMLInputElement>('org-embeddings-model');
    expect(modelInput.maxLength).toBe(128);

    // Type key under OpenAI, then switch to Custom + enter endpoint: key and old model must be cleared!
    await fireEvent.input(screen.getByTestId('org-embeddings-key'), {
      target: { value: KEY },
    });
    await choose('custom');
    expect(screen.getByTestId<HTMLInputElement>('org-embeddings-key').value).toBe('');
    expect(screen.getByTestId<HTMLInputElement>('org-embeddings-model').value).toBe('');
    await fireEvent.input(screen.getByTestId('org-embeddings-endpoint'), {
      target: { value: 'https://embed-a.example.org/v1/embeddings' },
    });
    await fireEvent.input(screen.getByTestId('org-embeddings-key'), {
      target: { value: KEY },
    });
    // Changing custom endpoint clears pending key too.
    await fireEvent.input(screen.getByTestId('org-embeddings-endpoint'), {
      target: { value: 'https://embed-b.example.org/v1/embeddings' },
    });
    expect(screen.getByTestId<HTMLInputElement>('org-embeddings-key').value).toBe('');
    await fireEvent.click(screen.getByTestId('org-embeddings-save'));
    await waitFor(() => {
      expect(saved).toHaveBeenCalledWith({
        provider: 'custom',
        endpoint: 'https://embed-b.example.org/v1/embeddings',
        privateOnly: false,
      });
    });

    // Test failure (500) must show test-failed message, not save-failed message.
    await fireEvent.click(screen.getByTestId('org-embeddings-test'));
    expect(await screen.findByTestId('org-embeddings-problem')).toHaveTextContent(
      m.org_embeddings_test_failed(),
    );
  });

  it('MemoryOrgEmbeddings restores activeModel after privateOnly toggle and masks short keys', async () => {
    const mem = new MemoryOrgEmbeddings(() => 1_700_000_000_000);
    const off = await mem.save('org', { provider: 'hosted', privateOnly: true });
    expect(off.activeModel).toBeNull();
    const backOn = await mem.save('org', { provider: 'hosted', privateOnly: false });
    expect(backOn.activeModel).toBeTruthy();
    const custom = await mem.save('org', {
      provider: 'custom',
      endpoint: 'https://embed.example.org/v1/embeddings',
      model: 'my-model',
      apiKey: 'abcd',
    });
    expect(custom.keyHint).toBe('…');
    expect(custom.activeModel).toBe('custom:my-model@1024');
  });
});

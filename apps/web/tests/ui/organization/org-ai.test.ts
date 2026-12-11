/**
 * The organization's AI assistant on its screen (OrgAi.svelte): offers the
 * providers, shows the base URL field for `openai_compatible` only, stores a
 * key shown by its last characters only, removes a key only when asked, and
 * tries the selected provider, URL, key and model before saving.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import OrgAi from '$lib/features/organization/OrgAi.svelte';
import { m } from '$lib/i18n/paraglide/messages.js';
import type {
  OrgAiChange,
  OrgAiSettings,
  OrgAiTest,
  OrgAiTestInput,
} from '$lib/state/assistant.ts';
import { BackendError } from '$lib/state/backend.ts';

afterEach(cleanup);

const NONE: OrgAiSettings = {
  enabled: false,
  provider: 'anthropic',
  opencodeAllowed: false,
  model: '',
  defaultModel: 'claude-opus-5-5',
  hasOrgApiKey: false,
  keyHint: '',
  operatorKeyAvailable: true,
  operatorProvider: 'anthropic',
  effectiveSource: 'operator',
  updatedAt: 0,
};

const KEY = 'sk-ant-org-key-fedcba9876543210wxyz';

function mount(
  stored: OrgAiSettings,
  save: (change: OrgAiChange) => Promise<OrgAiSettings>,
  test: (input?: OrgAiTestInput) => Promise<OrgAiTest> = () =>
    Promise.resolve({ outcome: 'ok', source: 'org', model: 'claude-opus-5-5' }),
) {
  const saved = vi.fn(save);
  const tried = vi.fn(test);
  render(OrgAi, { props: { read: () => Promise.resolve(stored), save: saved, test: tried } });
  return { saved, tried };
}

describe('the AI assistant of the organization', () => {
  it('stores a key, shows only its last characters, and empties the field', async () => {
    const { saved } = mount(NONE, (change) =>
      Promise.resolve({
        ...NONE,
        enabled: change.enabled,
        provider: change.provider,
        hasOrgApiKey: true,
        keyHint: '…wxyz',
        effectiveSource: 'org',
      }),
    );
    expect(await screen.findByTestId('org-ai-source')).toHaveTextContent(/operator/);
    const field = screen.getByTestId<HTMLInputElement>('org-ai-key');
    expect(field.type).toBe('password');
    await fireEvent.click(screen.getByTestId('org-ai-enabled'));
    await fireEvent.input(field, { target: { value: `  ${KEY}  ` } });
    await fireEvent.click(screen.getByTestId('org-ai-save'));
    await waitFor(() => {
      expect(saved).toHaveBeenCalledWith({
        enabled: true,
        provider: 'anthropic',
        model: '',
        apiKey: KEY,
      });
    });
    expect(await screen.findByTestId('org-ai-key-state')).toHaveTextContent('…wxyz');
    expect(screen.getByTestId('org-ai-source')).toHaveTextContent(/organization's key/);
    expect(screen.getByTestId<HTMLInputElement>('org-ai-key').value).toBe('');
    expect(document.body.textContent).not.toContain(KEY);
  });

  it('offers all providers and shows the base URL field for openai_compatible only', async () => {
    const { saved, tried } = mount(
      NONE,
      (change) =>
        Promise.resolve({
          ...NONE,
          enabled: change.enabled,
          provider: change.provider,
          ...(change.baseUrl ? { baseUrl: change.baseUrl } : {}),
          model: change.model,
          hasOrgApiKey: true,
          keyHint: '…wxyz',
          effectiveSource: 'org',
        }),
      (input) =>
        Promise.resolve({
          outcome: 'ok',
          source: 'org',
          model: input?.model ?? 'gpt-4o',
        }),
    );
    const select = await screen.findByTestId<HTMLSelectElement>('org-ai-provider');
    const values = [...select.options].map((option) => option.value);
    expect(values).toEqual(['anthropic', 'openai', 'gemini', 'openrouter', 'openai_compatible']);
    expect(screen.queryByTestId('org-ai-base-url')).toBeNull();

    // Selecting a preset provider keeps base URL hidden.
    await fireEvent.change(select, { target: { value: 'openai' } });
    expect(screen.queryByTestId('org-ai-base-url')).toBeNull();

    // Selecting openai_compatible reveals base URL and sends it on test and save.
    await fireEvent.change(select, { target: { value: 'openai_compatible' } });
    const baseUrlInput = screen.getByTestId<HTMLInputElement>('org-ai-base-url');
    await fireEvent.input(baseUrlInput, { target: { value: 'https://llm.example.com/v1' } });
    await fireEvent.input(screen.getByTestId('org-ai-model'), {
      target: { value: 'Qwen/Qwen2.5-72B-Instruct' },
    });
    await fireEvent.input(screen.getByTestId('org-ai-key'), { target: { value: KEY } });

    await fireEvent.click(screen.getByTestId('org-ai-test'));
    await waitFor(() => {
      expect(tried).toHaveBeenCalledWith({
        provider: 'openai_compatible',
        baseUrl: 'https://llm.example.com/v1',
        apiKey: KEY,
        model: 'Qwen/Qwen2.5-72B-Instruct',
      });
    });

    await fireEvent.click(screen.getByTestId('org-ai-save'));
    await waitFor(() => {
      expect(saved).toHaveBeenCalledWith({
        enabled: false,
        provider: 'openai_compatible',
        baseUrl: 'https://llm.example.com/v1',
        model: 'Qwen/Qwen2.5-72B-Instruct',
        apiKey: KEY,
      });
    });
  });

  it('removes the stored key only when asked', async () => {
    const stored = { ...NONE, enabled: true, hasOrgApiKey: true, keyHint: '…wxyz' };
    const { saved } = mount(stored, () => Promise.resolve(stored));
    const save = await screen.findByTestId('org-ai-save');
    await waitFor(() => {
      expect(save).toBeEnabled();
    });
    await fireEvent.click(save);
    await waitFor(() => {
      expect(saved).toHaveBeenLastCalledWith({
        enabled: true,
        provider: 'anthropic',
        model: '',
      });
    });
    await waitFor(() => {
      expect(save).toBeEnabled();
    });
    await fireEvent.click(screen.getByTestId('org-ai-key-clear'));
    await fireEvent.click(save);
    await waitFor(() => {
      expect(saved).toHaveBeenLastCalledWith({
        enabled: true,
        provider: 'anthropic',
        model: '',
        clearApiKey: true,
      });
    });
  });

  it('says a key that cannot be kept safely was not saved, and whom to ask, not the setting', async () => {
    mount(NONE, () => Promise.reject(new BackendError(409, { reason: 'secret_key_required' })));
    await fireEvent.input(await screen.findByTestId('org-ai-key'), { target: { value: KEY } });
    await fireEvent.click(screen.getByTestId('org-ai-save'));
    const problem = await screen.findByTestId('org-ai-problem');
    expect(problem).toHaveTextContent(m.org_ai_refused_secret_key());
    expect(problem).not.toHaveTextContent(/FVOCI_/);
  });

  it('asks for a new key when the provider changes while a key is stored', async () => {
    const stored: OrgAiSettings = {
      ...NONE,
      enabled: true,
      provider: 'openai',
      model: 'gpt-4o',
      defaultModel: '',
      hasOrgApiKey: true,
      keyHint: '…wxyz',
      effectiveSource: 'org',
    };
    const { saved } = mount(stored, () =>
      Promise.reject(
        new BackendError(400, {
          errors: [{ pointer: '/apiKey', reason: 'required', detail: 'enter a new apiKey' }],
        }),
      ),
    );
    await fireEvent.change(await screen.findByTestId('org-ai-provider'), {
      target: { value: 'openrouter' },
    });
    await fireEvent.input(screen.getByTestId('org-ai-model'), {
      target: { value: 'openai/gpt-4o' },
    });
    await fireEvent.click(screen.getByTestId('org-ai-save'));
    expect(await screen.findByTestId('org-ai-problem')).toHaveTextContent(
      m.org_ai_refused_key_destination(),
    );
    expect(saved).toHaveBeenCalledWith({
      enabled: true,
      provider: 'openrouter',
      model: 'openai/gpt-4o',
    });
  });

  it('shows a clear message when baseUrl is refused', async () => {
    mount(NONE, () => Promise.reject(new BackendError(400, { reason: 'ai_url_refused' })));
    const select = await screen.findByTestId<HTMLSelectElement>('org-ai-provider');
    await fireEvent.change(select, { target: { value: 'openai_compatible' } });
    await fireEvent.input(screen.getByTestId('org-ai-base-url'), {
      target: { value: 'http://127.0.0.1:8080/v1' },
    });
    await fireEvent.click(screen.getByTestId('org-ai-save'));
    expect(await screen.findByTestId('org-ai-problem')).toHaveTextContent(/HTTPS/);
  });

  it('tries the key typed with the model, and says what the provider answered', async () => {
    const { tried } = mount(
      NONE,
      () => Promise.resolve(NONE),
      (input) =>
        Promise.resolve({
          outcome: input?.apiKey === KEY ? 'ok' : 'key_rejected',
          source: 'org',
          model: 'claude-sonnet-5-5',
        }),
    );
    await fireEvent.input(await screen.findByTestId('org-ai-model'), {
      target: { value: 'claude-sonnet-5-5' },
    });
    await fireEvent.input(screen.getByTestId('org-ai-key'), { target: { value: 'sk-ant-wrong' } });
    await fireEvent.click(screen.getByTestId('org-ai-test'));
    expect(await screen.findByTestId('org-ai-problem')).toHaveTextContent(/refused the key/);
    await fireEvent.input(screen.getByTestId('org-ai-key'), { target: { value: KEY } });
    await fireEvent.click(screen.getByTestId('org-ai-test'));
    expect(await screen.findByTestId('org-ai-notice')).toHaveTextContent(/claude-sonnet-5-5/);
    expect(tried).toHaveBeenLastCalledWith({
      provider: 'anthropic',
      apiKey: KEY,
      model: 'claude-sonnet-5-5',
    });
  });

  it('offers OpenCode only when allowed, shows plan/service-account/members copy, and reports model_not_allowed', async () => {
    const allowed: OrgAiSettings = { ...NONE, opencodeAllowed: true };
    const { saved, tried } = mount(
      allowed,
      (change) =>
        Promise.resolve({
          ...allowed,
          enabled: change.enabled,
          provider: change.provider,
          ...(change.opencodePlan ? { opencodePlan: change.opencodePlan } : {}),
          model: change.model,
          hasOrgApiKey: true,
          keyHint: '…wxyz',
          effectiveSource: 'org',
        }),
      () =>
        Promise.resolve({
          outcome: 'model_not_allowed',
          source: 'org',
          model: 'free-model',
        }),
    );
    const select = await screen.findByTestId<HTMLSelectElement>('org-ai-provider');
    expect([...select.options].map((o) => o.value)).toContain('opencode');

    await fireEvent.change(select, { target: { value: 'opencode' } });
    expect(screen.getByTestId('org-ai-opencode-members-note')).toHaveTextContent(/own members/);
    expect(screen.getByTestId('org-ai-opencode-key-note')).toHaveTextContent(/service account key/);

    await fireEvent.change(screen.getByTestId('org-ai-opencode-plan'), {
      target: { value: 'go' },
    });
    await fireEvent.input(screen.getByTestId('org-ai-model'), {
      target: { value: 'free-model' },
    });
    await fireEvent.input(screen.getByTestId('org-ai-key'), { target: { value: KEY } });

    await fireEvent.click(screen.getByTestId('org-ai-test'));
    expect(await screen.findByTestId('org-ai-problem')).toHaveTextContent(
      /cannot be used from here/,
    );
    expect(tried).toHaveBeenLastCalledWith({
      provider: 'opencode',
      opencodePlan: 'go',
      apiKey: KEY,
      model: 'free-model',
    });

    await fireEvent.click(screen.getByTestId('org-ai-save'));
    await waitFor(() => {
      expect(saved).toHaveBeenCalledWith({
        enabled: false,
        provider: 'opencode',
        opencodePlan: 'go',
        model: 'free-model',
        apiKey: KEY,
      });
    });
  });

  it('sends an empty test request for unchanged settings so operator fallback matches live use', async () => {
    const stored: OrgAiSettings = {
      ...NONE,
      enabled: true,
      provider: 'openrouter',
      model: 'openai/gpt-4o',
      hasOrgApiKey: false,
      operatorKeyAvailable: true,
      operatorProvider: 'anthropic',
      effectiveSource: 'operator',
    };
    const { tried } = mount(stored, () => Promise.resolve(stored));
    await fireEvent.click(await screen.findByTestId('org-ai-test'));
    await waitFor(() => {
      expect(tried).toHaveBeenCalledWith({});
    });
  });

  it('refuses testing with cleared required base URL or model and avoids showing a non-Anthropic operator default for Anthropic', async () => {
    const stored: OrgAiSettings = {
      ...NONE,
      enabled: true,
      provider: 'openai_compatible',
      baseUrl: 'https://llm.example.com/v1',
      model: 'gpt-4o',
      defaultModel: 'gpt-4o',
      hasOrgApiKey: true,
      keyHint: '…wxyz',
      operatorKeyAvailable: true,
      operatorProvider: 'openai_compatible',
      effectiveSource: 'org',
    };
    const { tried } = mount(stored, () => Promise.resolve(stored));

    // Clearing baseUrl on openai_compatible blocks test before calling server.
    const urlInput = await screen.findByTestId<HTMLInputElement>('org-ai-base-url');
    await fireEvent.input(urlInput, { target: { value: '' } });
    await fireEvent.click(screen.getByTestId('org-ai-test'));
    expect(await screen.findByTestId('org-ai-problem')).toHaveTextContent(m.org_ai_refused_url());
    expect(tried).not.toHaveBeenCalled();

    // Restoring baseUrl and clearing model on openai_compatible blocks test before calling server.
    await fireEvent.input(urlInput, { target: { value: 'https://llm.example.com/v1' } });
    await fireEvent.input(screen.getByTestId('org-ai-model'), { target: { value: '' } });
    await fireEvent.click(screen.getByTestId('org-ai-test'));
    expect(await screen.findByTestId('org-ai-problem')).toHaveTextContent(m.org_ai_refused_model());
    expect(tried).not.toHaveBeenCalled();

    // Switching to Anthropic when operator default is openai_compatible does not display gpt-4o as Anthropic default.
    await fireEvent.change(screen.getByTestId('org-ai-provider'), {
      target: { value: 'anthropic' },
    });
    expect(screen.getByTestId<HTMLInputElement>('org-ai-model').placeholder).not.toContain(
      'gpt-4o',
    );
  });
});

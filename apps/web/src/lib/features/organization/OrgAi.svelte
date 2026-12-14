<!--
  The organization's AI assistant, for its administrators: whether its
  members may use it, the provider (Anthropic, OpenAI, Google Gemini,
  OpenRouter, an OpenAI-compatible HTTPS endpoint, or OpenCode where the
  server allows it), the model ID, and an API key of its own, which is used
  before the server operator's. A key is typed to be stored or tried and
  never shown again: what is shown of a stored one is its last characters
  (`…abcd`). The base URL field is shown only for `openai_compatible`; the
  OpenCode plan selector, Console service account key note, and members-only
  notice are shown only when OpenCode is allowed and selected.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { ORG_SETTINGS } from '$lib/api/contract-bounds.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    AI_PROVIDERS,
    OPENCODE_PLANS,
    type AiProvider,
    type OpencodePlan,
    type OrgAiChange,
    type OrgAiSettings,
    type OrgAiTest,
    type OrgAiTestInput,
  } from '$lib/state/assistant.ts';
  import { isBackendError } from '$lib/state/backend.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Switch } from '$lib/ui/switch/index.js';

  interface Props {
    read: () => Promise<OrgAiSettings>;
    save: (change: OrgAiChange) => Promise<OrgAiSettings>;
    test: (input?: OrgAiTestInput) => Promise<OrgAiTest>;
  }

  let { read, save, test }: Props = $props();

  const uid = $props.id();
  let settings = $state.raw<OrgAiSettings>();
  let enabled = $state(false);
  let provider = $state<AiProvider>('anthropic');
  let baseUrl = $state('');
  let opencodePlan = $state<OpencodePlan>('pay_as_you_go');
  let model = $state('');
  let apiKey = $state('');
  let clearKey = $state(false);
  let busy = $state(false);
  let problem = $state('');
  let notice = $state('');

  const PROVIDER_LABEL: Record<AiProvider, () => string> = {
    anthropic: m.org_ai_provider_anthropic,
    openai: m.org_ai_provider_openai,
    gemini: m.org_ai_provider_gemini,
    openrouter: m.org_ai_provider_openrouter,
    openai_compatible: m.org_ai_provider_openai_compatible,
    opencode: m.org_ai_provider_opencode,
  };

  const OPENCODE_PLAN_LABEL: Record<OpencodePlan, () => string> = {
    pay_as_you_go: m.org_ai_opencode_plan_payg,
    go: m.org_ai_opencode_plan_go,
  };

  const MODEL_EXAMPLE: Record<AiProvider, string> = {
    anthropic: 'claude-opus-5-5',
    openai: 'gpt-4o',
    gemini: 'gemini-2.5-flash',
    openrouter: 'openai/gpt-4o',
    openai_compatible: 'gpt-4o',
    opencode: 'claude-sonnet-4-5',
  };

  function accept(value: OrgAiSettings): void {
    settings = value;
    enabled = value.enabled;
    provider = value.provider;
    baseUrl = value.baseUrl ?? '';
    opencodePlan = value.opencodePlan ?? 'pay_as_you_go';
    model = value.model;
    apiKey = '';
    clearKey = false;
  }

  function problemOf(error: unknown): string {
    if (!isBackendError(error)) return m.org_ai_failed();
    if (error.reason === 'secret_key_required') return m.org_ai_refused_secret_key();
    if (error.reason === 'ai_key_unreadable') return m.org_ai_refused_unreadable();
    if (error.reason === 'ai_url_refused') return m.org_ai_refused_url();
    if (error.reason === 'ai_provider_not_allowed') return m.org_ai_refused_provider_not_allowed();
    if (error.status === 400) {
      if (error.refusalAt('/baseUrl')) return m.org_ai_refused_url();
      if (error.refusalAt('/model')) return m.org_ai_refused_model();
      if (error.refusalAt('/apiKey')?.reason === 'required')
        return m.org_ai_refused_key_destination();
      return m.org_ai_refused_invalid();
    }
    if (error.status === 404) return m.org_missing();
    return m.org_ai_failed();
  }

  async function run(
    work: () => Promise<void>,
    said: (error: unknown) => string = problemOf,
  ): Promise<void> {
    if (busy) return;
    busy = true;
    problem = '';
    notice = '';
    try {
      await work();
    } catch (error) {
      problem = said(error);
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    void run(
      async () => {
        accept(await read());
      },
      (error) =>
        isBackendError(error) && error.status === 404 ? m.org_missing() : m.app_problem_load(),
    );
  });

  /** Where requests go: the provider, with the base URL or the OpenCode plan it takes. */
  const route = $derived<Pick<OrgAiChange, 'provider' | 'baseUrl' | 'opencodePlan'>>({
    provider,
    ...(provider === 'openai_compatible' ? { baseUrl: baseUrl.trim() } : {}),
    ...(provider === 'opencode' ? { opencodePlan } : {}),
  });

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    const key = apiKey.trim();
    void run(async () => {
      accept(
        await save({
          enabled,
          ...route,
          model: model.trim(),
          ...(key ? { apiKey: key } : {}),
          ...(clearKey && !key ? { clearApiKey: true } : {}),
        }),
      );
      notice = m.org_ai_saved();
    });
  }

  function tested(result: OrgAiTest): string {
    switch (result.outcome) {
      case 'ok':
        return m.org_ai_test_ok({ model: result.model });
      case 'key_rejected':
        return m.org_ai_test_key_rejected();
      case 'model_not_found':
        return m.org_ai_test_model_not_found({ model: result.model });
      case 'model_not_allowed':
        return m.org_ai_test_model_not_allowed({ model: result.model });
      case 'rate_limited':
        return m.org_ai_test_rate_limited();
      case 'unreachable':
        return m.org_ai_test_unreachable();
      case 'no_key':
        return m.org_ai_test_no_key();
    }
  }

  function tryKey(): void {
    if (!settings) return;
    const key = apiKey.trim();
    const trimmedModel = model.trim();
    const sameRouting =
      provider === settings.provider &&
      (provider !== 'openai_compatible' || route.baseUrl === (settings.baseUrl ?? '')) &&
      (provider !== 'opencode' || opencodePlan === settings.opencodePlan) &&
      trimmedModel === settings.model &&
      key === '' &&
      !clearKey;
    // What another route lacks is said before it is tried.
    const lacking = sameRouting
      ? undefined
      : provider === 'openai_compatible' && !route.baseUrl
        ? m.org_ai_refused_url()
        : provider !== 'anthropic' && !trimmedModel
          ? m.org_ai_refused_model()
          : undefined;
    if (lacking) {
      [notice, problem] = ['', lacking];
      return;
    }
    void run(async () => {
      const result = await test(
        sameRouting
          ? {}
          : {
              ...route,
              ...(key ? { apiKey: key } : {}),
              ...(trimmedModel ? { model: trimmedModel } : {}),
            },
      );
      if (result.outcome === 'ok') notice = tested(result);
      else problem = tested(result);
    });
  }

  const availableProviders = $derived(
    settings?.opencodeAllowed ? AI_PROVIDERS : AI_PROVIDERS.filter((each) => each !== 'opencode'),
  );

  const isOpencode = $derived(provider === 'opencode');

  const anthropicDefaultModel = $derived(
    settings &&
      (settings.operatorProvider === 'anthropic' ||
        (settings.provider === 'anthropic' && settings.effectiveSource !== 'operator'))
      ? settings.defaultModel
      : '',
  );

  const modelPlaceholder = $derived(
    provider === 'anthropic'
      ? anthropicDefaultModel
        ? m.org_ai_model_placeholder({ model: anthropicDefaultModel })
        : m.org_ai_model_default_placeholder()
      : m.org_ai_model_required_placeholder({ example: MODEL_EXAMPLE[provider] }),
  );

  const source = $derived(
    settings &&
      {
        org: m.org_ai_source_org,
        operator: m.org_ai_source_operator,
        none: m.org_ai_source_none,
      }[settings.effectiveSource](),
  );
</script>

<section class="flex flex-col gap-3" aria-labelledby="{uid}-heading" data-testid="org-ai">
  <h2 id="{uid}-heading" class="text-base font-semibold">{m.org_ai()}</h2>
  <p class="text-xs text-muted-foreground">{m.org_ai_hint()}</p>
  {#if settings}
    <form class="flex flex-col gap-3 rounded-md border px-3 py-2" onsubmit={submit}>
      <label class="flex items-center gap-3">
        <span class="min-w-0 flex-1">{m.org_ai_enabled()}</span>
        <Switch bind:checked={enabled} disabled={busy} data-testid="org-ai-enabled" />
      </label>
      <div class="grid gap-1">
        <label for="{uid}-provider" class="text-sm">{m.org_ai_provider()}</label>
        <select
          id="{uid}-provider"
          bind:value={provider}
          disabled={busy}
          class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
          data-testid="org-ai-provider"
        >
          {#each availableProviders as each (each)}
            <option value={each}>{PROVIDER_LABEL[each]()}</option>
          {/each}
        </select>
      </div>
      {#if provider === 'openai_compatible'}
        <div class="grid gap-1">
          <label for="{uid}-base-url" class="text-sm">{m.org_ai_base_url()}</label>
          <p class="text-xs text-muted-foreground">{m.org_ai_base_url_hint()}</p>
          <Input
            id="{uid}-base-url"
            type="url"
            bind:value={baseUrl}
            maxlength={ORG_SETTINGS.aiBaseUrlMaxChars}
            autocomplete="off"
            spellcheck={false}
            placeholder="https://api.example.com/v1"
            disabled={busy}
            class="text-base md:text-sm roomy:h-touch"
            data-testid="org-ai-base-url"
          />
        </div>
      {/if}
      {#if isOpencode}
        <div class="grid gap-1">
          <label for="{uid}-opencode-plan" class="text-sm">{m.org_ai_opencode_plan()}</label>
          <select
            id="{uid}-opencode-plan"
            bind:value={opencodePlan}
            disabled={busy}
            class="h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch"
            data-testid="org-ai-opencode-plan"
          >
            {#each OPENCODE_PLANS as plan (plan)}
              <option value={plan}>{OPENCODE_PLAN_LABEL[plan]()}</option>
            {/each}
          </select>
          <p class="text-xs text-muted-foreground" data-testid="org-ai-opencode-members-note">
            {m.org_ai_opencode_members_note()}
          </p>
        </div>
      {/if}
      <div class="grid gap-1">
        <label for="{uid}-model" class="text-sm">{m.org_ai_model()}</label>
        <Input
          id="{uid}-model"
          bind:value={model}
          maxlength={ORG_SETTINGS.aiModelMaxChars}
          autocomplete="off"
          spellcheck={false}
          placeholder={modelPlaceholder}
          disabled={busy}
          class="text-base md:text-sm roomy:h-touch"
          data-testid="org-ai-model"
        />
      </div>
      <div class="grid gap-1">
        <label for="{uid}-key" class="text-sm">
          {isOpencode ? m.org_ai_opencode_key() : m.org_ai_key()}
        </label>
        {#if isOpencode}
          <p class="text-xs text-muted-foreground" data-testid="org-ai-opencode-key-note">
            {m.org_ai_opencode_key_note()}
          </p>
        {/if}
        <p class="text-xs text-muted-foreground" data-testid="org-ai-key-state">
          {settings.hasOrgApiKey
            ? m.org_ai_key_stored({ hint: settings.keyHint })
            : m.org_ai_key_none()}
        </p>
        <Input
          id="{uid}-key"
          type="password"
          bind:value={apiKey}
          maxlength={ORG_SETTINGS.aiApiKeyMaxChars}
          autocomplete="off"
          spellcheck={false}
          placeholder={m.org_ai_key_new()}
          disabled={busy}
          class="text-base md:text-sm roomy:h-touch"
          data-testid="org-ai-key"
        />
        {#if settings.hasOrgApiKey}
          <label class="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              bind:checked={clearKey}
              disabled={busy || apiKey.trim() !== ''}
              data-testid="org-ai-key-clear"
            />
            {m.org_ai_key_remove()}
          </label>
        {/if}
      </div>
      <p class="text-sm" data-testid="org-ai-source">{source}</p>
      <div class="flex flex-wrap gap-2">
        <Button type="submit" class="roomy:min-h-touch" disabled={busy} data-testid="org-ai-save">
          {m.org_ai_save()}
        </Button>
        <Button
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          disabled={busy}
          data-testid="org-ai-test"
          onclick={tryKey}
        >
          {m.org_ai_test()}
        </Button>
      </div>
    </form>
  {/if}
  {#if problem}
    <p class="text-sm text-destructive" role="alert" data-testid="org-ai-problem">{problem}</p>
  {:else if notice}
    <p class="text-sm text-muted-foreground" role="status" data-testid="org-ai-notice">
      {notice}
    </p>
  {/if}
</section>

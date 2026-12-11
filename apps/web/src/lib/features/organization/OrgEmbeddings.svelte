<!--
  The embeddings of the organization's search, for its administrators: who
  makes the vectors its search finds by meaning with (the providers its plan
  lets it choose), the model, an endpoint of its own for `custom`, a key, and
  whether this service's own model is refused. A key is typed to be stored and
  never shown again: what is shown of a stored one is its last characters
  (`…abcd`); a stored key is kept only for the provider and endpoint it was
  given for, and the section says so before a change would drop it.

  The section says where the text goes now (or why nowhere: its search is by
  its words alone), the model of its vectors and how far they have come. The
  settings are read when the section is shown and saved together; what the
  server has after a save is what is shown. Trying asks where the text goes
  now for the vector of a text of no member's.
-->
<script lang="ts">
  import { onMount } from 'svelte';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { getLocale } from '$lib/i18n/paraglide/runtime.js';
  import { isBackendError } from '$lib/state/backend.ts';
  import type {
    EmbeddingsProvider,
    OrgEmbeddingsChange,
    OrgEmbeddingsSettings,
    OrgEmbeddingsTest,
  } from '$lib/state/org-embeddings.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';

  interface Props {
    read: () => Promise<OrgEmbeddingsSettings>;
    save: (change: OrgEmbeddingsChange) => Promise<OrgEmbeddingsSettings>;
    test: () => Promise<OrgEmbeddingsTest>;
  }

  let { read, save, test }: Props = $props();

  const uid = $props.id();
  let settings = $state.raw<OrgEmbeddingsSettings>();
  let provider = $state<EmbeddingsProvider>('hosted');
  let model = $state('');
  let endpoint = $state('');
  let apiKey = $state('');
  let clearKey = $state(false);
  let privateOnly = $state(false);
  let busy = $state(false);
  let problem = $state('');
  let notice = $state('');

  const PROVIDER_NAMES: Record<EmbeddingsProvider, () => string> = {
    hosted: m.org_embeddings_provider_hosted,
    openai: m.org_embeddings_provider_openai,
    gemini: m.org_embeddings_provider_gemini,
    voyage: m.org_embeddings_provider_voyage,
    custom: m.org_embeddings_provider_custom,
  };

  function accept(value: OrgEmbeddingsSettings): void {
    settings = value;
    provider = value.provider;
    model = value.model;
    endpoint = value.endpoint ?? '';
    apiKey = '';
    clearKey = false;
    privateOnly = value.privateOnly;
  }

  /** The providers to choose from: the plan's, and the one stored if the plan no longer gives it. */
  const choices = $derived(
    !settings || settings.providers.includes(settings.provider)
      ? (settings?.providers ?? [])
      : [settings.provider, ...settings.providers],
  );
  const keyed = $derived(provider !== 'hosted');
  /** A stored key that a save of what is typed would drop: another provider or endpoint, no key typed. */
  const keyDropped = $derived(
    settings?.hasApiKey === true &&
      apiKey.trim() === '' &&
      (provider !== settings.provider ||
        (provider === 'custom' && endpoint.trim() !== (settings.endpoint ?? ''))),
  );

  function why(word: string | null | undefined): string {
    switch (word) {
      case 'personal_space':
        return m.org_embeddings_why_personal_space();
      case 'not_entitled':
        return m.org_embeddings_why_not_entitled();
      case 'private_only':
        return m.org_embeddings_why_private_only();
      case 'no_service':
        return m.org_embeddings_why_no_service();
      case 'no_key':
        return m.org_embeddings_why_no_key();
      case 'bad_endpoint':
        return m.org_embeddings_why_bad_endpoint();
      default:
        return m.org_embeddings_serving_none();
    }
  }

  function tested(result: OrgEmbeddingsTest): string {
    switch (result.outcome) {
      case 'ok':
        return m.org_embeddings_test_ok({ model: result.model ?? '' });
      case 'busy':
        return m.org_embeddings_test_busy();
      case 'timeout':
        return m.org_embeddings_test_timeout();
      case 'rate_limited':
        return m.org_embeddings_test_rate_limited();
      case 'breaker_open':
        return m.org_embeddings_test_breaker_open();
      case 'provider_failed':
        return m.org_embeddings_test_failed();
      default:
        return why(result.outcome);
    }
  }

  function problemOf(error: unknown): string {
    if (!isBackendError(error)) return m.org_embeddings_failed();
    if (error.reason === 'plan_limit') return m.org_embeddings_refused_plan();
    if (error.reason === 'secret_key_required') return m.org_ai_refused_secret_key();
    if (error.status === 400) return m.org_embeddings_refused_invalid();
    if (error.status === 404) return m.org_missing();
    if (error.status === 429) return m.org_embeddings_test_busy();
    return m.org_embeddings_failed();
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

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    const key = apiKey.trim();
    const change: OrgEmbeddingsChange = {
      provider,
      ...(keyed && model.trim() ? { model: model.trim() } : {}),
      ...(provider === 'custom' ? { endpoint: endpoint.trim() } : {}),
      ...(keyed && key ? { apiKey: key } : {}),
      ...(keyed && clearKey && !key ? { clearApiKey: true } : {}),
      ...(settings?.canEnforcePrivate ? { privateOnly } : {}),
    };
    void run(async () => {
      accept(await save(change));
      notice = m.org_embeddings_saved();
    });
  }

  function testProblemOf(error: unknown): string {
    if (isBackendError(error)) {
      if (error.status === 429) return m.org_embeddings_test_busy();
      if (error.status === 404) return m.org_missing();
    }
    return m.org_embeddings_test_failed();
  }

  function onProviderChange(): void {
    // Changing destination clears any unsaved key so credentials are never rebound silently.
    apiKey = '';
    clearKey = false;
    model = provider === settings?.provider ? settings.model : '';
  }

  function onEndpointInput(): void {
    // Changing a custom endpoint clears any unsaved key bound to the prior destination.
    apiKey = '';
    clearKey = false;
  }

  function formatCount(value: number, cap: number): string {
    return value >= cap ? `${count.format(cap)}+` : count.format(value);
  }

  function tryIt(): void {
    void run(async () => {
      const result = await test();
      if (result.outcome === 'ok') notice = tested(result);
      else problem = tested(result);
    }, testProblemOf);
  }

  const count = $derived(new Intl.NumberFormat(getLocale()));
  const serving = $derived(
    !settings
      ? ''
      : settings.serving === 'platform'
        ? m.org_embeddings_serving_platform()
        : settings.serving === 'own'
          ? m.org_embeddings_serving_own()
          : why(settings.whyNone),
  );
</script>

<section class="flex flex-col gap-3" aria-labelledby="{uid}-heading" data-testid="org-embeddings">
  <h2 id="{uid}-heading" class="text-base font-semibold">{m.org_embeddings()}</h2>
  <p class="text-xs text-muted-foreground">{m.org_embeddings_hint()}</p>
  {#if settings}
    <div class="grid gap-1 text-sm" data-testid="org-embeddings-state">
      <p data-testid="org-embeddings-serving">{serving}</p>
      {#if settings.activeModel}
        <p class="text-xs text-muted-foreground">
          {m.org_embeddings_progress({
            model: settings.activeModel,
            chunks: formatCount(settings.progress.embeddedChunks, settings.progress.cap),
            owed: formatCount(settings.progress.owed, settings.progress.cap),
            failed: formatCount(settings.progress.failed, settings.progress.cap),
          })}
        </p>
      {/if}
      {#if settings.progress.backfilling}
        <p class="text-xs text-muted-foreground">{m.org_embeddings_backfilling()}</p>
      {/if}
      {#if typeof settings.pausedUntil === 'number' && settings.pausedUntil > Date.now()}
        <p class="text-xs text-muted-foreground" data-testid="org-embeddings-paused">
          {m.org_embeddings_paused({
            time: new Date(settings.pausedUntil).toLocaleString(getLocale()),
          })}
        </p>
      {/if}
    </div>
    <form class="flex flex-col gap-3 rounded-md border px-3 py-2" onsubmit={submit}>
      <div class="grid gap-1">
        <label for="{uid}-provider" class="text-sm">{m.org_embeddings_provider()}</label>
        <select
          id="{uid}-provider"
          class="min-h-touch w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base fine:md:text-sm"
          bind:value={provider}
          onchange={onProviderChange}
          disabled={busy}
          data-testid="org-embeddings-provider"
        >
          {#each choices as choice (choice)}
            <option value={choice}>{PROVIDER_NAMES[choice]()}</option>
          {/each}
        </select>
      </div>
      {#if keyed}
        <div class="grid gap-1">
          <label for="{uid}-model" class="text-sm">{m.org_embeddings_model()}</label>
          <Input
            id="{uid}-model"
            bind:value={model}
            maxlength={128}
            autocomplete="off"
            spellcheck={false}
            placeholder={m.org_embeddings_model_placeholder()}
            disabled={busy}
            class="text-base md:text-sm roomy:h-touch"
            data-testid="org-embeddings-model"
          />
        </div>
      {/if}
      {#if provider === 'custom'}
        <div class="grid gap-1">
          <label for="{uid}-endpoint" class="text-sm">{m.org_embeddings_endpoint()}</label>
          <Input
            id="{uid}-endpoint"
            type="url"
            bind:value={endpoint}
            oninput={onEndpointInput}
            maxlength={512}
            autocomplete="off"
            spellcheck={false}
            placeholder="https://"
            disabled={busy}
            class="text-base md:text-sm roomy:h-touch"
            data-testid="org-embeddings-endpoint"
          />
        </div>
      {/if}
      {#if keyed}
        <div class="grid gap-1">
          <label for="{uid}-key" class="text-sm">{m.org_embeddings_key()}</label>
          <p class="text-xs text-muted-foreground" data-testid="org-embeddings-key-state">
            {settings.hasApiKey
              ? m.org_embeddings_key_stored({ hint: settings.keyHint })
              : m.org_embeddings_key_none()}
          </p>
          <Input
            id="{uid}-key"
            type="password"
            bind:value={apiKey}
            maxlength={512}
            autocomplete="off"
            spellcheck={false}
            placeholder={m.org_embeddings_key_new()}
            disabled={busy}
            class="text-base md:text-sm roomy:h-touch"
            data-testid="org-embeddings-key"
          />
          {#if keyDropped}
            <p class="text-xs text-muted-foreground" data-testid="org-embeddings-key-dropped">
              {m.org_embeddings_key_again()}
            </p>
          {:else if settings.hasApiKey}
            <label class="flex items-center gap-2 text-sm">
              <input
                type="checkbox"
                bind:checked={clearKey}
                disabled={busy || apiKey.trim() !== ''}
                data-testid="org-embeddings-key-clear"
              />
              {m.org_embeddings_key_remove()}
            </label>
          {/if}
        </div>
      {/if}
      {#if settings.canEnforcePrivate}
        <label class="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            bind:checked={privateOnly}
            disabled={busy}
            data-testid="org-embeddings-private-only"
          />
          {m.org_embeddings_private_only()}
        </label>
      {/if}
      <div class="flex flex-wrap gap-2">
        <Button
          type="submit"
          class="roomy:min-h-touch"
          disabled={busy}
          data-testid="org-embeddings-save"
        >
          {m.org_embeddings_save()}
        </Button>
        <Button
          type="button"
          variant="outline"
          class="roomy:min-h-touch"
          disabled={busy}
          data-testid="org-embeddings-test"
          onclick={tryIt}
        >
          {m.org_embeddings_test()}
        </Button>
      </div>
    </form>
  {/if}
  {#if problem}
    <p class="text-sm text-destructive" role="alert" data-testid="org-embeddings-problem">
      {problem}
    </p>
  {:else if notice}
    <p class="text-sm text-muted-foreground" role="status" data-testid="org-embeddings-notice">
      {notice}
    </p>
  {/if}
</section>

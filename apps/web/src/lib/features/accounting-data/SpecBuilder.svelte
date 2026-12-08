<!--
  The specification of an extraction, built visually (variables, view, period, companies,
  basis, policies) or written as TOML, and its preview asked for. Licensed data comes only
  when the reader says they checked its usage class.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { Button } from '$lib/ui/button/index.js';
  import { Input } from '$lib/ui/input/index.js';
  import { Label } from '$lib/ui/label/index.js';
  import { Switch } from '$lib/ui/switch/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  import { problemText } from './problem-text.ts';
  import type { AccountingBasis, AccountingMissing } from './spec.ts';
  import type { AccountingWorkbench } from './workbench.svelte.ts';

  let { bench }: { bench: AccountingWorkbench } = $props();

  const uid = $props.id();
  const SELECT =
    'h-9 rounded-lg border border-input-border bg-transparent pr-8 pl-2 text-base focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 focus-visible:outline-none disabled:opacity-50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch';

  const labels = $derived(
    new Map((bench.dictionary?.variables ?? []).map((one) => [one.name, one.label])),
  );
  const views = $derived(bench.dictionary?.views ?? []);
  const problem = $derived(bench.previewProblem);
</script>

<section class="grid gap-3 rounded-lg border bg-card p-4" aria-labelledby="{uid}-title">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h2 id="{uid}-title" class="text-base font-semibold">{m.accounting_spec()}</h2>
    <div class="flex gap-1" role="group" aria-label={m.accounting_spec()}>
      <Button
        size="sm"
        variant={bench.editingToml ? 'outline' : 'secondary'}
        aria-pressed={!bench.editingToml}
        data-testid="accounting-spec-visual"
        onclick={() => (bench.editingToml = false)}
      >
        {m.accounting_spec_visual()}
      </Button>
      <Button
        size="sm"
        variant={bench.editingToml ? 'secondary' : 'outline'}
        aria-pressed={bench.editingToml}
        data-testid="accounting-spec-toml"
        onclick={() => {
          bench.editAsToml();
        }}
      >
        {m.accounting_spec_toml()}
      </Button>
    </div>
  </div>

  {#if bench.editingToml}
    <div class="grid gap-1.5">
      <Label for="{uid}-toml">{m.accounting_spec_toml_label()}</Label>
      <Textarea
        id="{uid}-toml"
        bind:value={bench.toml}
        spellcheck={false}
        rows={10}
        class="font-mono text-sm roomy:text-base"
        data-testid="accounting-toml"
      />
      <p class="text-xs text-muted-foreground">{m.accounting_spec_toml_hint()}</p>
    </div>
  {:else}
    <div class="grid gap-1.5">
      <h3 class="text-sm font-medium">{m.accounting_variables_chosen()}</h3>
      {#if bench.draft.variables.length === 0}
        <p class="text-sm text-muted-foreground">{m.accounting_variables_none()}</p>
      {:else}
        <ul class="flex flex-wrap gap-1.5" data-testid="accounting-chosen">
          {#each bench.draft.variables as name (name)}
            {@const label = labels.get(name) ?? name}
            <li>
              <button
                type="button"
                class="chip text-sm"
                aria-label={m.accounting_variable_remove({ name: label })}
                onclick={() => {
                  bench.toggleVariable(name);
                }}
              >
                {label} <span aria-hidden="true">×</span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
    <div class="fields">
      <div class="grid gap-1.5">
        <Label for="{uid}-view">{m.accounting_view()}</Label>
        <select id="{uid}-view" class={SELECT} bind:value={bench.draft.curatedView}>
          <option value="">{m.accounting_view_none()}</option>
          {#each views as view (view.name)}
            <option value={view.name}>{view.label}</option>
          {/each}
        </select>
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-from">{m.accounting_period_from()}</Label>
        <Input
          id="{uid}-from"
          bind:value={bench.draft.periodFrom}
          placeholder={m.accounting_period_hint()}
          inputmode="numeric"
          class="roomy:h-touch roomy:text-base"
          data-testid="accounting-period-from"
        />
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-to">{m.accounting_period_to()}</Label>
        <Input
          id="{uid}-to"
          bind:value={bench.draft.periodTo}
          placeholder={m.accounting_period_hint()}
          inputmode="numeric"
          class="roomy:h-touch roomy:text-base"
          data-testid="accounting-period-to"
        />
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-basis">{m.accounting_basis()}</Label>
        <select
          id="{uid}-basis"
          class={SELECT}
          bind:value={
            () => bench.draft.basis, (value: AccountingBasis) => (bench.draft.basis = value)
          }
        >
          <option value="">{m.accounting_basis_default()}</option>
          <option value="consolidated">{m.accounting_basis_consolidated()}</option>
          <option value="separate">{m.accounting_basis_separate()}</option>
          <option value="both">{m.accounting_basis_both()}</option>
        </select>
      </div>
      <div class="grid gap-1.5">
        <Label for="{uid}-missing">{m.accounting_missing()}</Label>
        <select
          id="{uid}-missing"
          class={SELECT}
          bind:value={
            () => bench.draft.missingPolicy,
            (value: AccountingMissing) => (bench.draft.missingPolicy = value)
          }
        >
          <option value="">{m.accounting_missing_default()}</option>
          <option value="keep_with_status">{m.accounting_missing_keep()}</option>
          <option value="complete_cases">{m.accounting_missing_complete()}</option>
        </select>
      </div>
    </div>
    <div class="grid gap-1.5">
      <Label for="{uid}-corps">{m.accounting_corp_codes()}</Label>
      <Textarea
        id="{uid}-corps"
        bind:value={bench.draft.corpCodes}
        rows={2}
        spellcheck={false}
        class="font-mono text-sm roomy:text-base"
        data-testid="accounting-corp-codes"
      />
      <p class="text-xs text-muted-foreground">{m.accounting_corp_codes_hint()}</p>
    </div>
    <label class="flex items-center gap-2 text-sm roomy:min-h-touch">
      <Switch bind:checked={bench.draft.pointInTime} />
      <span>{m.accounting_point_in_time()}</span>
    </label>
  {/if}

  <label class="flex items-center gap-2 text-sm roomy:min-h-touch">
    <Switch bind:checked={bench.allowLicensed} data-testid="accounting-allow-licensed" />
    <span>{m.accounting_allow_licensed()}</span>
  </label>

  <div class="flex flex-wrap items-center gap-2">
    <Button
      class="roomy:min-h-touch"
      disabled={bench.previewing}
      data-testid="accounting-preview-run"
      onclick={() => void bench.runPreview()}
    >
      {bench.previewing ? m.app_loading() : m.accounting_preview_run()}
    </Button>
    {#if problem}
      <p class="text-sm text-destructive" role="alert" data-testid="accounting-preview-problem">
        {problemText(problem)}
      </p>
    {/if}
  </div>
</section>

<style>
  .fields {
    display: grid;
    gap: 0.75rem;
    grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
  }
  .chip {
    border: 1px solid var(--border);
    border-radius: 9999px;
    padding: 0.125rem 0.625rem;
    min-height: 2rem;
  }
  .chip:hover {
    background: var(--accent);
  }
  .chip:focus-visible {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }
</style>

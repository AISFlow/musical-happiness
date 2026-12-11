<!--
  Source-to-fvoci Concept & Terminology Bridge ("쓰시던 서비스에서는 이렇게 부르던 기능입니다").
  Shows 7 selectable source pills, a 1:1 concept mapping table, and 1-line export
  instructions before the user even uploads an archive; for academic & LMS sources, a
  card per format with the one a quick-import link or the dry run named marked.
-->
<script lang="ts">
  import ArrowRightIcon from '@lucide/svelte/icons/arrow-right';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { BridgeSourcePillKey } from '$lib/state/migration-types.ts';

  import AcademicFormatCards from './AcademicFormatCards.svelte';
  import { bridgeGuideOf, SOURCE_PILL_ORDER } from './concept-bridge.ts';
  import type { AcademicFormat } from './migration-focus.ts';

  interface Props {
    selected: BridgeSourcePillKey;
    focus?: AcademicFormat | undefined;
    onSelect: (next: BridgeSourcePillKey) => void;
  }

  let { selected, focus, onSelect }: Props = $props();

  const uid = $props.id();
  const activeGuide = $derived(bridgeGuideOf(selected));
</script>

<section
  class="grid gap-3 rounded-md border bg-card p-4"
  aria-labelledby="{uid}-bridge-heading"
  data-testid="soft-landing-bridge"
>
  <h2 id="{uid}-bridge-heading" class="text-sm font-semibold text-foreground">
    {m.migrate_bridge_title()}
  </h2>

  <div class="flex flex-wrap gap-1.5" role="group" aria-labelledby="{uid}-bridge-heading">
    {#each SOURCE_PILL_ORDER as pillKey (pillKey)}
      {@const pillGuide = bridgeGuideOf(pillKey)}
      {@const active = pillKey === selected}
      <button
        type="button"
        class="inline-flex min-h-touch items-center rounded-md border px-3 py-1 text-xs font-medium {active
          ? 'border-primary bg-muted text-foreground'
          : 'bg-background text-muted-foreground hover:text-foreground'}"
        aria-pressed={active}
        data-testid="bridge-pill-{pillKey}"
        onclick={() => {
          onSelect(pillKey);
        }}
      >
        {pillGuide.label}
      </button>
    {/each}
  </div>

  <div
    class="grid gap-1.5 rounded-md border bg-muted/30 p-3 text-xs"
    data-testid="concept-bridge-table"
  >
    <div
      class="grid items-center gap-2 border-b pb-1.5 font-medium text-muted-foreground"
      style:grid-template-columns="minmax(0, 1fr) auto minmax(0, 1fr)"
    >
      <span>{m.migrate_bridge_col_source()}</span>
      <span aria-hidden="true"></span>
      <span>{m.migrate_bridge_col_target()}</span>
    </div>

    {#each activeGuide.pairs as pair, idx (`${activeGuide.key}:${idx}`)}
      <div
        class="grid items-center gap-2 py-1"
        style:grid-template-columns="minmax(0, 1fr) auto minmax(0, 1fr)"
        data-testid="concept-bridge-row"
      >
        <span class="break-words text-muted-foreground">{pair.source}</span>
        <ArrowRightIcon class="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
        <span class="font-medium break-words text-foreground">{pair.target}</span>
      </div>
    {/each}
  </div>

  <div
    class="grid gap-1 rounded-md border bg-background p-3 text-xs"
    data-testid="concept-bridge-export"
  >
    <span class="font-medium text-foreground">{m.migrate_bridge_export_label()}</span>
    <p class="break-words text-muted-foreground">{activeGuide.exportHint}</p>
  </div>

  {#if selected === 'academic_lms'}
    <AcademicFormatCards {focus} />
  {/if}
</section>

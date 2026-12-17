<!--
  Who finds a new thing in a shared space: everyone who works there (open, the
  default) or only those it is shared with, presented as a single-row segmented
  control.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import type { ContainerVisibility } from '$lib/logic/wire.ts';

  interface Props {
    visibility: ContainerVisibility;
    workspaceName: string;
  }

  let { visibility = $bindable(), workspaceName }: Props = $props();

  const uid = $props.id();
  const CHOICES: readonly { value: ContainerVisibility; label: () => string }[] = [
    { value: 'open', label: m.new_visibility_open_short },
    { value: 'private', label: m.new_visibility_private_short },
  ];
</script>

<fieldset class="grid min-w-0 gap-1.5" aria-labelledby="{uid}-legend">
  <div class="flex min-w-0 flex-wrap items-center justify-between gap-2">
    <span id="{uid}-legend" class="text-xs font-medium text-muted-foreground">
      {m.new_visibility_label()}
    </span>
    <div class="grid max-w-full min-w-0 grid-cols-2 rounded-lg bg-muted p-0.5">
      {#each CHOICES as choice (choice.value)}
        {@const selected = visibility === choice.value}
        <label
          for="{uid}-{choice.value}"
          class={[
            'relative flex min-h-8 min-w-0 cursor-pointer items-center justify-center rounded-md px-3 text-xs transition-colors select-none roomy:min-h-touch',
            selected
              ? 'bg-background font-semibold text-foreground shadow-xs ring-1 ring-border/60'
              : 'font-medium text-muted-foreground hover:text-foreground',
          ]}
        >
          <input
            id="{uid}-{choice.value}"
            type="radio"
            name="{uid}-visibility"
            value={choice.value}
            bind:group={visibility}
            aria-describedby={choice.value === 'open' && visibility === 'open'
              ? `${uid}-open-hint`
              : undefined}
            data-testid="new-visibility-{choice.value}"
            class="peer absolute inset-0 m-0 size-full cursor-pointer opacity-0"
          />
          <span
            aria-hidden="true"
            class="pointer-events-none absolute inset-0 rounded-md peer-focus-visible:ring-[3px] peer-focus-visible:ring-ring/50"
          ></span>
          <span class="pointer-events-none truncate">{choice.label()}</span>
        </label>
      {/each}
    </div>
  </div>
  {#if visibility === 'open'}
    <p id="{uid}-open-hint" class="text-xs text-muted-foreground">
      {m.new_visibility_open_hint({ workspace: workspaceName })}
    </p>
  {/if}
</fieldset>

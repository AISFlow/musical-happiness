<!--
  How long a focus and its breaks are: one of two usual pairs, or the reader's
  own minutes. They are chosen between stretches; one under way keeps its own.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { FOCUS_PRESETS, LENGTH_LIMITS, type FocusLengths } from '$lib/logic/pomodoro-timer.ts';
  import { Button } from '$lib/ui/button/index.js';

  interface Props {
    lengths: FocusLengths;
    disabled: boolean;
    onChoose: (lengths: FocusLengths) => void;
  }

  let { lengths, disabled, onChoose }: Props = $props();

  const preset = $derived(
    FOCUS_PRESETS.find(
      (one) =>
        one.focusMin === lengths.focusMin &&
        one.shortMin === lengths.shortMin &&
        one.longMin === lengths.longMin,
    ),
  );
  /** The reader asked for minutes of their own, whatever these are. */
  let asked = $state(false);
  const custom = $derived(asked || !preset);

  const fields = $derived([
    { part: 'focusMin', label: m.pomodoro_phase_focus() },
    { part: 'shortMin', label: m.pomodoro_phase_short() },
    { part: 'longMin', label: m.pomodoro_phase_long() },
  ] as const);

  function set(part: keyof FocusLengths, input: HTMLInputElement): void {
    const minutes = input.valueAsNumber;
    if (Number.isFinite(minutes)) onChoose({ ...lengths, [part]: minutes });
    // What was typed may have been cut to the limits, or be no number at all.
    input.value = String(lengths[part]);
  }
</script>

<div class="grid gap-2" role="group" aria-label={m.pomodoro_lengths()} data-testid="focus-lengths">
  <div class="flex flex-wrap items-center gap-1.5">
    {#each FOCUS_PRESETS as one (one.focusMin)}
      <Button
        variant={!custom && preset === one ? 'secondary' : 'ghost'}
        size="sm"
        class="tabular-nums roomy:min-h-touch"
        aria-pressed={!custom && preset === one}
        aria-label={m.pomodoro_preset({ focus: one.focusMin, rest: one.shortMin })}
        data-testid="focus-preset-{one.focusMin}"
        {disabled}
        onclick={() => {
          asked = false;
          onChoose(one);
        }}
      >
        {one.focusMin} / {one.shortMin}
      </Button>
    {/each}
    <Button
      variant={custom ? 'secondary' : 'ghost'}
      size="sm"
      class="roomy:min-h-touch"
      aria-pressed={custom}
      data-testid="focus-preset-custom"
      {disabled}
      onclick={() => {
        asked = true;
      }}
    >
      {m.pomodoro_custom()}
    </Button>
  </div>
  {#if custom}
    <div class="focus-lengths">
      {#each fields as { part, label } (part)}
        <label class="grid min-w-0 gap-1 text-xs text-muted-foreground">
          {label}
          <input
            type="number"
            inputmode="numeric"
            class="h-8 w-full min-w-0 rounded-lg border border-input-border bg-transparent px-2.5 text-base text-foreground tabular-nums fine:md:text-sm roomy:min-h-touch"
            min={LENGTH_LIMITS.min}
            max={LENGTH_LIMITS.max}
            value={lengths[part]}
            data-testid="focus-custom-{part}"
            {disabled}
            onchange={(event) => {
              set(part, event.currentTarget);
            }}
          />
        </label>
      {/each}
    </div>
  {/if}
</div>

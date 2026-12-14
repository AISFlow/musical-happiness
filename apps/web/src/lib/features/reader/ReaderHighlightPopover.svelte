<!--
  "하이라이트" beside a chosen passage, and what it opens: the colour of the
  highlight and a note to keep with it, in a popover, or a sheet on a phone.
  The passage itself is the article's, kept there while this is open: a press
  on the button does not lose it even where the browser lets the selection go.
-->
<script lang="ts">
  import HighlighterIcon from '@lucide/svelte/icons/highlighter';

  import { READER } from '$lib/api/contract-bounds.ts';
  import { PickerPresentation } from '$lib/components/picker-surface/default-presentation.svelte.ts';
  import PickerSurface from '$lib/components/picker-surface/PickerSurface.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { HIGHLIGHT_COLORS, type HighlightColor } from '$lib/state/reader-types.ts';
  import { Button } from '$lib/ui/button/index.js';
  import { Textarea } from '$lib/ui/textarea/index.js';

  interface Props {
    open?: boolean;
    /** Keeps the highlight; returns undefined on success or an error notice string on failure. */
    onSave: (note: string, color: HighlightColor) => Promise<string | undefined>;
    /** The surface closed without keeping anything. */
    onDismiss: () => void;
  }

  let { open = $bindable(false), onSave, onDismiss }: Props = $props();

  const presentation = new PickerPresentation();
  let note = $state('');
  let color = $state<HighlightColor>('yellow');
  let saving = $state(false);
  let problem = $state('');

  const names: Record<HighlightColor, () => string> = {
    yellow: m.reader_color_yellow,
    green: m.reader_color_green,
    blue: m.reader_color_blue,
    pink: m.reader_color_pink,
  };

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    saving = true;
    problem = '';
    try {
      const error = await onSave(note.trim(), color);
      if (error === undefined) open = false;
      else problem = error;
    } finally {
      saving = false;
    }
  }
</script>

<PickerSurface
  bind:open={
    () => open,
    (next: boolean) => {
      open = next;
      if (next) problem = '';
      if (!next && !saving) onDismiss();
    }
  }
  presentation={presentation.current}
  title={m.reader_highlight_title()}
>
  {#snippet trigger({ props }: { props: Record<string, unknown> })}
    <Button
      {...props}
      size="sm"
      class="shadow-md roomy:min-h-touch"
      data-testid="reader-highlight-open"
      onmousedown={(event: MouseEvent) => {
        event.preventDefault();
      }}
    >
      <HighlighterIcon aria-hidden="true" />
      {m.reader_highlight_selection()}
    </Button>
  {/snippet}
  <form class="panel" onsubmit={save} data-testid="reader-highlight-panel">
    <fieldset class="colors">
      <legend class="legend">{m.reader_highlight_color()}</legend>
      {#each HIGHLIGHT_COLORS as one (one)}
        <label class="swatch" data-color={one}>
          <input type="radio" name="reader-highlight-color" value={one} bind:group={color} />
          <span class="swatch-name">{names[one]()}</span>
        </label>
      {/each}
    </fieldset>
    <Textarea
      bind:value={note}
      aria-label={m.reader_highlight_note()}
      placeholder={m.reader_highlight_note()}
      rows={3}
      maxlength={READER.highlightNoteMaxChars}
      data-picker-focus
      data-testid="reader-highlight-note"
    />
    {#if problem}
      <p class="problem" role="alert" data-testid="reader-highlight-problem">{problem}</p>
    {/if}
    <div class="actions">
      <Button
        type="submit"
        disabled={saving}
        class="roomy:min-h-touch"
        data-testid="reader-highlight-save"
      >
        {m.reader_highlight_save()}
      </Button>
    </div>
  </form>
</PickerSurface>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
    width: 18rem;
    max-width: 100%;
    padding: 0.25rem;
  }

  :global([data-presentation='sheet']) .panel {
    width: 100%;
  }

  .colors {
    display: flex;
    flex-wrap: wrap;
    gap: 0.375rem;
  }

  .legend {
    width: 100%;
    margin-bottom: 0.25rem;
    color: var(--muted-foreground);
    font-size: 0.75rem;
  }

  .swatch {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    min-height: 2rem;
    padding: 0.25rem 0.625rem;
    border: 1px solid var(--border);
    border-radius: 9999px;
    font-size: 0.8125rem;
    cursor: pointer;
  }

  .swatch:has(input:checked) {
    border-color: var(--foreground);
    font-weight: 600;
  }

  .swatch:has(input:focus-visible) {
    outline: 2px solid var(--ring);
    outline-offset: 1px;
  }

  .swatch input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .swatch::before {
    width: 0.875rem;
    height: 0.875rem;
    border-radius: 9999px;
    background: var(--swatch);
    content: '';
  }

  .swatch[data-color='yellow'] {
    --swatch: var(--option-yellow);
  }

  .swatch[data-color='green'] {
    --swatch: var(--option-green);
  }

  .swatch[data-color='blue'] {
    --swatch: var(--option-blue);
  }

  .swatch[data-color='pink'] {
    --swatch: var(--option-pink);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
  }

  .problem {
    color: var(--destructive);
    font-size: 0.8125rem;
  }

  @media (pointer: coarse) {
    .swatch {
      min-height: var(--spacing-touch, 2.75rem);
    }
  }
</style>

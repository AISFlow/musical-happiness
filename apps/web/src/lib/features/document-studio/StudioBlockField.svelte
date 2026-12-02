<!--
  One paragraph of a Word or Hangul document on the studio's page: a field
  of its text that grows with it, set as a heading where the paragraph is
  one. A paragraph is one line of text: Enter goes on to the next paragraph,
  and line breaks pasted in become spaces. A paragraph the studio cannot edit
  (studio-blocks.ts `locked`) is drawn as text, marked, and not focused.
-->
<script lang="ts">
  import LockIcon from '@lucide/svelte/icons/lock';

  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';

  interface Props {
    index: number;
    text: string;
    level: number;
    locked: boolean;
    readOnly: boolean;
    /** What the field is called: a heading, a paragraph, a cell. */
    label: string;
    onText: (text: string) => void;
  }

  let { index, text, level, locked, readOnly, label, onText }: Props = $props();

  const SIZES = [
    '',
    'text-[1.75em]',
    'text-[1.5em]',
    'text-[1.3em]',
    'text-[1.15em]',
    'text-[1.05em]',
    'text-[1em]',
  ];
  const size = $derived(SIZES[level] ?? '');

  let field = $state<HTMLTextAreaElement>();

  /** Sets the field's height to its text's. */
  function fit(target: HTMLTextAreaElement): void {
    target.style.height = 'auto';
    target.style.height = `${target.scrollHeight}px`;
  }

  /** Grows the field to its text again as its width changes (the page's width or zoom). */
  function grow(target: HTMLTextAreaElement): () => void {
    let width = -1;
    const observer = new ResizeObserver(() => {
      if (target.clientWidth === width) return;
      width = target.clientWidth;
      fit(target);
    });
    observer.observe(target);
    return () => {
      observer.disconnect();
    };
  }

  // The field fits its text whenever the text is set: typed, or a draft taken back.
  $effect(() => {
    if (field?.value === text) fit(field);
  });

  function onkeydown(event: KeyboardEvent): void {
    if (event.key !== 'Enter' || isComposing(event) || event.shiftKey) return;
    event.preventDefault();
    const fields = [
      ...document.querySelectorAll<HTMLTextAreaElement>('[data-studio-block]:not([readonly])'),
    ];
    const at = fields.indexOf(event.currentTarget as HTMLTextAreaElement);
    fields[at + 1]?.focus();
  }
</script>

{#if locked}
  <p
    id="studio-block-{index}"
    class={[
      'studio-locked relative my-0 py-0.5 ps-5 whitespace-pre-wrap text-muted-foreground',
      size,
      level > 0 && 'font-semibold',
    ]}
    title={m.documentStudio_locked()}
    tabindex="-1"
    data-testid="studio-block-locked"
  >
    <LockIcon class="absolute start-0 top-[0.35em] size-3.5" aria-hidden="true" />
    <span class="sr-only">{m.documentStudio_locked()}</span>
    {text}
  </p>
{:else}
  <textarea
    id="studio-block-{index}"
    bind:this={field}
    {@attach grow}
    rows="1"
    value={text}
    readonly={readOnly}
    aria-label={label}
    spellcheck="true"
    class={[
      'studio-field block w-full resize-none overflow-hidden rounded-sm border-0 bg-transparent px-0.5 py-0.5 leading-relaxed text-foreground outline-none',
      'focus-visible:bg-accent/40 focus-visible:ring-1 focus-visible:ring-ring',
      size,
      level > 0 && 'font-semibold',
    ]}
    data-studio-block={index}
    data-level={level}
    oninput={(event) => {
      const field = event.currentTarget;
      const flat = field.value.replace(/\r?\n/g, ' ');
      if (flat !== field.value) field.value = flat;
      onText(flat);
    }}
    {onkeydown}></textarea>
{/if}

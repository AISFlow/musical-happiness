<!--
  The `/북마크` prompt for a web address (`bookmark-card.ts`). The card itself is drawn
  as text by `bookmark-card-draw.ts`, in the editor and in the read-only view alike.

  An address may be typed without its scheme (`naver.com`): the field is plain text,
  checked here, so the browser's own check of a URL field does not refuse it.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { isWebUrl } from './schema-rules.ts';

  interface Props {
    /** Resolves and inserts the address entered. */
    onSubmit: (rawUrl: string) => Promise<void>;
    /** Closes the prompt and gives the editor its focus back. */
    onCancel: () => void;
  }

  let { onSubmit, onCancel }: Props = $props();

  let draft = $state('');
  let loading = $state(false);

  function normalizeInputUrl(raw: string): string | undefined {
    const trimmed = raw.trim();
    if (trimmed === '' || /\s/.test(trimmed)) return undefined;
    const withScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
    try {
      const parsed = new URL(withScheme);
      if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return undefined;
      if (parsed.username !== '' || parsed.password !== '') return undefined;
      return isWebUrl(parsed.href) ? parsed.href : undefined;
    } catch {
      return undefined;
    }
  }

  const normalized = $derived(normalizeInputUrl(draft));

  async function handleSubmit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const target = normalized;
    if (!target || loading) return;
    loading = true;
    try {
      await onSubmit(target);
    } finally {
      loading = false;
    }
  }

  function handleKeyDown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onCancel();
    }
  }
</script>

<form
  class="doc-bookmark-prompt"
  data-testid="bookmark-url-prompt"
  novalidate
  onsubmit={(event) => void handleSubmit(event)}
>
  <input
    bind:value={draft}
    type="text"
    inputmode="url"
    class="doc-bookmark-input"
    data-testid="bookmark-url-input"
    aria-label={m.editor_bookmark_url_label()}
    placeholder={m.editor_bookmark_url_placeholder()}
    disabled={loading}
    autocomplete="off"
    spellcheck="false"
    onkeydown={handleKeyDown}
    {@attach (el: HTMLInputElement) => {
      el.focus();
    }}
  />
  <button
    type="submit"
    class="doc-column-btn"
    data-testid="bookmark-url-submit"
    disabled={!normalized || loading}
  >
    {loading ? m.editor_bookmark_loading() : m.editor_bookmark_insert()}
  </button>
  <button
    type="button"
    class="doc-column-btn"
    data-testid="bookmark-url-cancel"
    disabled={loading}
    onclick={() => onCancel()}
  >
    {m.editor_bookmark_cancel()}
  </button>
</form>

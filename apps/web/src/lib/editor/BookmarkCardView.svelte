<!--
  `/북마크` web preview card & inline URL prompt (`bookmark-card.ts`).
  Zero third-party image/favicon hotlinks (PIPA zero-IP-leak invariant).
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';

  import { isWebUrl } from './schema-rules.ts';

  export interface BookmarkCardData {
    url: string;
    domain: string;
    title: string;
    description?: string | undefined;
    siteName?: string | undefined;
  }

  interface Props {
    /** Existing card to display, or omitted when prompting for a URL (`/북마크`). */
    card?: BookmarkCardData | undefined;
    /** Resolves and inserts the entered URL when in prompt mode. */
    onSubmit?: ((rawUrl: string) => Promise<void>) | undefined;
    /** Cancels prompt mode and returns focus to the editor. */
    onCancel?: (() => void) | undefined;
  }

  let { card, onSubmit, onCancel }: Props = $props();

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
  const safeCardUrl = $derived(card && isWebUrl(card.url) ? card.url : undefined);

  async function handleSubmit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const target = normalized;
    if (!target || loading || !onSubmit) return;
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
      onCancel?.();
    }
  }
</script>

{#if card && safeCardUrl}
  <div class="doc-bookmark-card" data-bookmark-card="">
    <a
      class="doc-bookmark-card-link"
      href={safeCardUrl}
      rel="noopener noreferrer"
      target="_blank"
      aria-label={m.editor_bookmark_open({ title: card.title })}
    >
      <span class="doc-bookmark-card-title">{card.title}</span>
      {#if card.description}
        <span class="doc-bookmark-card-description">{card.description}</span>
      {/if}
      <span class="doc-bookmark-card-meta">
        <span class="doc-bookmark-card-domain">{card.domain}</span>
        {#if card.siteName && card.siteName.toLowerCase() !== card.domain.toLowerCase()}
          <span class="doc-bookmark-card-site">{card.siteName}</span>
        {/if}
      </span>
    </a>
  </div>
{:else if onSubmit}
  <form
    class="doc-bookmark-prompt"
    data-testid="bookmark-url-prompt"
    onsubmit={(event) => void handleSubmit(event)}
  >
    <input
      bind:value={draft}
      type="url"
      class="doc-bookmark-input"
      data-testid="bookmark-url-input"
      aria-label={m.editor_bookmark_url_label()}
      placeholder={m.editor_bookmark_url_placeholder()}
      disabled={loading}
      autocomplete="off"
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
      onclick={() => onCancel?.()}
    >
      {m.editor_bookmark_cancel()}
    </button>
  </form>
{/if}

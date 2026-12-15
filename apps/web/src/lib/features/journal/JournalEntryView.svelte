<!--
  Detail view for one chronological journal entry: editable title, backdatable
  `recordedAt` timestamp, normalized tag chips (max 10, <= 40 chars), author
  attribution, action controls, and collaborative rich-text body + backlinks.
  Deliberately omits mood/weather/place widgets (those belong to Diary).
-->
<script lang="ts">
  import ClockIcon from '@lucide/svelte/icons/clock';
  import TagIcon from '@lucide/svelte/icons/tag';
  import XIcon from '@lucide/svelte/icons/x';
  import { onDestroy, untrack, type Snippet } from 'svelte';

  import { autosize } from '$lib/components/autosize.ts';
  import WideContentToggle from '$lib/components/wide-content-toggle/WideContentToggle.svelte';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { isComposing } from '$lib/keys.ts';
  import { paneWidths } from '$lib/layout/pane-widths.svelte.ts';
  import { browserTimeZone } from '$lib/regional.ts';
  import { displayDateTime } from '$lib/logic/format.ts';
  import type { JournalEntryStore } from '$lib/state/journal-entry.svelte.ts';
  import {
    JOURNAL_MAX_TAGS,
    JOURNAL_TAG_MAX_CHARS,
    JOURNAL_TITLE_MAX_CHARS,
    type JournalEntryDetail,
    type JournalEntryPatch,
  } from '$lib/state/journal-types.ts';

  import { addNormalizedTag, fromDateTimeLocal, toDateTimeLocal } from './journal-helpers.ts';

  interface Props {
    store: JournalEntryStore;
    detail: JournalEntryDetail;
    canEdit: boolean;
    autofocus?: boolean;
    authorName?: string | undefined;
    locale: string;
    timeZone: string | undefined;
    hourCycle: 'h12' | 'h23' | undefined;
    onPatch: (patch: JournalEntryPatch) => Promise<boolean>;
    body: Snippet<[JournalEntryStore]>;
    actions?: Snippet<[JournalEntryStore]> | undefined;
  }

  let {
    store,
    detail,
    canEdit,
    autofocus = false,
    authorName,
    locale,
    timeZone,
    hourCycle,
    onPatch,
    body,
    actions,
  }: Props = $props();

  const uid = $props.id();
  const PAUSE = 800;

  let titleField = $state<HTMLTextAreaElement>();
  let draftTitle = $state(untrack(() => detail.title));
  let editingTitle = $state(false);
  let titleTimer: ReturnType<typeof setTimeout> | undefined;
  let unsavedTitle = $state<string | undefined>(undefined);
  let lastDetailTitle = untrack(() => detail.title);
  let confirmedTitle = lastDetailTitle;
  let draftVersion = 0;
  let titleSaving = false;
  let saveRequest = 0;
  let tagInput = $state('');

  $effect(() => {
    const stored = detail.title;
    untrack(() => {
      if (stored === lastDetailTitle) return;
      lastDetailTitle = stored;
      if (!titleSaving && unsavedTitle === undefined) confirmedTitle = stored;
      if (!editingTitle && unsavedTitle === undefined && !titleSaving) draftTitle = stored;
    });
  });

  $effect(() => {
    const target = titleField;
    if (autofocus && canEdit && target) {
      untrack(() => {
        target.focus();
      });
    }
  });

  async function saveTitle(): Promise<void> {
    clearTimeout(titleTimer);
    titleTimer = undefined;
    if (titleSaving) {
      if (unsavedTitle !== undefined) saveRequest += 1;
      return;
    }
    let handled = ++saveRequest;
    titleSaving = true;
    try {
      while (unsavedTitle !== undefined) {
        if (!canEdit || store.removed) return;
        const title = unsavedTitle.trim();
        const version = draftVersion;
        if (title === confirmedTitle) {
          if (draftVersion === version) unsavedTitle = undefined;
          return;
        }
        let saved: boolean;
        try {
          saved = await onPatch({ title });
        } catch {
          saved = false;
        }
        if (saved) {
          confirmedTitle = title;
          if (draftVersion === version && unsavedTitle.trim() === title) {
            unsavedTitle = undefined;
            return;
          }
        } else {
          confirmedTitle = detail.title;
        }
        const latest = saveRequest;
        if (latest === handled) return;
        handled = latest;
      }
    } finally {
      titleSaving = false;
      if (!editingTitle && unsavedTitle === undefined) draftTitle = confirmedTitle;
    }
  }

  function onTitleInput(event: Event & { currentTarget: HTMLTextAreaElement }): void {
    draftTitle = event.currentTarget.value.replace(/\s*[\r\n]+\s*/g, ' ');
    unsavedTitle = draftTitle;
    draftVersion += 1;
    clearTimeout(titleTimer);
    titleTimer = setTimeout(() => {
      void saveTitle();
    }, PAUSE);
  }

  function onTitleKey(event: KeyboardEvent): void {
    if (isComposing(event)) return;
    if (event.key === 'Enter') {
      event.preventDefault();
      titleField?.blur();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      clearTimeout(titleTimer);
      titleTimer = undefined;
      draftVersion += 1;
      unsavedTitle = undefined;
      draftTitle = confirmedTitle;
      titleField?.blur();
    }
  }

  function onTitleBlur(): void {
    editingTitle = false;
    if (unsavedTitle !== undefined) {
      draftTitle = draftTitle.trim();
      unsavedTitle = draftTitle;
      void saveTitle();
    } else {
      draftTitle = confirmedTitle;
    }
  }

  onDestroy(() => {
    void saveTitle();
  });

  function onRecordedAtChange(event: Event & { currentTarget: HTMLInputElement }): void {
    const ms = fromDateTimeLocal(event.currentTarget.value, timeZone);
    if (ms !== undefined && ms !== detail.recordedAt) {
      void onPatch({ recordedAt: ms });
    }
  }

  function commitTag(): void {
    const next = addNormalizedTag(detail.tags, tagInput);
    if (!next) {
      tagInput = '';
      return;
    }
    tagInput = '';
    void onPatch({ tags: next });
  }

  function removeTag(tag: string): void {
    void onPatch({ tags: detail.tags.filter((item) => item !== tag) });
  }

  function onTagKey(event: KeyboardEvent): void {
    if (isComposing(event)) return;
    if (event.key === 'Enter' || event.key === ',') {
      event.preventDefault();
      commitTag();
    }
  }

  const TITLE_CLASS = 'w-full min-w-0 text-2xl font-semibold tracking-tight @columns/pane:text-3xl';
</script>

<article
  class={[
    'journal-article-measure mx-auto flex w-full flex-col gap-4 px-4 py-6 @columns/pane:px-8',
    paneWidths.wideContent ? 'max-w-none' : 'max-w-3xl',
  ]}
  aria-label={detail.title || m.journal_entry_untitled()}
  data-testid="journal-entry-view"
  data-entry-id={detail.id}
  data-wide={paneWidths.wideContent ? '' : undefined}
>
  <header class="flex flex-col gap-2.5 border-b pb-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
        <span class="inline-flex items-center gap-1.5">
          <ClockIcon class="size-3.5 shrink-0" aria-hidden="true" />
          {#if canEdit}
            <label for="{uid}-recorded-at" class="sr-only">{m.journal_entry_recorded_at()}</label>
            <input
              id="{uid}-recorded-at"
              type="datetime-local"
              value={toDateTimeLocal(detail.recordedAt, timeZone)}
              aria-label={m.journal_entry_recorded_at()}
              data-testid="journal-entry-recorded-at"
              class="min-h-7 rounded-md border border-input-border bg-background px-2 text-base text-foreground fine:md:text-xs roomy:min-h-touch"
              onchange={onRecordedAtChange}
            />
          {:else}
            <time datetime={new Date(detail.recordedAt).toISOString()}>
              {displayDateTime(detail.recordedAt, {
                locale,
                timeZone: timeZone || browserTimeZone(),
                hourCycle: hourCycle ?? 'h23',
              })}
            </time>
          {/if}
        </span>
        {#if authorName}
          <span data-testid="journal-entry-author">{m.journal_entry_by({ name: authorName })}</span>
        {/if}
      </div>
      <div class="flex items-center gap-1">
        <WideContentToggle />
        {@render actions?.(store)}
      </div>
    </div>

    {#if canEdit}
      <h1 class="sr-only">
        {(editingTitle || unsavedTitle !== undefined ? draftTitle.trim() : detail.title) ||
          m.journal_entry_untitled()}
      </h1>
      <textarea
        bind:this={titleField}
        bind:value={draftTitle}
        rows="1"
        maxlength={JOURNAL_TITLE_MAX_CHARS}
        data-testid="journal-entry-title"
        aria-label={m.journal_entry_title()}
        placeholder={m.journal_entry_untitled()}
        autocomplete="off"
        enterkeyhint="done"
        class={[
          TITLE_CLASS,
          'field-sizing-content resize-none overflow-hidden rounded-md bg-transparent placeholder:text-muted-foreground roomy:min-h-touch',
        ]}
        onfocus={() => {
          editingTitle = true;
        }}
        oninput={onTitleInput}
        onkeydown={onTitleKey}
        onblur={onTitleBlur}
        {@attach autosize(() => draftTitle)}></textarea>
    {:else}
      <h1
        class={[TITLE_CLASS, detail.title === '' && 'text-muted-foreground']}
        data-testid="journal-entry-title"
      >
        {detail.title || m.journal_entry_untitled()}
      </h1>
    {/if}

    <div class="flex flex-wrap items-center gap-1.5" data-testid="journal-entry-tags">
      <TagIcon class="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
      {#each detail.tags as tag (tag)}
        <span
          class="inline-flex items-center gap-1 rounded-full bg-accent px-2 py-0.5 text-xs font-medium text-accent-foreground"
          data-entry-tag={tag}
        >
          #{tag}
          {#if canEdit}
            <button
              type="button"
              class="inline-flex items-center justify-center rounded-full p-0.5 hover:bg-muted roomy:min-h-touch roomy:min-w-touch"
              aria-label={m.journal_entry_tag_remove({ tag })}
              onclick={() => {
                removeTag(tag);
              }}
            >
              <XIcon class="size-3" aria-hidden="true" />
            </button>
          {/if}
        </span>
      {/each}
      {#if canEdit && detail.tags.length < JOURNAL_MAX_TAGS}
        <label for="{uid}-tag" class="sr-only">{m.journal_entry_tags()}</label>
        <input
          id="{uid}-tag"
          type="text"
          bind:value={tagInput}
          maxlength={JOURNAL_TAG_MAX_CHARS + 1}
          placeholder={m.journal_entry_tags_placeholder()}
          data-testid="journal-tag-input"
          class="min-h-7 w-36 rounded-md border border-transparent bg-transparent px-1.5 text-base placeholder:text-muted-foreground hover:border-input-border focus-visible:border-ring focus-visible:outline-none fine:md:text-xs roomy:min-h-touch"
          onkeydown={onTagKey}
          onblur={() => {
            if (tagInput.trim()) commitTag();
          }}
        />
      {/if}
    </div>
  </header>

  {@render body(store)}
</article>

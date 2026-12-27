<!--
  A talk over the whole page: the slide shown, the speaker's notes beside it
  when asked for, and the bar. The page behind is out of reach meanwhile, and
  Tab goes round what is here.

  → PageDown and Space go on, ← PageUp and Shift+Space back, Home and End to
  either end; ↑ and ↓ scroll a slide longer than its room. N shows the notes,
  G all slides, T starts and pauses the timer, Escape closes what is open and
  then the talk. They are left alone where they are somebody else's: a field,
  a button's own Space, the notes while they have the focus (which they
  scroll), a block of the slide that takes one for itself (a list it opened),
  a dialog or a menu that opened over the slides, an image made larger.
-->
<script lang="ts">
  import { on } from 'svelte/events';

  import { NO_PREVIEWS_ATTRIBUTE } from '$lib/editor/reference-preview.ts';
  import { m } from '$lib/i18n/paraglide/messages.js';
  import { inField, isLetterKey } from '$lib/keys.ts';
  import type { BodyNode } from '$lib/logic/body-nodes.ts';

  import { coverPage, FullScreen } from './full-screen.svelte.ts';
  import type { SlideDrawing } from './slide-drawing.ts';
  import SlideControls from './SlideControls.svelte';
  import SlideGrid from './SlideGrid.svelte';
  import SlideStage from './SlideStage.svelte';
  import SpeakerNotes from './SpeakerNotes.svelte';
  import { Talk, TalkTimer } from './talk.svelte.ts';

  interface Props {
    /** The page's title; empty for a page without one. */
    title: string;
    /** The page's body as the talk begins: what is written meanwhile changes no slide. */
    body: BodyNode | null;
    drawing: SlideDrawing;
    onEnd: () => void;
  }

  let { title, body, drawing, onEnd }: Props = $props();

  // svelte-ignore state_referenced_locally (made anew for each talk)
  const talk = new Talk(title, body);
  const timer = new TalkTimer();
  // The browser takes the Escape that leaves the full screen, and no page hears it: with something
  // open over the slides, or a list open in one, it was meant for that, and the talk goes on in
  // the window.
  const screen = new FullScreen(() => {
    if (!covered() && !show?.querySelector('[aria-expanded="true"]')) back();
  });
  $effect(timer.run);

  let show: HTMLElement | undefined;

  /** What opened over the slides; what the slides cover is inert. */
  const OVERLAYS = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]';
  /** What Tab stops at. What a closed toggle hides is not drawn. */
  const STOPS =
    'a[href], summary, :is(button, input, select, textarea):enabled, [tabindex]:not([tabindex="-1"])';
  const HIDDEN = '[inert], details:not([open]) > :not(summary)';
  /** What the notes do with their focus: scroll. */
  const SCROLLS = new Set(['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown']);

  /** Whether something open over the slides has the keys: a dialog or a menu of the app, or an image of an embedded block made larger. */
  function covered(): boolean {
    const dialogs = [...document.querySelectorAll('dialog[open]')];
    const others = [...document.querySelectorAll(OVERLAYS)].filter((each) => !show?.contains(each));
    return [...dialogs, ...others].some((each) => !each.closest('[inert]'));
  }

  /** Escape: out of all slides first, then out of the talk. */
  function back(): void {
    if (talk.gridOpen) talk.gridOpen = false;
    else onEnd();
  }

  function presented(element: HTMLElement): () => void {
    show = element;
    element.setAttribute(NO_PREVIEWS_ATTRIBUTE, '');
    const uncover = coverPage(element);
    const unhear = on(element, 'keydown', heard);
    element.focus({ preventScroll: true });
    screen.enter();
    return () => {
      unhear();
      screen.end();
      uncover();
    };
  }

  /** The focus goes round what can take it in the talk, or in all slides while they are open. */
  function moveFocus(from: Element, by: 1 | -1): void {
    const stops = [...(show?.querySelectorAll<HTMLElement>(STOPS) ?? [])].filter(
      (stop) => !stop.closest(HIDDEN),
    );
    const next = stops.findIndex((stop) => stop === from) + by;
    stops.at(next < 0 ? -1 : next % stops.length)?.focus();
  }

  /** The keys that turn the slides. Whether `key` is one. */
  function turned(key: string, shift: boolean): boolean {
    if (key === ' ') talk.turn(shift ? -1 : 1);
    else if (key === 'ArrowRight' || key === 'PageDown') talk.turn(1);
    else if (key === 'ArrowLeft' || key === 'PageUp') talk.turn(-1);
    else if (key === 'Home') talk.go(0);
    else if (key === 'End') talk.go(talk.count - 1);
    else return false;
    return true;
  }

  /** What a key does here. Whether it does anything. */
  function pressed(event: KeyboardEvent, target: Element): boolean {
    const { key } = event;
    if (key === 'Tab') moveFocus(target, event.shiftKey ? -1 : 1);
    else if (key === 'Escape') back();
    else if (!event.repeat && isLetterKey(event, 'g')) talk.gridOpen = !talk.gridOpen;
    else if (talk.gridOpen) return false;
    else if (!event.repeat && isLetterKey(event, 'n')) talk.notesOpen = !talk.notesOpen;
    else if (!event.repeat && isLetterKey(event, 't')) timer.toggle();
    else if (SCROLLS.has(key) && target.closest('[data-testid="wiki-slides-notes"]')) return false;
    else if (key === 'ArrowDown' || key === 'ArrowUp') {
      const slide = show?.querySelector('[data-testid="wiki-slide"]');
      slide?.scrollBy({ top: key === 'ArrowDown' ? 80 : -80 });
    } else if (key === ' ' && target.closest('button, summary, a')) return false;
    else return turned(key, event.shiftKey);
    return true;
  }

  function heard(event: KeyboardEvent): void {
    const { target } = event;
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
    if (!show || !(target instanceof Element)) return;
    // The boxes of a checklist change nothing here, and are no field.
    const field = inField(target) && !target.matches('[type="checkbox"]');
    if (field && event.key !== 'Tab' && event.key !== 'Escape') return;
    if (target !== document.body && !show.contains(target)) return;
    if (covered() || !pressed(event, target)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
  }

  /**
   * Before anything else hears it: Tab, which nothing in a slide may let out of the talk, and a
   * key pressed on nothing, which the app's own keys would take. Any other is heard as it comes
   * up from where it was pressed (`presented`), after the block that is there.
   */
  function first(event: KeyboardEvent): void {
    if (event.key === 'Tab' || event.target === document.body) heard(event);
  }

  const label = $derived(m.wiki_slides_number({ number: talk.at + 1, count: talk.count }));
</script>

<svelte:window onkeydowncapture={first} />
<svelte:document onfullscreenchange={screen.changed} />

<div
  class="show"
  role="dialog"
  aria-modal="true"
  aria-label={m.wiki_slides_label({ title: title || m.wiki_page_untitled() })}
  tabindex="-1"
  data-testid="wiki-slides"
  {@attach presented}
>
  <div class="talk" inert={talk.gridOpen}>
    <div class="view">
      {#if talk.slide}
        <SlideStage slide={talk.slide} {label} {drawing} onTurn={talk.turn} />
        {#if talk.notesOpen}<SpeakerNotes notes={talk.slide.notes} {drawing} />{/if}
      {/if}
    </div>
    <SlideControls {talk} {timer} {screen} {onEnd} />
  </div>
  {#if talk.gridOpen}
    <SlideGrid
      slides={talk.deck.slides}
      at={talk.at}
      onChoose={(at: number) => {
        talk.go(at);
        talk.gridOpen = false;
      }}
      onClose={() => {
        talk.gridOpen = false;
      }}
    />
  {/if}
</div>

<style>
  .show {
    position: fixed;
    inset: 0;
    z-index: 50;
    height: 100dvh;
    background: var(--background);
    color: var(--foreground);
    outline: none;
    padding: var(--safe-top) var(--safe-right) 0 var(--safe-left);
  }
  .talk {
    display: flex;
    height: 100%;
    flex-direction: column;
  }
  .view {
    display: flex;
    min-height: 0;
    flex: 1 1 0;
  }
  @media (width < 48rem) {
    .view {
      flex-direction: column;
    }
  }
  @media (width >= 48rem) and (height >= 30rem) {
    .view {
      gap: 1rem;
      padding: 1rem 1rem 0.5rem;
    }
  }
</style>

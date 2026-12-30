/**
 * The buttons at the headings of a page of a published site, each of which copies the link
 * to its section. A page may have thousands of headings: the body was looked through for
 * them once, the buttons are plain elements copied from one, and one listener hears them.
 */
import { mount, unmount } from 'svelte';

import { m } from '$lib/i18n/paraglide/messages.js';

import SectionButton from './SectionButton.svelte';
import type { OutlineHeading } from './site-outline.ts';

/** How long a button says that its link was copied, in milliseconds. */
const COPIED_FOR = 2000;

/** What became of a link that was asked for. */
export interface CopiedLink {
  readonly link: string;
  /** The button it was asked for at. */
  readonly button: HTMLElement;
  /** False where the browser let nothing write the clipboard. */
  readonly copied: boolean;
}

export interface SectionLinks {
  /** The link to a section, asked for at the press. */
  linkTo: (slug: string) => string;
  /**
   * Told what became of the last link asked for, and nothing once there is nothing more to
   * say of it; never of one asked for before it, nor of one whose body is gone.
   */
  tell: (link: CopiedLink | undefined) => void;
}

/** The button all others are copies of; it hears nothing itself. */
function patternButton(): HTMLElement {
  const target = document.createElement('div');
  const button = mount(SectionButton, { target });
  const pattern = target.cloneNode(true) as HTMLElement;
  void unmount(button);
  const found = pattern.querySelector('button');
  if (!found) throw new Error('the button of a section is not drawn');
  return found;
}

/** The words of a heading as they are read out: not the icon of a page it refers to. */
function wordsOf(node: Node): string {
  if (node instanceof Element && node.getAttribute('aria-hidden') === 'true') return '';
  if (node instanceof Text) return node.data;
  return Array.from(node.childNodes, wordsOf).join('');
}

/** Writes the clipboard within the press, or WebKit takes it for a request no person made. */
async function write(link: string): Promise<void> {
  // Where a page has no clipboard at all (an insecure one), this fails as a refusal does.
  await navigator.clipboard.writeText(link);
}

/**
 * Puts a button at the end of each of `headings` as `body` draws it among its headings
 * (`drawn`), in a place of its own: a body keeps its spaces, and those around the button
 * would take a line. Gives back what takes the buttons away.
 */
export function linkSections(
  body: HTMLElement,
  drawn: ArrayLike<HTMLElement>,
  headings: readonly OutlineHeading[],
  { linkTo, tell }: SectionLinks,
): () => void {
  const pattern = patternButton();
  const headingOf = new Map<Element, OutlineHeading>();
  const placed: { heading: HTMLElement; place: HTMLElement }[] = [];
  for (const heading of headings) {
    const element = drawn[heading.at];
    if (!element) continue;
    const button = pattern.cloneNode(true) as HTMLElement;
    const label = m.public_site_section_copy({ title: heading.text });
    button.setAttribute('aria-label', label);
    button.setAttribute('title', label);
    headingOf.set(button, heading);
    const place = document.createElement('span');
    place.className = 'section-link';
    place.setAttribute('data-print-hide', '');
    place.append(button);
    // Called by its own words, those of its references too, and not by the button's.
    element.setAttribute('aria-label', wordsOf(element).trim());
    element.append(place);
    placed.push({ heading: element, place });
  }

  /** The last link asked for; another number once the buttons are gone. */
  let asked = 0;
  let saying: ReturnType<typeof setTimeout> | undefined;
  let said: HTMLElement | undefined;

  function say(result: CopiedLink | undefined): void {
    clearTimeout(saying);
    said?.removeAttribute('data-copied');
    said = result?.copied ? result.button : undefined;
    if (said) {
      said.setAttribute('data-copied', '');
      saying = setTimeout(() => {
        say(undefined);
      }, COPIED_FOR);
    }
    tell(result);
  }

  function onclick({ target }: MouseEvent): void {
    const button = target instanceof Element && target.closest<HTMLElement>('.section-link button');
    const heading = button && headingOf.get(button);
    if (!heading) return;
    const link = linkTo(heading.slug);
    const asking = ++asked;
    const answer = (copied: boolean) => (): void => {
      if (asking === asked) say({ link, button, copied });
    };
    write(link).then(answer(true), answer(false));
  }

  body.addEventListener('click', onclick);
  return () => {
    asked += 1;
    body.removeEventListener('click', onclick);
    say(undefined);
    for (const { heading, place } of placed) {
      place.remove();
      heading.removeAttribute('aria-label');
    }
  };
}

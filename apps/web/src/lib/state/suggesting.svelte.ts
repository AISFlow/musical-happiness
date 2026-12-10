/**
 * The blocks whose body is being suggested in (a card's or a page's). A cover or an icon
 * is no part of a body, and no suggestion could hold its change: while suggesting, they
 * are not changed. The review of a body puts its block here (`InlineReviewBridge`); the
 * card and the page read it.
 */
import { SvelteSet } from 'svelte/reactivity';

export const suggestingIn = new SvelteSet<string>();

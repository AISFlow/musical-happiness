/**
 * What `read` gives, or the list it gave before while that holds the very same things in the same
 * order. For a `$derived` over a list made anew by every change near it: what is worked out from
 * the list is then worked out again only for a change to the list itself.
 */
export function keptList<One>(read: () => readonly One[]): () => readonly One[] {
  let kept: readonly One[] = [];
  return () => {
    const next = read();
    const same = next.length === kept.length && next.every((one, at) => one === kept[at]);
    if (!same) kept = next;
    return kept;
  };
}

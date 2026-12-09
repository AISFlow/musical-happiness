/**
 * A client of the server fetched as its own chunk on first use (`requests.ts`): kept once
 * it loads, and asked for again after a load that failed, so that the next use retries.
 */
export function lazyClient<T>(load: () => Promise<T>): () => Promise<T> {
  let kept: Promise<T> | undefined;
  return () =>
    (kept ??= load().catch((error: unknown) => {
      kept = undefined;
      throw error;
    }));
}

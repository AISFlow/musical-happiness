/**
 * A client fetched as its own chunk on first use. `load` runs once and what it made is
 * kept for every later call; when it fails, nothing is kept, and the next call asks for
 * the chunk again.
 */
export function lazyClient<T>(load: () => Promise<T>): () => Promise<T> {
  let loading: Promise<T> | undefined;
  return () =>
    (loading ??= load().catch((error: unknown) => {
      loading = undefined;
      throw error;
    }));
}

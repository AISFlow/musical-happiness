/**
 * A part of the API kept in a chunk of its own: loaded the first time it is asked for and
 * kept, or loaded anew the next time it is asked for when the load failed.
 */
export function loadOnce<T>(load: () => Promise<T>): () => Promise<T> {
  let loaded: Promise<T> | undefined;
  return () =>
    (loaded ??= load().catch((error: unknown) => {
      loaded = undefined;
      throw error;
    }));
}

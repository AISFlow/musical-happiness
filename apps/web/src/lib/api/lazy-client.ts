/**
 * A client fetched as its own chunk on first use: every caller shares the one
 * fetch, and a fetch that failed (a lost connection, a deploy that took the
 * chunk away) is tried again by the next caller instead of failing for good.
 */
export function lazyClient<Module, Client>(
  load: () => Promise<Module>,
  make: (module: Module) => Client,
): () => Promise<Client> {
  let client: Promise<Client> | undefined;
  return () =>
    (client ??= load().then(make, (error: unknown) => {
      client = undefined;
      throw error;
    }));
}

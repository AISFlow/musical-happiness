/**
 * Reusable cancellable async-engine mount lifecycle helper for lazy WebGL, Canvas,
 * and WASM renderers (e.g. MapLibre GL + PMTiles).
 *
 * Pairs a monotonic `attempt` counter with an `AbortController` so rapid unmount,
 * route navigation, or prop reconfiguration mid-import can never attach a stale
 * engine instance or leak a WebGL context / `ResizeObserver`.
 */

export interface AsyncEngineMount<Engine, Instance> {
  /** Dynamically imports or initializes the underlying rendering engine. */
  load: (signal: AbortSignal) => Promise<Engine>;
  /** Synchronously constructs the renderer bound to the DOM host after `load` resolves. */
  create: (engine: Engine, signal: AbortSignal) => Instance;
  /** Deterministic teardown invoked on unmount or replacement (e.g. `ResizeObserver.disconnect()` + `map.remove()`). */
  destroy: (instance: Instance) => void;
  /** Optional hook fired if `load` or `create` throws while the mount is still current. */
  onError?: ((error: unknown) => void) | undefined;
}

export interface AsyncEngineLifecycle {
  /** Starts a new cancellable mount attempt and returns its deterministic cleanup function. */
  mount<Engine, Instance>(spec: AsyncEngineMount<Engine, Instance>): () => void;
}

/**
 * Creates a lifecycle controller that enforces strictly serialized, cancellable
 * async mounts with monotonic attempt tokens.
 */
export function createAsyncEngineLifecycle(): AsyncEngineLifecycle {
  let attempt = 0;
  let activeDispose: (() => void) | undefined;

  return {
    mount<Engine, Instance>(spec: AsyncEngineMount<Engine, Instance>): () => void {
      // Dispose any still-active or in-flight prior mount before starting a new attempt.
      activeDispose?.();
      activeDispose = undefined;

      const mine = ++attempt;
      const controller = new AbortController();
      let instance: Instance | undefined;
      let disposed = false;

      const isCurrent = (): boolean => !disposed && !controller.signal.aborted && mine === attempt;

      const dispose = (): void => {
        if (disposed) return;
        disposed = true;
        controller.abort();
        if (mine === attempt) attempt += 1;
        if (activeDispose === dispose) activeDispose = undefined;
        if (instance !== undefined) {
          const toDestroy = instance;
          instance = undefined;
          spec.destroy(toDestroy);
        }
      };

      activeDispose = dispose;

      void (async () => {
        try {
          const engine = await spec.load(controller.signal);
          if (!isCurrent()) return;
          const created = spec.create(engine, controller.signal);
          if (!isCurrent()) {
            spec.destroy(created);
            return;
          }
          instance = created;
        } catch (error) {
          if (isCurrent()) spec.onError?.(error);
        }
      })();

      return dispose;
    },
  };
}

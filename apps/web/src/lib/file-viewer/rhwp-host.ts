/**
 * Imperative sandboxed host for `vendor/rhwp-studio`, bundled inside the lazy
 * `FileEditor.svelte` chunk so the editor frame bridge stays strictly lazy and
 * deterministically tears down its `ResizeObserver`, theme `MutationObserver`,
 * and iframe on unmount.
 */
import type { EditingSession } from './editing.svelte.ts';
import type { EditorTokenKey, EditorTokens } from './editor-protocol.ts';
import type { Theme } from './protocol.ts';

const CSS_TOKEN_PROPERTIES: Readonly<Record<EditorTokenKey, string>> = {
  background: '--background',
  foreground: '--foreground',
  card: '--card',
  muted: '--muted',
  mutedForeground: '--muted-foreground',
  border: '--border',
  inputBorder: '--input-border',
  accent: '--accent',
  primary: '--primary',
  primaryForeground: '--primary-foreground',
  ring: '--ring',
  destructive: '--destructive',
};

/** Reads the host document's resolved canonical design-token CSS variables. */
export function readDesignTokens(doc: Document): EditorTokens {
  const styles = doc.defaultView?.getComputedStyle(doc.documentElement);
  const read = (property: string): string => styles?.getPropertyValue(property).trim() ?? '';
  return {
    background: read(CSS_TOKEN_PROPERTIES.background),
    foreground: read(CSS_TOKEN_PROPERTIES.foreground),
    card: read(CSS_TOKEN_PROPERTIES.card),
    muted: read(CSS_TOKEN_PROPERTIES.muted),
    mutedForeground: read(CSS_TOKEN_PROPERTIES.mutedForeground),
    border: read(CSS_TOKEN_PROPERTIES.border),
    inputBorder: read(CSS_TOKEN_PROPERTIES.inputBorder),
    accent: read(CSS_TOKEN_PROPERTIES.accent),
    primary: read(CSS_TOKEN_PROPERTIES.primary),
    primaryForeground: read(CSS_TOKEN_PROPERTIES.primaryForeground),
    ring: read(CSS_TOKEN_PROPERTIES.ring),
    destructive: read(CSS_TOKEN_PROPERTIES.destructive),
  };
}

export interface RhwpHostOptions {
  /** Address of the sandboxed `editor-frame.html` document. */
  address: string;
  /** Accessible iframe title naming the open document. */
  title: string;
  /** Current resolved host theme (`light` or `dark`). */
  theme: () => Theme;
  /** Optional abort signal cancelling the host cleanly on unmount. */
  signal?: AbortSignal | undefined;
}

export interface RhwpHostHandle {
  /** The mounted sandboxed iframe element. */
  readonly frame: HTMLIFrameElement;
  /** Sends the resolved theme and canonical CSS design tokens to the sandboxed frame. */
  syncTheme(theme: Theme): void;
  /** Reveals or hides the iframe while the document opens. */
  setVisible(visible: boolean): void;
  /** Deterministically disconnects observers, detaches listeners, and removes the iframe. */
  destroy(): void;
}

/**
 * Mounts the sandboxed `rhwp-studio` iframe into `container`, connects `session`,
 * observes host container resizes, and returns an idempotent imperative handle.
 */
export function mountRhwpHost(
  container: HTMLElement,
  session: EditingSession,
  options: RhwpHostOptions,
): RhwpHostHandle {
  const doc = container.ownerDocument;
  const frame = doc.createElement('iframe');
  frame.src = options.address;
  frame.setAttribute('sandbox', 'allow-scripts');
  frame.setAttribute('referrerpolicy', 'no-referrer');
  frame.title = options.title;
  frame.className = 'size-full border-0 invisible';
  frame.dataset.testid = 'file-editor-frame';
  container.replaceChildren(frame);

  const detachSession = session.attach(frame);
  let destroyed = false;
  let lastWidth = 0;
  let lastHeight = 0;

  let observer: ResizeObserver | undefined;
  if (typeof ResizeObserver !== 'undefined') {
    observer = new ResizeObserver((entries) => {
      if (destroyed) return;
      const rect = entries[0]?.contentRect;
      const width = Math.round(rect?.width ?? container.clientWidth);
      const height = Math.round(rect?.height ?? container.clientHeight);
      if (width <= 0 || height <= 0 || (width === lastWidth && height === lastHeight)) return;
      lastWidth = width;
      lastHeight = height;
      session.notifyResize(width, height);
    });
    observer.observe(container);
  }

  let themeObserver: MutationObserver | undefined;
  if (typeof MutationObserver !== 'undefined') {
    // Re-read CSS design tokens AFTER `<html class="dark">` or root inline styles mutate so
    // the sandboxed frame never receives stale pre-toggle variables from an earlier `$effect`.
    themeObserver = new MutationObserver(() => {
      if (destroyed) return;
      session.syncTheme(options.theme(), readDesignTokens(doc));
    });
    themeObserver.observe(doc.documentElement, {
      attributes: true,
      attributeFilter: ['class', 'style'],
    });
  }

  const syncTheme = (theme: Theme): void => {
    if (destroyed) return;
    session.syncTheme(theme, readDesignTokens(doc));
  };

  const setVisible = (visible: boolean): void => {
    if (destroyed) return;
    frame.classList.toggle('invisible', !visible);
  };

  const destroy = (): void => {
    if (destroyed) return;
    destroyed = true;
    options.signal?.removeEventListener('abort', destroy);
    observer?.disconnect();
    observer = undefined;
    themeObserver?.disconnect();
    themeObserver = undefined;
    detachSession();
    frame.src = 'about:blank';
    frame.remove();
  };

  if (options.signal?.aborted) {
    destroy();
  } else {
    options.signal?.addEventListener('abort', destroy, { once: true });
  }

  return { frame, syncTheme, setVisible, destroy };
}

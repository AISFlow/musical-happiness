/**
 * Keyboard shortcut matching for workspace-wide AI Q&A: ⌘J on Apple platforms
 * and Ctrl+J elsewhere, IME-safe and Korean-layout aware (`KeyJ` fallback).
 */
import { isComposing, primaryModifier, shortcutKeys, shortcutLabel } from '$lib/keys.ts';

/** Whether a keyboard event should open or focus the workspace AI Q&A dialog. */
export function opensWorkspaceAi(event: KeyboardEvent, platform?: string): boolean {
  if (event.defaultPrevented || isComposing(event)) return false;
  if (!primaryModifier(event, platform) || event.altKey || event.shiftKey) return false;
  const key = event.key.toLowerCase();
  if (key === 'j') return true;
  return !/^[a-z]$/.test(key) && event.code === 'KeyJ';
}

/** Platform-formatted key label (`⌘J` on Apple devices, else `Ctrl+J`). */
export function workspaceAiKeysLabel(platform?: string): string {
  return shortcutLabel('J', {}, platform);
}

/** ARIA `aria-keyshortcuts` value (`Meta+J` or `Control+J`). */
export function workspaceAiKeysNames(platform?: string): string {
  return shortcutKeys('J', {}, platform);
}

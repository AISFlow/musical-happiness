/** The words of the focus timer. */
import { m } from '$lib/i18n/paraglide/messages.js';
import type { FocusPhase } from '$lib/logic/pomodoro-timer.ts';

import type { FocusNews } from './focus-session.svelte.ts';

export function phaseName(phase: FocusPhase): string {
  switch (phase) {
    case 'focus':
      return m.pomodoro_phase_focus();
    case 'short':
      return m.pomodoro_phase_short();
    case 'long':
      return m.pomodoro_phase_long();
  }
}

export function newsText(news: FocusNews): string {
  switch (news.kind) {
    case 'started':
      return m.pomodoro_news_started({ phase: phaseName(news.phase) });
    case 'left':
      return m.pomodoro_news_left({ phase: phaseName(news.phase), minutes: news.minutes });
    case 'ended':
      return news.phase === 'focus' ? m.pomodoro_news_focus_over() : m.pomodoro_news_break_over();
  }
}

/** What the button that sets the next stretch going says. */
export function startName(phase: FocusPhase): string {
  return phase === 'focus' ? m.pomodoro_start_focus() : m.pomodoro_start_break();
}

/** The time left as a countdown shows it, `24:59` or `1:04:59`: over when it reads zero, not before. */
export function countdown(ms: number): string {
  const seconds = Math.max(0, Math.ceil(ms / 1000));
  const two = (count: number): string => String(count).padStart(2, '0');
  const [hours, minutes] = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60];
  const rest = `${two(minutes)}:${two(seconds % 60)}`;
  return hours > 0 ? `${hours}:${rest}` : rest;
}

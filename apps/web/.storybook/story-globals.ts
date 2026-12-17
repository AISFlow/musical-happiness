import { createContext } from 'svelte';

export interface StoryGlobals {
  readonly locale: 'en' | 'ko';
  readonly theme: 'light' | 'dark';
  readonly density: 'compact' | 'comfortable';
  readonly textSize: string;
}

const [getStoryGlobals, setContextStoryGlobals, hasStoryGlobals] = createContext<StoryGlobals>();

export function provideStoryGlobals(globals: StoryGlobals): void {
  setContextStoryGlobals(globals);
}

export function readStoryGlobals(): StoryGlobals {
  if (hasStoryGlobals()) return getStoryGlobals();
  return { locale: 'en', theme: 'light', density: 'compact', textSize: '100' };
}

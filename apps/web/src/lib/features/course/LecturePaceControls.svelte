<!--
  How the reader plays lectures: the speed, and with `buffered` the time kept
  after each one for going over it. It holds nothing: whoever shows it keeps the pace.
-->
<script lang="ts">
  import { m } from '$lib/i18n/paraglide/messages.js';
  import {
    PLAY_SPEEDS,
    REVIEW_BUFFERS,
    speedLabel,
    type LecturePace,
  } from '$lib/logic/lecture-pacing.ts';

  import { minutesText } from './course-schedule-labels.ts';

  interface Props {
    pace: LecturePace;
    speeds?: readonly number[];
    buffered?: boolean;
    onChange: (pace: LecturePace) => void;
  }

  let { pace, speeds = PLAY_SPEEDS, buffered = false, onChange }: Props = $props();

  const SELECT =
    'h-7 max-w-full min-w-0 rounded-lg border border-input-border bg-transparent pr-8 pl-2.5 text-base text-foreground outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 dark:bg-input/30 fine:md:text-sm roomy:min-h-touch';
</script>

<label class="flex items-center gap-1.5 text-xs text-muted-foreground">
  {m.course_pace_speed()}
  <select
    class={SELECT}
    data-testid="lecture-speed"
    bind:value={
      () => pace.speed,
      (speed: number) => {
        onChange({ ...pace, speed });
      }
    }
  >
    {#each speeds as speed (speed)}
      <option value={speed}>{speedLabel(speed)}</option>
    {/each}
  </select>
</label>
{#if buffered}
  <label class="flex items-center gap-1.5 text-xs text-muted-foreground">
    {m.course_pace_buffer()}
    <select
      class={SELECT}
      data-testid="lecture-buffer"
      bind:value={
        () => pace.bufferMin,
        (bufferMin: number) => {
          onChange({ ...pace, bufferMin });
        }
      }
    >
      {#each REVIEW_BUFFERS as minutes (minutes)}
        <option value={minutes}>{minutesText(minutes)}</option>
      {/each}
    </select>
  </label>
{/if}

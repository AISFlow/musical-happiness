/**
 * Compact localized formatter for backend-computed FSRS next-interval previews
 * (e.g. `10m`, `12h`, `2d`, `6d`, `14d` in English; `10분`, `12시간`, `2일` in Korean).
 */

const MINUTE = 60;
const HOUR = 3600;
const DAY = 86_400;
const MONTH = 30 * DAY;
const YEAR = 365 * DAY;

/** Formats a backend-computed FSRS interval in seconds as a compact button label. */
export function formatFsrsInterval(intervalSeconds: number, locale: string): string {
  const seconds = Math.max(0, Math.round(intervalSeconds));
  const korean = locale.toLowerCase().startsWith('ko');

  if (seconds < MINUTE) return korean ? '1분 미만' : '< 1m';
  if (seconds < HOUR) {
    const minutes = Math.max(1, Math.round(seconds / MINUTE));
    return korean ? `${minutes}분` : `${minutes}m`;
  }
  if (seconds < DAY) {
    const hours = Math.max(1, Math.round(seconds / HOUR));
    return korean ? `${hours}시간` : `${hours}h`;
  }
  if (seconds < MONTH) {
    const days = Math.max(1, Math.round(seconds / DAY));
    return korean ? `${days}일` : `${days}d`;
  }
  if (seconds < YEAR) {
    const months = Math.max(1, Math.round(seconds / MONTH));
    return korean ? `${months}개월` : `${months}mo`;
  }
  const years = Math.max(1, Math.round(seconds / YEAR));
  return korean ? `${years}년` : `${years}y`;
}

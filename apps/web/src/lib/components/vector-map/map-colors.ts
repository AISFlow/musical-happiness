/**
 * Resolves canonical design-token CSS custom properties (`app.css`) into sRGB hex strings
 * for MapLibre GL WebGL paint properties with zero hardcoded color literals.
 */
import type { MapPalette, MapTheme } from './types.ts';

type RgbTuple = readonly [number, number, number];

const FALLBACK_LIGHT: Record<string, RgbTuple> = {
  '--background': [255, 255, 255],
  '--foreground': [28, 30, 34],
  '--muted': [242, 244, 247],
  '--muted-foreground': [102, 112, 133],
  '--border': [224, 228, 235],
  '--primary': [37, 99, 235],
  '--option-blue': [147, 197, 253],
  '--option-green': [167, 243, 208],
};

const FALLBACK_DARK: Record<string, RgbTuple> = {
  '--background': [24, 26, 31],
  '--foreground': [236, 239, 244],
  '--muted': [39, 43, 52],
  '--muted-foreground': [156, 163, 175],
  '--border': [59, 65, 78],
  '--primary': [96, 165, 250],
  '--option-blue': [30, 58, 95],
  '--option-green': [28, 69, 50],
};

function clampByte(n: number): number {
  return Math.max(0, Math.min(255, Math.round(n)));
}

function toHex(tuple: RgbTuple): string {
  const hex = tuple.map((channel) => clampByte(channel).toString(16).padStart(2, '0')).join('');
  return `#${hex}`;
}

function blend(a: RgbTuple, b: RgbTuple, weightB: number): RgbTuple {
  const w = Math.max(0, Math.min(1, weightB));
  const inv = 1 - w;
  return [
    clampByte(a[0] * inv + b[0] * w),
    clampByte(a[1] * inv + b[1] * w),
    clampByte(a[2] * inv + b[2] * w),
  ];
}

function linearToSrgbByte(channel: number): number {
  const clamped = Math.max(0, Math.min(1, channel));
  const encoded = clamped <= 0.0031308 ? 12.92 * clamped : 1.055 * clamped ** (1 / 2.4) - 0.055;
  return clampByte(encoded * 255);
}

/** Pure mathematical Oklch-to-sRGB conversion for headless/jsdom environments. */
function parseOklchValue(raw: string): RgbTuple | undefined {
  const trimmed = raw.trim().toLowerCase();
  if (!trimmed.startsWith('oklch')) return undefined;
  const open = trimmed.indexOf('(');
  const close = trimmed.lastIndexOf(')');
  if (open < 0 || close <= open) return undefined;
  const body =
    trimmed
      .slice(open + 1, close)
      .split('/')[0]
      ?.trim() ?? '';
  const parts = body.split(/\s+/).filter(Boolean);
  if (parts.length < 3) return undefined;
  const lRaw = parts[0] ?? '';
  const lightness = lRaw.endsWith('%') ? Number.parseFloat(lRaw) / 100 : Number.parseFloat(lRaw);
  const chroma = Number.parseFloat(parts[1] ?? '');
  const hueDeg = Number.parseFloat(parts[2] ?? '');
  if (!Number.isFinite(lightness) || !Number.isFinite(chroma) || !Number.isFinite(hueDeg)) {
    return undefined;
  }
  const rad = (hueDeg * Math.PI) / 180;
  const a = chroma * Math.cos(rad);
  const b = chroma * Math.sin(rad);
  const l = (lightness + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (lightness - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (lightness - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
  const g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
  const bl = -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s;
  return [linearToSrgbByte(r), linearToSrgbByte(g), linearToSrgbByte(bl)];
}

/** Resolves any CSS color string via a 1x1 browser canvas when 2D context is available. */
function resolveViaCanvas(cssColor: string): RgbTuple | undefined {
  if (typeof document === 'undefined') return undefined;
  try {
    const canvas = document.createElement('canvas');
    canvas.width = 1;
    canvas.height = 1;
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    if (!ctx) return undefined;
    ctx.clearRect(0, 0, 1, 1);
    ctx.fillStyle = cssColor;
    ctx.fillRect(0, 0, 1, 1);
    const data = ctx.getImageData(0, 0, 1, 1).data;
    if ((data[3] ?? 0) === 0) return undefined;
    return [data[0] ?? 0, data[1] ?? 0, data[2] ?? 0];
  } catch {
    return undefined;
  }
}

function readToken(
  styles: CSSStyleDeclaration | undefined,
  name: string,
  theme: MapTheme,
): RgbTuple {
  const fallback = (theme === 'dark' ? FALLBACK_DARK : FALLBACK_LIGHT)[name] ?? [128, 128, 128];
  const raw = styles?.getPropertyValue(name).trim();
  if (!raw) return fallback;
  return resolveViaCanvas(raw) ?? parseOklchValue(raw) ?? fallback;
}

/** Reads the document's active light/dark theme class. */
export function currentTheme(): MapTheme {
  if (typeof document === 'undefined') return 'light';
  return document.documentElement.classList.contains('dark') ? 'dark' : 'light';
}

/**
 * Builds the WebGL basemap paint palette directly from `fvoci`'s active CSS theme tokens.
 */
export function resolveMapPalette(theme: MapTheme): MapPalette {
  const styles =
    typeof document !== 'undefined' && typeof getComputedStyle === 'function'
      ? getComputedStyle(document.documentElement)
      : undefined;

  const bg = readToken(styles, '--background', theme);
  const fg = readToken(styles, '--foreground', theme);
  const muted = readToken(styles, '--muted', theme);
  const mutedFg = readToken(styles, '--muted-foreground', theme);
  const border = readToken(styles, '--border', theme);
  const primary = readToken(styles, '--primary', theme);
  const blue = readToken(styles, '--option-blue', theme);
  const green = readToken(styles, '--option-green', theme);

  const isDark = theme === 'dark';
  return {
    background: toHex(bg),
    water: toHex(blend(bg, blue, isDark ? 0.36 : 0.24)),
    earth: toHex(blend(bg, muted, isDark ? 0.45 : 0.55)),
    park: toHex(blend(bg, green, isDark ? 0.28 : 0.22)),
    building: toHex(blend(muted, border, 0.45)),
    roadMajor: toHex(blend(bg, fg, isDark ? 0.32 : 0.22)),
    roadMinor: toHex(blend(bg, border, 0.75)),
    boundary: toHex(blend(border, mutedFg, 0.5)),
    labelText: toHex(fg),
    labelHalo: toHex(bg),
    routeLine: toHex(primary),
    routeCasing: toHex(bg),
  };
}

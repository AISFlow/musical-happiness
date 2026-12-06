export { default as VectorMap } from './VectorMap.svelte';
export { buildBasemapUrls, buildVectorMapStyle, normalizeSameOriginBasePath } from './map-style.ts';
export type {
  MapPalette,
  MapShareAuth,
  MapTheme,
  VectorBasemapConfig,
  VectorMapPin,
  VectorMapRoute,
  VectorPinKind,
} from './types.ts';

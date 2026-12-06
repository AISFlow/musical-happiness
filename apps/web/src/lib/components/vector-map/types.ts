/**
 * Pure data shapes shared across the lazy self-hosted vector map component,
 * runtime style builder, and engine lifecycle controller.
 */

export interface MapShareAuth {
  containerId: string;
  readToken: string;
}

/** Runtime basemap routing metadata derived from server `ClientConfig`. */
export interface VectorBasemapConfig {
  /** Normalized same-origin prefix (e.g. `"/api/geo"`, `"/tiles"`), or `""` when disabled. */
  basePath: string;
  /** Whether a self-hosted basemap is configured and ready to stream. */
  available: boolean;
  /** Optional public-link credentials appended to same-origin basemap requests. */
  shareAuth?: MapShareAuth | undefined;
}

export type VectorPinKind = 'stop' | 'lodging' | 'planb' | 'card';

export interface VectorMapPin {
  id: string;
  lat: number;
  lng: number;
  label: string;
  badge?: string | undefined;
  kind: VectorPinKind;
  selected?: boolean | undefined;
}

export interface VectorMapRoute {
  id: string;
  points: readonly { lat: number; lng: number }[];
  dashed?: boolean | undefined;
  label?: string | undefined;
}

export type MapTheme = 'light' | 'dark';

export interface MapPalette {
  background: string;
  water: string;
  earth: string;
  park: string;
  building: string;
  roadMajor: string;
  roadMinor: string;
  boundary: string;
  labelText: string;
  labelHalo: string;
  routeLine: string;
  routeCasing: string;
}

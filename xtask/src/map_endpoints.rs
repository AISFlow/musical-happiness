//! `cargo xtask check`, in the step "layers": zero external vector-map endpoints or
//! build-time `PUBLIC_MAP_*` / `PUBLIC_TILE_*` URLs in production web sources.
//!
//! Strict PIPA compliance requires every map tile, `PMTiles` archive, PBF glyph, and sprite
//! request to stay on the app's own origin (`${origin}${mapBasePath}/...`) or an explicit
//! operator-controlled first-party HTTPS basemap origin driven by runtime
//! `FVOCI_MAP_BASE_PATH`. No production file under `apps/web/src/` may embed hardcoded
//! third-party tile/glyph/style hostnames or bake `PUBLIC_MAP_*` / `PUBLIC_TILE_*`
//! hostnames at build time.

use anyhow::Result;

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::web_sources::WebSource;

pub(crate) const GUARD: Guard = Guard {
    name: "self-hosted map endpoints",
    switch: Switch::On,
    fix: "construct vector-map tile, glyph, and sprite URLs at runtime from \
          ClientConfig.mapBasePath (FVOCI_MAP_BASE_PATH: same-origin prefix or explicit \
          operator-controlled first-party HTTPS origin), never from hardcoded third-party \
          map hosts or build-time PUBLIC_MAP_*/PUBLIC_TILE_* variables",
};

/// External map tile, glyph, style, and basemap hosts forbidden in production web code.
const FORBIDDEN_HOSTS: &[&str] = &[
    "protomaps.github.io",
    "api.protomaps.com",
    "tile.openstreetmap.org",
    "api.mapbox.com",
    "demotiles.maplibre.org",
    "api.maptiler.com",
    "basemaps.cartocdn.com",
    "tiles.stadiamaps.com",
    "tiles.openfreemap.org",
];

/// Build-time environment variable prefixes forbidden for map URLs.
const FORBIDDEN_ENV_PREFIXES: &[&str] = &["PUBLIC_MAP_", "PUBLIC_TILE_"];

/// Finds forbidden external map hosts or build-time map env vars in production web sources.
///
/// # Errors
///
/// Fails if production web sources cannot be listed or read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let sources = workspace.web()?;
    Ok((format!("{} web sources", sources.len()), find(sources)))
}

/// Scans `sources` for hardcoded external map endpoints or build-time `PUBLIC_MAP_*`/`PUBLIC_TILE_*`.
pub(crate) fn find(sources: &[WebSource]) -> Vec<Place> {
    let mut places = Vec::new();
    for source in sources {
        for (index, line) in source.text.lines().enumerate() {
            let line_no = index + 1;
            let lower = line.to_ascii_lowercase();
            for host in FORBIDDEN_HOSTS {
                if lower.contains(host) {
                    places.push(Place::new(
                        &source.file,
                        line_no,
                        format!(
                            "external map endpoint `{host}` is forbidden in production web code"
                        ),
                    ));
                }
            }
            for prefix in FORBIDDEN_ENV_PREFIXES {
                if line.contains(prefix) {
                    places.push(Place::new(
                        &source.file,
                        line_no,
                        format!(
                            "build-time `{prefix}*` map URL is forbidden; use runtime mapBasePath"
                        ),
                    ));
                }
            }
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(text: &str) -> WebSource {
        WebSource {
            file: "apps/web/src/lib/components/vector-map/map-style.ts".to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn allows_same_origin_runtime_basemap_and_attribution_links() {
        let clean = src(r#"
const tiles = `pmtiles://${origin}${mapBasePath}/planet.pmtiles`;
const glyphs = `${origin}${mapBasePath}/fonts/{fontstack}/{range}.pbf`;
const attribution = '<a href="https://protomaps.com">Protomaps</a> © <a href="https://www.openstreetmap.org/copyright">OpenStreetMap contributors</a>';
"#);
        assert_eq!(find(&[clean]), Vec::<Place>::new());
    }

    #[test]
    fn rejects_external_tile_hosts_and_build_time_public_map_env() {
        let bad = src(r"
const glyphs = 'https://protomaps.github.io/basemaps-assets/fonts/{fontstack}/{range}.pbf';
const tiles = 'https://tile.openstreetmap.org/{z}/{x}/{y}.png';
const base = import.meta.env.PUBLIC_MAP_BASE_URL;
const cdn = import.meta.env.PUBLIC_TILE_HOST;
");
        let found = find(&[bad]);
        assert_eq!(found.len(), 4, "expected 4 violations: {found:?}");
    }
}

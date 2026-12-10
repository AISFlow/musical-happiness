//! Saved places brought into a catalog at once (Google Takeout's saved places and saved
//! lists), as the store takes them: entries checked as one recorded by hand is, the
//! catalog they go to, and what tells one place from another so that a place imported
//! twice is kept once.

use super::{Catalog, CatalogEntryDraft, NewCatalog};

/// The most places one import keeps; what a file has past them is counted, not kept.
pub const IMPORT_MAX_PLACES: usize = 5_000;

/// How finely two places are told apart: by the cell of 1e-5 degrees (about a meter)
/// their coordinates round to, so the same pin saved in two lists is one place; two
/// pins a centimeter apart on either side of a cell's edge are two.
const PLACE_GRID: f64 = 100_000.0;

/// The catalog an import of places goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacesTarget {
    /// A catalog of the workspace, by its identifier.
    Catalog(String),
    /// The workspace's catalog of this title if it has one, else a new one as named.
    Named(NewCatalog),
}

/// What an import of places did: the catalog, whether it is new, and the entries kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacesKept {
    /// The catalog, with its counts after the import.
    pub catalog: Catalog,
    /// Whether the import made it.
    pub created: bool,
    /// Entries kept anew.
    pub added: u32,
    /// Of those kept anew, how many have a spot on the map.
    pub placed: u32,
    /// Places the catalog had already (the same title at the same spot), left as they are.
    pub existing: u32,
    /// Places left out because the catalog, or the workspace, had no room for them.
    pub over_limit: u32,
}

/// What tells one place of a catalog from another: its title, and its spot rounded to
/// about a meter; a place off the map, its title and its map link.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlaceKey {
    title: String,
    at: Option<(u64, u64)>,
    maps_url: String,
}

impl PlaceKey {
    /// The key of a place of `title` at `(lat, lng)` (in degrees), or off the map with
    /// the link `maps_url`.
    #[must_use]
    pub fn new(title: &str, at: Option<(f64, f64)>, maps_url: &str) -> Self {
        // The cell's whole number as its bits: `+ 0.0` makes a rounded -0 the 0 it is.
        let grid = |degrees: f64| ((degrees * PLACE_GRID).round() + 0.0).to_bits();
        Self {
            title: title.trim().to_lowercase(),
            at: at.map(|(lat, lng)| (grid(lat), grid(lng))),
            maps_url: if at.is_some() {
                String::new()
            } else {
                maps_url.trim().to_owned()
            },
        }
    }

    /// The key of an entry about to be recorded.
    #[must_use]
    pub fn of_draft(draft: &CatalogEntryDraft) -> Self {
        Self::new(
            &draft.title,
            draft.location.map(|at| (at.lat, at.lng)),
            &draft.maps_url,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::PlaceKey;

    #[test]
    fn a_pin_saved_twice_is_one_place_and_another_title_is_another() {
        let seoul = PlaceKey::new("Cafe Onion", Some((37.544_581, 127.055_961)), "");
        let again = PlaceKey::new(" cafe onion ", Some((37.544_582_4, 127.055_960_6)), "x");
        assert_eq!(seoul, again, "within a meter, case and spaces aside");
        let moved = PlaceKey::new("Cafe Onion", Some((37.544_7, 127.055_961)), "");
        assert_ne!(seoul, moved, "about 13 meters away is another place");
        let south = PlaceKey::new("Equator", Some((-0.000_001, 9.0)), "");
        let north = PlaceKey::new("Equator", Some((0.000_001, 9.0)), "");
        assert_eq!(south, north, "either side of the equator within a meter");
        let other = PlaceKey::new("Cafe Layered", Some((37.544_581, 127.055_961)), "");
        assert_ne!(
            seoul, other,
            "another title at the same spot is another place"
        );
    }

    #[test]
    fn a_place_off_the_map_is_told_by_its_link() {
        let one = PlaceKey::new("Onion", None, "https://maps.google.com/?cid=1");
        let two = PlaceKey::new("Onion", None, "https://maps.google.com/?cid=2");
        assert_ne!(one, two);
        assert_eq!(
            one,
            PlaceKey::new("onion", None, "https://maps.google.com/?cid=1")
        );
    }
}

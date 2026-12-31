//! `Saved Places.json` as Takeout writes it: a `GeoJSON` `FeatureCollection`, in the
//! names Takeout gives a place now and gave it before.
//!
//! Each feature is parsed on its own, so one that is not a place is skipped and counted,
//! and the rest are read. Decoding is typed throughout, and what a place takes is all
//! that is held: the first [`IMPORT_MAX_PLACES`] features (the rest are counted, not
//! held), the first two numbers of a position, and degrees that are a number or a text.

use std::fmt;
use std::marker::PhantomData;

use fvoci_model::catalog::IMPORT_MAX_PLACES;
use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, SeqAccess, Visitor};
use serde_json::value::RawValue;

use super::super::ColdStartWarningCode;
use super::{MOST_NESTING, NotPlaces, Place, Places, keep, nests_within};

#[derive(Deserialize)]
struct Collection<'a> {
    /// Read to refuse any other object: a `Feature`, or one of no `type`.
    #[serde(rename = "type")]
    _type: CollectionType,
    #[serde(borrow)]
    features: Features<'a>,
}

/// The one `type` of a collection of features.
#[derive(Deserialize)]
enum CollectionType {
    #[serde(rename = "FeatureCollection")]
    Features,
}

/// A borrowed unparsed JSON slice held while streaming `GeoJSON` features.
#[derive(Deserialize)]
#[serde(transparent)]
struct RawJsonSlice<'a>(#[serde(borrow)] &'a RawValue);

/// The features of a collection: the first [`IMPORT_MAX_PLACES`], each as written, and
/// how many more there are, passed over.
struct Features<'a> {
    kept: Vec<RawJsonSlice<'a>>,
    past: u32,
}

impl<'de: 'a, 'a> Deserialize<'de> for Features<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Each<'a>(PhantomData<&'a ()>);
        impl<'de: 'a, 'a> Visitor<'de> for Each<'a> {
            type Value = Features<'a>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of features")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut kept = Vec::new();
                while kept.len() < IMPORT_MAX_PLACES {
                    match seq.next_element::<RawJsonSlice<'a>>()? {
                        Some(raw) => kept.push(raw),
                        None => return Ok(Features { kept, past: 0 }),
                    }
                }
                let mut past = 0_u32;
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    past = past.saturating_add(1);
                }
                Ok(Features { kept, past })
            }
        }
        deserializer.deserialize_seq(Each(PhantomData))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Feature<'a> {
    #[serde(borrow)]
    geometry: Option<Geometry<'a>>,
    properties: Option<Properties>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Geometry<'a> {
    #[serde(borrow)]
    coordinates: Option<RawJsonSlice<'a>>,
}

/// A position as `GeoJSON` writes it, `[lng, lat, …]`: its first two numbers, the rest
/// passed over.
struct Position {
    lng: f64,
    lat: f64,
}

impl<'de> Deserialize<'de> for Position {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Numbers;
        impl<'de> Visitor<'de> for Numbers {
            type Value = Position;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("[longitude, latitude]")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Position, A::Error> {
                let lng = seq.next_element()?;
                let lat = seq.next_element()?;
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                match (lng, lat) {
                    (Some(lng), Some(lat)) => Ok(Position { lng, lat }),
                    _ => Err(de::Error::invalid_length(lng.map_or(0, |_| 1), &self)),
                }
            }
        }
        deserializer.deserialize_seq(Numbers)
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Properties {
    #[serde(rename = "Title")]
    title: Option<String>,
    #[serde(rename = "Google Maps URL")]
    old_url: Option<String>,
    google_maps_url: Option<String>,
    #[serde(rename = "Location")]
    old_location: Option<OldLocation>,
    location: Option<Location>,
    #[serde(rename = "Comment", alias = "comment")]
    comment: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Location {
    name: Option<String>,
    address: Option<String>,
    country_code: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OldLocation {
    #[serde(rename = "Business Name")]
    name: Option<String>,
    #[serde(rename = "Address")]
    address: Option<String>,
    #[serde(rename = "Country Code")]
    country_code: Option<String>,
    #[serde(rename = "Geo Coordinates")]
    coordinates: Option<OldCoordinates>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OldCoordinates {
    #[serde(rename = "Latitude")]
    lat: Option<Degrees>,
    #[serde(rename = "Longitude")]
    lng: Option<Degrees>,
}

/// Degrees written as a number, or as text: `None` for a text that is no number.
/// Anything else is refused as it is met, never held to be tried again.
struct Degrees(Option<f64>);

impl<'de> Deserialize<'de> for Degrees {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NumberOrText;
        impl Visitor<'_> for NumberOrText {
            type Value = Degrees;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("degrees, as a number or as text")
            }

            fn visit_f64<E: de::Error>(self, number: f64) -> Result<Degrees, E> {
                Ok(Degrees(Some(number)))
            }

            // Whole degrees are within ±180: a number past `i32` is no spot.
            fn visit_i64<E: de::Error>(self, number: i64) -> Result<Degrees, E> {
                Ok(Degrees(i32::try_from(number).ok().map(f64::from)))
            }

            fn visit_u64<E: de::Error>(self, number: u64) -> Result<Degrees, E> {
                Ok(Degrees(u32::try_from(number).ok().map(f64::from)))
            }

            fn visit_str<E: de::Error>(self, text: &str) -> Result<Degrees, E> {
                Ok(Degrees(text.trim().parse().ok()))
            }
        }
        deserializer.deserialize_any(NumberOrText)
    }
}

/// The places of the `GeoJSON` file `bytes`.
///
/// # Errors
///
/// Returns why the file is no collection of features, or that it nests too deep.
pub(super) fn read(bytes: &[u8]) -> Result<Places, NotPlaces> {
    if !nests_within(bytes, MOST_NESTING) {
        return Err(NotPlaces::TooDeep);
    }
    let collection: Collection<'_> =
        serde_json::from_slice(bytes).map_err(|_| NotPlaces::NotCollection)?;
    let mut read = Places::default();
    let Features { kept, past } = collection.features;
    if past > 0 {
        read.report.skipped = read.report.skipped.saturating_add(past);
        read.report.notice(ColdStartWarningCode::LeftOut);
    }
    for raw in kept {
        match serde_json::from_str::<Feature<'_>>(raw.0.get()) {
            Ok(feature) => keep(&place_of(feature), &mut read),
            Err(_) => read.report.skip(ColdStartWarningCode::RefusedEntry, ""),
        }
    }
    Ok(read)
}

/// The place a feature says.
fn place_of(feature: Feature<'_>) -> Place {
    let properties = feature.properties.unwrap_or_default();
    let new = properties.location.unwrap_or_default();
    let old = properties.old_location.unwrap_or_default();
    let point = feature
        .geometry
        .and_then(|geometry| geometry.coordinates)
        .and_then(|raw| serde_json::from_str::<Position>(raw.0.get()).ok())
        .map(|Position { lng, lat }| (lat, lng));
    let old_point = old
        .coordinates
        .and_then(|at| Some((at.lat?.0?, at.lng?.0?)));
    let at = point
        .filter(|at| on_the_map(*at))
        .or(old_point.filter(|at| on_the_map(*at)));
    // (0, 0) is how Takeout says it knows no spot; any other spot off the map is an error.
    let off_the_map = at.is_none()
        && [point, old_point]
            .into_iter()
            .flatten()
            .any(|spot| spot != (0.0, 0.0));
    Place {
        title: properties.title.unwrap_or_default(),
        name: new.name.or(old.name).unwrap_or_default(),
        address: new.address.or(old.address).unwrap_or_default(),
        country: new.country_code.or(old.country_code).unwrap_or_default(),
        url: properties
            .google_maps_url
            .or(properties.old_url)
            .unwrap_or_default(),
        comment: properties.comment.unwrap_or_default(),
        at,
        off_the_map,
        ..Place::default()
    }
}

/// Whether `(lat, lng)` is a spot on the map: within bounds, and not `(0, 0)`, which
/// Takeout writes for a place it knows no spot of.
fn on_the_map((lat, lng): (f64, f64)) -> bool {
    lat.is_finite()
        && lng.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lng)
        && (lat, lng) != (0.0, 0.0)
}

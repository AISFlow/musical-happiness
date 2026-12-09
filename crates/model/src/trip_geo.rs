//! Offline geography of a trip: the parser of map links and coordinates, the
//! great-circle distance, the offline estimate of a leg, and the decoder of encoded
//! polylines.

mod parser;

pub use parser::parse_location_text;

use crate::geo::{GeoPoint, TripComputeRouteResponse, TripRouteSource};
use crate::trip::TripTransitMode;

/// Earth mean radius in kilometers (WGS84 / IUGG).
const EARTH_RADIUS_KM: f64 = 6371.0088;

/// Converts `"HH:MM"` (`00:00..=23:59`) into minutes since midnight (`0..1440`).
#[must_use]
pub fn parse_hhmm(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return None;
    }
    let hour: i32 = text[0..2].parse().ok()?;
    let min: i32 = text[3..5].parse().ok()?;
    if (0..24).contains(&hour) && (0..60).contains(&min) {
        Some(hour * 60 + min)
    } else {
        None
    }
}

/// Formats minutes since midnight (`0..1440`) as `"HH:MM"`.
#[must_use]
pub fn format_hhmm(minutes: i32) -> Option<String> {
    if !(0..1440).contains(&minutes) {
        return None;
    }
    Some(format!("{:02}:{:02}", minutes / 60, minutes % 60))
}

/// Great-circle Haversine distance between two WGS84 coordinates in kilometers.
#[must_use]
pub(crate) fn haversine_km(origin: GeoPoint, destination: GeoPoint) -> f64 {
    let d_lat = (destination.lat - origin.lat).to_radians();
    let d_lng = (destination.lng - origin.lng).to_radians();
    let lat1 = origin.lat.to_radians();
    let lat2 = destination.lat.to_radians();
    let sin_lat = (d_lat * 0.5).sin();
    let sin_lng = (d_lng * 0.5).sin();
    let a = sin_lat * sin_lat + lat1.cos() * lat2.cos() * sin_lng * sin_lng;
    let c = 2.0 * a.clamp(0.0, 1.0).sqrt().asin();
    EARTH_RADIUS_KM * c
}

/// Estimates transit time and road distance offline using Haversine distance and mode-specific
/// road detour factors (`1.28×` drive, `1.20×` walk, `1.25×` transit, `1.0×` flight, `1.15×` ferry).
#[must_use]
pub fn estimate_route_haversine(
    origin: GeoPoint,
    destination: GeoPoint,
    mode: TripTransitMode,
) -> TripComputeRouteResponse {
    if mode == TripTransitMode::None {
        return TripComputeRouteResponse {
            source: TripRouteSource::HaversineEstimate,
            transit_minutes: 0,
            distance_km: 0.0,
            route_polyline: None,
        };
    }
    let straight_km = haversine_km(origin, destination);
    let (road_factor, speed_kmh, fixed_buffer_min) = match mode {
        TripTransitMode::Drive => {
            let speed = if straight_km > 80.0 { 85.0 } else { 60.0 };
            (1.28, speed, 0.0)
        }
        TripTransitMode::Walk => (1.20, 4.8, 0.0),
        TripTransitMode::Transit => (1.25, 32.0, 8.0),
        TripTransitMode::Flight => (1.00, 750.0, 45.0),
        TripTransitMode::Ferry => (1.15, 30.0, 15.0),
        TripTransitMode::None => (0.0, 1.0, 0.0),
    };
    let distance_km = round1(straight_km * road_factor);
    let raw_minutes = if distance_km <= 0.0 {
        0.0
    } else {
        (distance_km / speed_kmh) * 60.0 + fixed_buffer_min
    };
    let transit_minutes = rounded_non_negative_i32(raw_minutes);
    TripComputeRouteResponse {
        source: TripRouteSource::HaversineEstimate,
        transit_minutes,
        distance_km,
        route_polyline: None,
    }
}

/// Decodes a Google Encoded Polyline string into WGS84 `(lat, lng)` points.
///
/// Invalid or truncated byte sequences stop decoding gracefully and return whatever
/// valid coordinates were decoded so far.
#[must_use]
pub fn decode_polyline(encoded: &str) -> Vec<(f64, f64)> {
    let bytes = encoded.as_bytes();
    let mut index = 0_usize;
    let mut lat: i64 = 0;
    let mut lng: i64 = 0;
    let mut points = Vec::new();
    while index < bytes.len() {
        let Some(d_lat) = decode_polyline_delta(bytes, &mut index) else {
            break;
        };
        let Some(d_lng) = decode_polyline_delta(bytes, &mut index) else {
            break;
        };
        lat = lat.saturating_add(d_lat);
        lng = lng.saturating_add(d_lng);
        let lat_deg = i64_to_f64_scaled_e5(lat);
        let lng_deg = i64_to_f64_scaled_e5(lng);
        if (-90.0..=90.0).contains(&lat_deg) && (-180.0..=180.0).contains(&lng_deg) {
            points.push((lat_deg, lng_deg));
        }
    }
    points
}

fn decode_polyline_delta(bytes: &[u8], index: &mut usize) -> Option<i64> {
    let mut result: u64 = 0;
    let mut shift: u32 = 0;
    loop {
        let b = u64::from(*bytes.get(*index)?).checked_sub(63)?;
        *index += 1;
        result |= (b & 0x1f).checked_shl(shift)?;
        shift = shift.checked_add(5)?;
        if b < 0x20 {
            break;
        }
        if shift > 60 {
            return None;
        }
    }
    let shifted = i64::try_from(result >> 1).ok()?;
    Some(if (result & 1) != 0 { !shifted } else { shifted })
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "WGS84 E5 integers fit well within f64 53-bit mantissa"
)]
fn i64_to_f64_scaled_e5(value: i64) -> f64 {
    (value as f64) / 1e5
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "value is clamped to 0..=1_000_000 before integer conversion"
)]
fn rounded_non_negative_i32(value: f64) -> i32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    value.round().clamp(0.0, 1_000_000.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::TripLocationSource;

    #[test]
    fn parses_google_apple_decimal_and_dms_locations() {
        let g = parse_location_text(
            "https://www.google.com/maps/place/Grand+Canyon+South+Rim/@36.1069,-112.1129,14z",
        )
        .expect("google maps place url");
        assert_eq!(g.source, TripLocationSource::GoogleMapsUrl, "source");
        assert!((g.lat - 36.1069).abs() < 1e-6, "lat");
        assert!((g.lng - (-112.1129)).abs() < 1e-6, "lng");
        assert_eq!(g.label.as_deref(), Some("Grand Canyon South Rim"), "label");

        let g_data = parse_location_text(
            "https://www.google.com/maps/place/Shibuya/@35.65,139.70,15z/data=!3m1!4b1!3d35.6595!4d139.7004",
        )
        .expect("google maps !3d!4d");
        assert!((g_data.lat - 35.6595).abs() < 1e-6, "prefers exact !3d lat");
        assert!(
            (g_data.lng - 139.7004).abs() < 1e-6,
            "prefers exact !4d lng"
        );

        let a =
            parse_location_text("https://maps.apple.com/?ll=37.5665,126.9780&q=Seoul+City+Hall")
                .expect("apple maps url");
        assert_eq!(a.source, TripLocationSource::AppleMapsUrl, "apple source");
        assert!((a.lat - 37.5665).abs() < 1e-6, "apple lat");
        assert_eq!(a.label.as_deref(), Some("Seoul City Hall"), "apple label");
        let flag_first = parse_location_text("https://maps.apple.com/?dirflg&ll=37.5665,126.9780")
            .expect("a key without a value does not end the query");
        assert!(
            (flag_first.lat - 37.5665).abs() < 1e-6,
            "ll after a bare key"
        );

        let dec = parse_location_text("36.1069, -112.1129").expect("decimal coords");
        assert_eq!(dec.source, TripLocationSource::DecimalCoords, "decimal");

        let dms = parse_location_text("36°06'24.8\"N 112°06'46.4\"W").expect("dms coords");
        assert_eq!(dms.source, TripLocationSource::DmsCoords, "dms");
        assert!((dms.lat - 36.106_888).abs() < 1e-4, "dms lat {}", dms.lat);
        assert!(
            (dms.lng - (-112.112_888)).abs() < 1e-4,
            "dms lng {}",
            dms.lng
        );
    }

    #[test]
    fn haversine_route_fallback_uses_mode_road_factors() {
        let la = GeoPoint {
            lat: 34.0522,
            lng: -118.2437,
        };
        let lv = GeoPoint {
            lat: 36.1699,
            lng: -115.1398,
        };
        let straight = haversine_km(la, lv);
        let drive = estimate_route_haversine(la, lv, TripTransitMode::Drive);
        assert_eq!(drive.source, TripRouteSource::HaversineEstimate, "source");
        assert!(
            (drive.distance_km - round1(straight * 1.28)).abs() < 0.2,
            "drive road factor 1.28x"
        );
        let walk = estimate_route_haversine(la, lv, TripTransitMode::Walk);
        assert!(
            (walk.distance_km - round1(straight * 1.20)).abs() < 0.2,
            "walk factor 1.20x"
        );
        assert!(walk.transit_minutes > drive.transit_minutes, "walk slower");
    }

    #[test]
    fn decodes_google_encoded_polyline() {
        // Canonical Google documentation test vector: (38.5, -120.2), (40.7, -120.95), (43.252, -126.453)
        let pts = decode_polyline("_p~iF~ps|U_ulLnnqC_mqNvxq`@");
        assert_eq!(pts.len(), 3, "three decoded vertices");
        assert!((pts[0].0 - 38.5).abs() < 1e-4, "p0 lat");
        assert!((pts[0].1 - (-120.2)).abs() < 1e-4, "p0 lng");
        assert!((pts[2].0 - 43.252).abs() < 1e-4, "p2 lat");
        assert!((pts[2].1 - (-126.453)).abs() < 1e-4, "p2 lng");
    }
}

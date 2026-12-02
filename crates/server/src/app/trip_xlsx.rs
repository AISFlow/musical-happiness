//! Pure Rust bounded `.xlsx` workbook importer for `ContainerKind::Trip`.
//!
//! Maps parsed OOXML sheets (via [`ooxml`]) across Korean and English headers into a
//! [`TripImportBundle`] and persists all 4 tabs atomically inside a single database transaction.

mod ooxml;

use std::collections::{BTreeMap, HashMap};

use fvoci_model::{
    TripBooking, TripBookingKind, TripContact, TripExpense, TripExpenseCategory,
    TripExpenseSplitMode, TripImportResult, TripPackingItem, TripPackingScope, TripSettings,
    TripStop, TripTask, TripTransitMode, TripTraveler, TripWishlistCategory, TripWishlistItem,
    currency_minor_exponent, new_id, parse_location_text,
};
use fvoci_store::{ExternalGeoDefault, TripImportBundle};

use self::ooxml::{ParsedSheet, XlsxCell, parse_cell_date, parse_cell_time, read_workbook_sheets};
use super::App;
use crate::error::AppError;

/// Maximum compressed `.xlsx` request payload size (32 MiB).
pub const MAX_XLSX_UPLOAD_BYTES: usize = 32 * 1024 * 1024;

struct ParsedWorkbook {
    bundle: TripImportBundle,
    warnings: Vec<String>,
}

impl App {
    /// Parses a bounded `.xlsx` workbook and atomically creates a `ContainerKind::Trip`
    /// container populated across all 4 tabs inside `workspace_id`.
    ///
    /// # Errors
    ///
    /// Returns 413 if `bytes` exceeds [`MAX_XLSX_UPLOAD_BYTES`], 422 if the `.xlsx` file is
    /// corrupt, empty, missing a workbook, or exceeds ZIP-bomb decompression bounds, or store
    /// errors.
    pub async fn import_trip_xlsx(
        &self,
        workspace_id: &str,
        user_id: &str,
        bytes: Vec<u8>,
        fallback_title: String,
    ) -> Result<TripImportResult, AppError> {
        if bytes.len() > MAX_XLSX_UPLOAD_BYTES {
            return Err(AppError::payload_too_large(
                u64::try_from(MAX_XLSX_UPLOAD_BYTES).unwrap_or(u64::MAX),
            ));
        }
        let external_geo = if self.store().is_own_space().await? {
            ExternalGeoDefault::Blocked
        } else {
            ExternalGeoDefault::Allowed
        };
        let parsed = tokio::task::spawn_blocking(move || {
            parse_xlsx_to_bundle(&bytes, &fallback_title, external_geo)
        })
        .await
        .map_err(|err| AppError::internal(format_args!("xlsx parser task panicked: {err}")))??;

        let (container, counts) = self
            .store()
            .import_trip_bundle(workspace_id, user_id, &parsed.bundle)
            .await?;
        self.add_containers_to_default_category(
            user_id,
            workspace_id,
            std::slice::from_ref(&container.id),
        )
        .await?;
        let app = self.clone();
        let created = container.clone();
        self.spawn_background(async move {
            app.ws()
                .broadcast_container_change(&created.workspace_id, &created)
                .await;
        });
        Ok(TripImportResult {
            container,
            counts,
            warnings: parsed.warnings,
        })
    }
}

fn parse_xlsx_to_bundle(
    bytes: &[u8],
    fallback_title: &str,
    external_geo: ExternalGeoDefault,
) -> Result<ParsedWorkbook, AppError> {
    let sheets = read_workbook_sheets(bytes)?;
    Ok(map_sheets_to_bundle(&sheets, fallback_title, external_geo))
}

fn map_sheets_to_bundle(
    sheets: &[ParsedSheet],
    fallback_title: &str,
    external_geo: ExternalGeoDefault,
) -> ParsedWorkbook {
    let mut bundle = TripImportBundle {
        title: if fallback_title.trim().is_empty() {
            "Imported Trip".to_owned()
        } else {
            fallback_title.trim().to_owned()
        },
        settings: TripSettings {
            home_currency: "KRW".to_owned(),
            default_trip_currency: "USD".to_owned(),
            allow_external_geo: matches!(external_geo, ExternalGeoDefault::Allowed),
            ..TripSettings::default()
        },
        travelers: Vec::new(),
        stops: Vec::new(),
        wishlist: Vec::new(),
        bookings: Vec::new(),
        expenses: Vec::new(),
        tasks: Vec::new(),
        packing_items: Vec::new(),
        contacts: Vec::new(),
    };
    let mut warnings = Vec::new();
    let mut expense_sheets = Vec::new();

    for sheet in sheets {
        let key = sheet.name.trim().to_ascii_lowercase();
        if matches_any(
            &key,
            &["설정", "요약", "기본", "overview", "settings", "summary"],
        ) {
            import_settings_sheet(&sheet.rows, &mut bundle);
        } else if matches_any(&key, &["동행", "인원", "참가", "traveler", "people"]) {
            import_travelers_sheet(&sheet.rows, &mut bundle.travelers);
        } else if matches_any(&key, &["일정", "동선", "itinerary", "schedule", "stop"]) {
            import_stops_sheet(&sheet.rows, &mut bundle.stops);
        } else if matches_any(
            &key,
            &["후보", "플랜b", "plan b", "wishlist", "backup", "보관"],
        ) {
            import_wishlist_sheet(&sheet.rows, &mut bundle.wishlist);
        } else if matches_any(
            &key,
            &[
                "예약", "항공", "숙소", "렌터", "booking", "flight", "lodging",
            ],
        ) {
            import_bookings_sheet(&sheet.rows, &mut bundle.bookings);
        } else if matches_any(
            &key,
            &[
                "경비",
                "가계부",
                "지출",
                "정산",
                "expense",
                "budget",
                "cost",
            ],
        ) {
            expense_sheets.push(sheet);
        } else if matches_any(&key, &["할일", "준비", "task", "todo"]) {
            import_tasks_sheet(&sheet.rows, &mut bundle.tasks);
        } else if matches_any(&key, &["패킹", "짐", "준비물", "packing"]) {
            import_packing_sheet(&sheet.rows, &mut bundle.packing_items);
        } else if matches_any(&key, &["비상", "연락처", "contact", "emergency"]) {
            import_contacts_sheet(&sheet.rows, &mut bundle.contacts);
        } else {
            warnings.push(format!("skipped unrecognized sheet: {}", sheet.name));
        }
    }
    for sheet in expense_sheets {
        import_expenses_sheet(
            &sheet.rows,
            &bundle.travelers,
            &bundle.settings.default_trip_currency,
            &mut bundle.expenses,
        );
    }
    infer_trip_dates_from_stops(&mut bundle);
    ParsedWorkbook { bundle, warnings }
}

fn matches_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn header_map(row: &[XlsxCell]) -> HashMap<String, usize> {
    row.iter()
        .enumerate()
        .filter(|(_, c)| !c.text.is_empty())
        .map(|(i, c)| (c.text.trim().to_ascii_lowercase(), i))
        .collect()
}

fn find_col(headers: &HashMap<String, usize>, aliases: &[&str]) -> Option<usize> {
    for alias in aliases {
        if let Some(&idx) = headers.get(*alias) {
            return Some(idx);
        }
    }
    for (k, &idx) in headers {
        if aliases.iter().any(|a| k.contains(a)) {
            return Some(idx);
        }
    }
    None
}

fn cell_at(row: &[XlsxCell], idx: Option<usize>) -> Option<&XlsxCell> {
    idx.and_then(|i| row.get(i))
}

fn text_at(row: &[XlsxCell], idx: Option<usize>) -> String {
    cell_at(row, idx).map_or_default(|c| c.text.clone())
}

fn import_settings_sheet(rows: &[Vec<XlsxCell>], bundle: &mut TripImportBundle) {
    let mut rates: BTreeMap<String, f64> = BTreeMap::new();
    for row in rows {
        if row.len() < 2 {
            continue;
        }
        let key = row[0].text.trim().to_ascii_lowercase();
        let val = &row[1];
        if matches_any(&key, &["제목", "여행명", "title", "name"]) && !val.text.is_empty() {
            bundle.title.clone_from(&val.text);
        } else if matches_any(&key, &["시작", "출발", "start"]) {
            bundle.settings.start_date = parse_cell_date(val);
        } else if matches_any(&key, &["종료", "귀국", "end"]) {
            bundle.settings.end_date = parse_cell_date(val);
        } else if matches_any(
            &key,
            &["기준통화", "정산통화", "home_currency", "home currency"],
        ) && val.text.len() == 3
        {
            bundle.settings.home_currency = val.text.to_ascii_uppercase();
        } else if matches_any(
            &key,
            &["현지통화", "기본통화", "trip_currency", "default currency"],
        ) && val.text.len() == 3
        {
            bundle.settings.default_trip_currency = val.text.to_ascii_uppercase();
        } else if matches_any(&key, &["환율", "rate"]) {
            for pair in val.text.split([',', ';']) {
                if let Some((cur, num)) = pair.split_once(['=', ':'])
                    && let Ok(rate) = num.trim().parse::<f64>()
                    && cur.trim().len() == 3
                    && rate.is_finite()
                    && rate > 0.0
                {
                    rates.insert(cur.trim().to_ascii_uppercase(), rate);
                }
            }
        } else if matches_any(&key, &["원칙", "principle"]) && !val.text.is_empty() {
            bundle.settings.principles.push(val.text.clone());
        }
    }
    if !rates.is_empty() {
        bundle.settings.exchange_rates = rates;
    }
}

fn import_travelers_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripTraveler>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_name = find_col(&h, &["이름", "name", "동행", "traveler"]).or(Some(0));
    let c_role = find_col(&h, &["역할", "role"]);
    let c_from = find_col(&h, &["합류", "시작", "from", "active_from"]);
    let c_until = find_col(&h, &["귀국", "종료", "until", "active_until"]);
    for (i, row) in data.iter().enumerate() {
        let name = text_at(row, c_name);
        if name.is_empty() {
            continue;
        }
        out.push(TripTraveler {
            id: new_id(),
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            name,
            role: text_at(row, c_role),
            active_from: cell_at(row, c_from).and_then(parse_cell_date),
            active_until: cell_at(row, c_until).and_then(parse_cell_date),
            ..TripTraveler::default()
        });
    }
}

fn import_stops_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripStop>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_date = find_col(&h, &["날짜", "date", "day"]);
    let c_title = find_col(&h, &["일정", "제목", "장소명", "title", "stop", "place"]);
    let c_place = find_col(&h, &["장소", "place_name", "location"]);
    let c_arr = find_col(&h, &["도착", "시작", "arrive", "start"]);
    let c_dep = find_col(&h, &["출발", "종료", "depart", "end"]);
    let c_mode = find_col(&h, &["이동수단", "교통", "mode", "transit_mode"]);
    let c_tmin = find_col(&h, &["이동시간", "운전", "transit_minutes", "drive_min"]);
    let c_dist = find_col(&h, &["거리", "km", "distance"]);
    let c_map = find_col(&h, &["지도", "링크", "maps", "url", "좌표"]);
    let c_tips = find_col(&h, &["메모", "팁", "비고", "notes", "tips"]);
    let mut last_date = "2026-01-01".to_owned();

    for (i, row) in data.iter().enumerate() {
        if let Some(d) = cell_at(row, c_date).and_then(parse_cell_date) {
            last_date = d;
        }
        let title = text_at(row, c_title);
        if title.is_empty() {
            continue;
        }
        let maps_url = extract_row_maps_url(row, c_map, c_title, c_place);
        let parsed_geo = parse_location_text(&maps_url);
        let transit_mode = parse_transit_mode(&text_at(row, c_mode));
        let transit_minutes = text_at(row, c_tmin).parse::<i32>().ok().filter(|&m| m >= 0);
        let distance_km = text_at(row, c_dist)
            .replace("km", "")
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|d| d.is_finite() && *d >= 0.0);
        out.push(TripStop {
            id: new_id(),
            day_date: last_date.clone(),
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            title,
            place_name: text_at(row, c_place),
            maps_url,
            arrive_time: cell_at(row, c_arr).and_then(parse_cell_time),
            depart_time: cell_at(row, c_dep).and_then(parse_cell_time),
            transit_mode,
            transit_minutes,
            distance_km,
            lat: parsed_geo.as_ref().map(|g| g.lat),
            lng: parsed_geo.as_ref().map(|g| g.lng),
            tips_note: text_at(row, c_tips),
            ..TripStop::default()
        });
    }
}

fn extract_row_maps_url(
    row: &[XlsxCell],
    c_map: Option<usize>,
    c_title: Option<usize>,
    c_place: Option<usize>,
) -> String {
    for col in [c_map, c_place, c_title] {
        if let Some(cell) = cell_at(row, col) {
            if let Some(link) = &cell.hyperlink {
                return link.clone();
            }
            if cell.text.starts_with("http://") || cell.text.starts_with("https://") {
                return cell.text.clone();
            }
        }
    }
    row.iter()
        .find_map(|c| c.hyperlink.clone())
        .unwrap_or_default()
}

fn parse_transit_mode(raw: &str) -> TripTransitMode {
    let s = raw.trim().to_ascii_lowercase();
    if matches_any(&s, &["운전", "차", "렌트", "drive", "car"]) {
        TripTransitMode::Drive
    } else if matches_any(&s, &["도보", "걷", "walk"]) {
        TripTransitMode::Walk
    } else if matches_any(
        &s,
        &["대중", "지하철", "버스", "기차", "transit", "train", "bus"],
    ) {
        TripTransitMode::Transit
    } else if matches_any(&s, &["항공", "비행", "flight", "air"]) {
        TripTransitMode::Flight
    } else if matches_any(&s, &["페리", "배", "ferry", "boat"]) {
        TripTransitMode::Ferry
    } else {
        TripTransitMode::None
    }
}

fn import_wishlist_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripWishlistItem>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_title = find_col(&h, &["제목", "장소", "이름", "title", "name"]).or(Some(0));
    let c_cat = find_col(&h, &["분류", "종류", "category"]);
    let c_region = find_col(&h, &["지역", "region", "area"]);
    let c_map = find_col(&h, &["지도", "링크", "maps", "url"]);
    let c_notes = find_col(&h, &["메모", "비고", "notes"]);
    for (i, row) in data.iter().enumerate() {
        let title = text_at(row, c_title);
        if title.is_empty() {
            continue;
        }
        let maps_url = extract_row_maps_url(row, c_map, c_title, None);
        let parsed = parse_location_text(&maps_url);
        let cat_raw = text_at(row, c_cat).to_ascii_lowercase();
        let category = if matches_any(&cat_raw, &["식당", "맛집", "restaurant", "food"]) {
            TripWishlistCategory::Restaurant
        } else if matches_any(&cat_raw, &["카페", "cafe", "coffee"]) {
            TripWishlistCategory::Cafe
        } else if matches_any(&cat_raw, &["실내", "우천", "backup", "indoor"]) {
            TripWishlistCategory::IndoorBackup
        } else if matches_any(&cat_raw, &["명소", "관광", "attraction", "sight"]) {
            TripWishlistCategory::Attraction
        } else {
            TripWishlistCategory::Other
        };
        out.push(TripWishlistItem {
            id: new_id(),
            category,
            region: text_at(row, c_region),
            title,
            maps_url,
            lat: parsed.as_ref().map(|g| g.lat),
            lng: parsed.as_ref().map(|g| g.lng),
            notes: text_at(row, c_notes),
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            ..TripWishlistItem::default()
        });
    }
}

fn import_bookings_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripBooking>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_kind = find_col(&h, &["종류", "구분", "kind", "type"]);
    let c_prov = find_col(&h, &["업체", "항공사", "숙소", "이름", "provider", "name"]).or(Some(0));
    let c_code = find_col(&h, &["편명", "코드", "flight", "code"]);
    let c_conf = find_col(&h, &["예약번호", "확인번호", "confirmation"]);
    let c_start = find_col(&h, &["시작", "체크인", "출발", "start", "checkin"]);
    let c_end = find_col(&h, &["종료", "체크아웃", "도착", "end", "checkout"]);
    let c_cancel = find_col(&h, &["무료취소", "취소기한", "cancel"]);
    let c_addr = find_col(&h, &["주소", "address", "destination"]);
    let c_map = find_col(&h, &["지도", "링크", "maps", "url"]);
    for (i, row) in data.iter().enumerate() {
        let provider = text_at(row, c_prov);
        if provider.is_empty() {
            continue;
        }
        let kind_s = text_at(row, c_kind).to_ascii_lowercase();
        let booking_kind = if matches_any(&kind_s, &["항공", "flight"]) {
            TripBookingKind::Flight
        } else if matches_any(&kind_s, &["렌트", "차량", "car", "rental"]) {
            TripBookingKind::RentalCar
        } else if matches_any(
            &kind_s,
            &["패스", "티켓", "기차", "pass", "ticket", "transit"],
        ) {
            TripBookingKind::TransitOrPass
        } else {
            TripBookingKind::Lodging
        };
        let maps_url = extract_row_maps_url(row, c_map, c_prov, c_addr);
        let parsed = parse_location_text(&maps_url);
        out.push(TripBooking {
            id: new_id(),
            booking_kind,
            provider,
            code_or_flight_no: text_at(row, c_code),
            confirmation_no: text_at(row, c_conf),
            start_at: cell_at(row, c_start)
                .and_then(parse_cell_date)
                .unwrap_or_default(),
            end_at: cell_at(row, c_end)
                .and_then(parse_cell_date)
                .unwrap_or_default(),
            destination_or_address: text_at(row, c_addr),
            free_cancel_until: cell_at(row, c_cancel).and_then(parse_cell_date),
            lat: parsed.as_ref().map(|g| g.lat),
            lng: parsed.as_ref().map(|g| g.lng),
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            ..TripBooking::default()
        });
    }
}

fn import_expenses_sheet(
    rows: &[Vec<XlsxCell>],
    travelers: &[TripTraveler],
    default_currency: &str,
    out: &mut Vec<TripExpense>,
) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_date = find_col(&h, &["날짜", "date"]);
    let c_title = find_col(&h, &["항목", "내역", "제목", "title", "item"]).or(Some(0));
    let c_cat = find_col(&h, &["분류", "카테고리", "category"]);
    let c_payer = find_col(&h, &["결제자", "지불", "paid_by", "payer"]);
    let c_amt = find_col(&h, &["금액", "비용", "amount", "cost", "price"]);
    let c_cur = find_col(&h, &["통화", "화폐", "currency"]);
    let c_notes = find_col(&h, &["메모", "비고", "notes"]);
    let mut last_date = "2026-01-01".to_owned();
    for row in data {
        if let Some(d) = cell_at(row, c_date).and_then(parse_cell_date) {
            last_date = d;
        }
        let title = text_at(row, c_title);
        if title.is_empty() {
            continue;
        }
        let cur = text_at(row, c_cur);
        let currency = if cur.len() == 3 && cur.chars().all(|c| c.is_ascii_alphabetic()) {
            cur.to_ascii_uppercase()
        } else {
            default_currency.to_owned()
        };
        let amount_raw = text_at(row, c_amt).replace([',', ' ', '$', '₩'], "");
        let Ok(amount_major) = amount_raw.parse::<f64>() else {
            continue;
        };
        if !amount_major.is_finite() || amount_major < 0.0 {
            continue;
        }
        let scale = 10_f64.powi(i32::try_from(currency_minor_exponent(&currency)).unwrap_or(2));
        let Ok(amount_minor) = format!("{:.0}", (amount_major * scale).round()).parse::<i64>()
        else {
            continue;
        };
        let payer_name = text_at(row, c_payer);
        let paid_by_traveler_id = travelers
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&payer_name))
            .map(|t| t.id.clone());
        let category = parse_expense_category(&text_at(row, c_cat));
        out.push(TripExpense {
            id: new_id(),
            expense_date: last_date.clone(),
            category,
            title,
            paid_by_traveler_id,
            amount_minor,
            currency,
            split_mode: TripExpenseSplitMode::AllActiveOnDate,
            notes: text_at(row, c_notes),
            ..TripExpense::default()
        });
    }
}

fn parse_expense_category(raw: &str) -> TripExpenseCategory {
    let s = raw.trim().to_ascii_lowercase();
    if matches_any(&s, &["식", "밥", "food", "meal"]) {
        TripExpenseCategory::Food
    } else if matches_any(&s, &["숙", "호텔", "lodging", "hotel"]) {
        TripExpenseCategory::Lodging
    } else if matches_any(
        &s,
        &[
            "주유",
            "기름",
            "교통",
            "렌트",
            "항공",
            "fuel",
            "gas",
            "transport",
        ],
    ) {
        TripExpenseCategory::Transport
    } else if matches_any(&s, &["티켓", "입장", "ticket"]) {
        TripExpenseCategory::Tickets
    } else if matches_any(&s, &["쇼핑", "shopping"]) {
        TripExpenseCategory::Shopping
    } else if matches_any(&s, &["보험", "비자", "insurance"]) {
        TripExpenseCategory::Insurance
    } else {
        TripExpenseCategory::Other
    }
}

fn import_tasks_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripTask>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_title = find_col(&h, &["할일", "제목", "항목", "title", "task"]).or(Some(0));
    let c_due = find_col(&h, &["기한", "마감", "due", "date"]);
    let c_cat = find_col(&h, &["단계", "시기", "분류", "category", "phase"]);
    let c_done = find_col(&h, &["완료", "done", "status"]);
    let c_notes = find_col(&h, &["메모", "notes"]);
    for (i, row) in data.iter().enumerate() {
        let title = text_at(row, c_title);
        if title.is_empty() {
            continue;
        }
        let done_s = text_at(row, c_done).to_ascii_lowercase();
        let done = matches!(done_s.as_str(), "true" | "y" | "yes" | "o" | "완료" | "1");
        out.push(TripTask {
            id: new_id(),
            title,
            category: text_at(row, c_cat),
            due_date: cell_at(row, c_due).and_then(parse_cell_date),
            done,
            notes: text_at(row, c_notes),
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            ..TripTask::default()
        });
    }
}

fn import_packing_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripPackingItem>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_title = find_col(&h, &["품목", "준비물", "제목", "title", "item"]).or(Some(0));
    let c_cat = find_col(&h, &["분류", "category"]);
    let c_scope = find_col(&h, &["구분", "공용", "scope"]);
    let c_qty = find_col(&h, &["수량", "qty", "quantity"]);
    let c_packed = find_col(&h, &["챙김", "완료", "packed", "done"]);
    for (i, row) in data.iter().enumerate() {
        let title = text_at(row, c_title);
        if title.is_empty() {
            continue;
        }
        let scope = if matches_any(
            &text_at(row, c_scope).to_ascii_lowercase(),
            &["개인", "personal"],
        ) {
            TripPackingScope::Personal
        } else {
            TripPackingScope::Shared
        };
        let qty = text_at(row, c_qty)
            .parse::<i32>()
            .ok()
            .filter(|&q| q >= 1)
            .unwrap_or(1);
        let packed = matches!(
            text_at(row, c_packed).to_ascii_lowercase().as_str(),
            "true" | "y" | "yes" | "o" | "완료" | "1"
        );
        out.push(TripPackingItem {
            id: new_id(),
            scope,
            category: text_at(row, c_cat),
            title,
            quantity: qty,
            packed,
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            ..TripPackingItem::default()
        });
    }
}

fn import_contacts_sheet(rows: &[Vec<XlsxCell>], out: &mut Vec<TripContact>) {
    let Some((header, data)) = rows.split_first() else {
        return;
    };
    let h = header_map(header);
    let c_role = find_col(&h, &["구분", "분류", "역할", "category", "role"]);
    let c_name = find_col(&h, &["이름", "기관", "제목", "title", "name"]).or(Some(0));
    let c_phone = find_col(&h, &["전화", "연락처", "phone", "tel"]);
    let c_email = find_col(&h, &["이메일", "email"]);
    let c_addr = find_col(&h, &["주소", "address"]);
    let c_notes = find_col(&h, &["메모", "notes"]);
    for (i, row) in data.iter().enumerate() {
        let name = text_at(row, c_name);
        if name.is_empty() {
            continue;
        }
        let phone = text_at(row, c_phone);
        let email = text_at(row, c_email);
        let needs_input = phone.is_empty() && email.is_empty();
        out.push(TripContact {
            id: new_id(),
            name,
            role_or_label: text_at(row, c_role),
            phone,
            email,
            address: text_at(row, c_addr),
            notes: text_at(row, c_notes),
            needs_input,
            sort_order: i32::try_from(i + 1).unwrap_or(i32::MAX),
            ..TripContact::default()
        });
    }
}

fn infer_trip_dates_from_stops(bundle: &mut TripImportBundle) {
    if bundle.settings.start_date.is_none()
        && let Some(min_date) = bundle.stops.iter().map(|s| s.day_date.as_str()).min()
    {
        bundle.settings.start_date = Some(min_date.to_owned());
    }
    if bundle.settings.end_date.is_none()
        && let Some(max_date) = bundle.stops.iter().map(|s| s.day_date.as_str()).max()
    {
        bundle.settings.end_date = Some(max_date.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write as _};

    use zip::write::{SimpleFileOptions, ZipWriter};

    use super::*;

    fn build_test_xlsx(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();
            for (name, body) in entries {
                zw.start_file(*name, opts).expect("start entry");
                zw.write_all(body).expect("write entry");
            }
            zw.finish().expect("finish zip");
        }
        cursor.into_inner()
    }

    #[test]
    fn parses_shared_strings_inline_str_and_hyperlink_formula() {
        let workbook = r#"<?xml version="1.0"?>
<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="일정" sheetId="1" r:id="rId1"/>
    <sheet name="동행" sheetId="2" r:id="rId2"/>
    <sheet name="경비" sheetId="3" r:id="rId3"/>
  </sheets>
</workbook>"#;
        let rels = r#"<?xml version="1.0"?>
<Relationships>
  <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Target="worksheets/sheet3.xml"/>
</Relationships>"#;
        let shared = r#"<?xml version="1.0"?>
<sst><si><t>날짜</t></si><si><t>제목</t></si><si><t>지도</t></si><si><t>도착</t></si></sst>"#;
        let sheet1 = r#"<?xml version="1.0"?>
<worksheet><sheetData>
  <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c><c r="D1" t="s"><v>3</v></c></row>
  <row r="2">
    <c r="A2" t="inlineStr"><is><t>2026-08-01</t></is></c>
    <c r="B2" t="inlineStr"><is><t>Mather Point</t></is></c>
    <c r="C2"><f>HYPERLINK("https://www.google.com/maps/@36.0617,-112.1079,15z", "Maps")</f></c>
    <c r="D2"><v>0.375</v></c>
  </row>
</sheetData></worksheet>"#;
        let sheet2 = r#"<?xml version="1.0"?>
<worksheet><sheetData>
  <row r="1"><c r="A1" t="inlineStr"><is><t>이름</t></is></c></row>
  <row r="2"><c r="A2" t="inlineStr"><is><t>Alice</t></is></c></row>
</sheetData></worksheet>"#;
        let sheet3 = r#"<?xml version="1.0"?>
<worksheet><sheetData>
  <row r="1">
    <c r="A1" t="inlineStr"><is><t>날짜</t></is></c>
    <c r="B1" t="inlineStr"><is><t>항목</t></is></c>
    <c r="C1" t="inlineStr"><is><t>결제자</t></is></c>
    <c r="D1" t="inlineStr"><is><t>금액</t></is></c>
    <c r="E1" t="inlineStr"><is><t>통화</t></is></c>
  </row>
  <row r="2">
    <c r="A2" t="inlineStr"><is><t>2026-08-01</t></is></c>
    <c r="B2" t="inlineStr"><is><t>Dinner</t></is></c>
    <c r="C2" t="inlineStr"><is><t>Alice</t></is></c>
    <c r="D2"><v>45.50</v></c>
    <c r="E2" t="inlineStr"><is><t>USD</t></is></c>
  </row>
</sheetData></worksheet>"#;
        let bytes = build_test_xlsx(&[
            ("xl/workbook.xml", workbook.as_bytes()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
            ("xl/sharedStrings.xml", shared.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
            ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
            ("xl/worksheets/sheet3.xml", sheet3.as_bytes()),
        ]);
        let parsed = parse_xlsx_to_bundle(&bytes, "Fallback", ExternalGeoDefault::Blocked)
            .expect("valid xlsx");
        assert_eq!(parsed.bundle.stops.len(), 1, "1 stop");
        assert_eq!(
            parsed.bundle.stops[0].arrive_time.as_deref(),
            Some("09:00"),
            "excel time"
        );
        assert!(
            (parsed.bundle.stops[0].lat.expect("lat") - 36.0617).abs() < 1e-4,
            "lat"
        );
        assert_eq!(parsed.bundle.expenses.len(), 1, "1 expense");
        assert_eq!(parsed.bundle.expenses[0].amount_minor, 4550, "USD cents");
        assert_eq!(
            parsed.bundle.expenses[0].paid_by_traveler_id.as_deref(),
            Some(parsed.bundle.travelers[0].id.as_str()),
            "payer matched"
        );
    }

    #[test]
    fn rejects_invalid_or_zip_bomb_payload_with_422() {
        let bad = parse_xlsx_to_bundle(b"not a zip", "Bad", ExternalGeoDefault::Blocked);
        assert_eq!(bad.err().map(|e| e.status()), Some(422), "non-zip 422");

        let huge = vec![b' '; 40 * 1024 * 1024];
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("xl/workbook.xml", opts).expect("wb");
            zw.write_all(
                b"<workbook><sheets><sheet name=\"S1\" r:id=\"rId1\"/></sheets></workbook>",
            )
            .expect("wb");
            zw.start_file("xl/sharedStrings.xml", opts).expect("ss");
            zw.write_all(&huge).expect("huge");
            zw.finish().expect("finish");
        }
        let bomb = parse_xlsx_to_bundle(&cursor.into_inner(), "Bomb", ExternalGeoDefault::Blocked);
        assert_eq!(bomb.err().map(|e| e.status()), Some(422), "zip bomb 422");
    }
}

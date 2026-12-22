//! Placements, campaigns and networks of the ads (ADS-001, ADS-004, ADS-012).

use std::io::Cursor;

use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use platform_auth::Permission;
use platform_db::{
    https_host, is_related_host, AdCampaign, AdCampaignContent, AdChange, StaffChange, StaffError,
};
use serde::Deserialize;
use serde_json::Value;

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::{run, Nothing};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const MANAGE: AdminPolicy = AdminPolicy::requires(Permission::AdsManage);
/// These decide whether browsers of players talk to somebody else.
const OPEN_UP: AdminPolicy = AdminPolicy::destructive(Permission::AdsManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/ads", MANAGE),
    RoutePolicy::new("PUT", "/api/admin/ads/settings", OPEN_UP),
    RoutePolicy::new("PUT", "/api/admin/ads/placements/:code", MANAGE),
    RoutePolicy::new("POST", "/api/admin/ads/networks", OPEN_UP),
    RoutePolicy::new("PUT", "/api/admin/ads/networks/:id", OPEN_UP),
    RoutePolicy::new("POST", "/api/admin/ads/images", MANAGE),
    RoutePolicy::new("GET", "/api/admin/ads/images/:id", MANAGE),
    RoutePolicy::new("POST", "/api/admin/ads/images/:id/delete", MANAGE),
    RoutePolicy::new("POST", "/api/admin/ads/campaigns", MANAGE),
    RoutePolicy::new("PUT", "/api/admin/ads/campaigns/:id", MANAGE),
    RoutePolicy::new("GET", "/api/admin/ads/counts", MANAGE),
    RoutePolicy::new(
        "GET",
        "/api/admin/ads/consent",
        AdminPolicy::requires(Permission::AdsConsent),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/ads", get(overview))
        .route("/api/admin/ads/settings", put(save_settings))
        .route("/api/admin/ads/placements/:code", put(save_placement))
        .route("/api/admin/ads/networks", post(create_network))
        .route("/api/admin/ads/networks/:id", put(save_network))
        .route(
            "/api/admin/ads/images",
            post(add_image).layer(DefaultBodyLimit::max(LARGEST_UPLOAD)),
        )
        .route("/api/admin/ads/images/:id", get(show_image))
        .route("/api/admin/ads/images/:id/delete", post(delete_image))
        .route("/api/admin/ads/campaigns", post(create_campaign))
        .route("/api/admin/ads/campaigns/:id", put(save_campaign))
        .route("/api/admin/ads/counts", get(counts))
        .route("/api/admin/ads/consent", get(consent))
}

fn answer(result: Result<Value, StaffError>) -> Response {
    result.map_or_else(staff_error, ok)
}

async fn overview(State(state): State<AppState>) -> Response {
    answer(state.database.ads_for_staff().await)
}

#[derive(Deserialize)]
struct Period {
    days: Option<i32>,
}

async fn counts(State(state): State<AppState>, Query(period): Query<Period>) -> Response {
    let days = period.days.unwrap_or(30);
    answer(state.database.ad_counts_for_staff(days).await)
}

async fn consent(State(state): State<AppState>) -> Response {
    answer(state.database.ad_consent_totals().await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SettingsBody {
    enabled: bool,
    third_party_enabled: bool,
    adult_age: i32,
    purchase_removes_ads: bool,
    link_hosts: Vec<String>,
}

async fn save_settings(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: SettingsBody| {
        Ok(StaffChange::Ads(AdChange::Settings {
            enabled: body.enabled,
            third_party_enabled: body.third_party_enabled,
            adult_age: body.adult_age,
            purchase_removes_ads: body.purchase_removes_ads,
            link_hosts: body.link_hosts,
        }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacementBody {
    enabled: bool,
}

async fn save_placement(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(code): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    run(
        &state.database,
        &staff.actor,
        body,
        |body: PlacementBody| {
            Ok(StaffChange::Ads(AdChange::Placement {
                code,
                enabled: body.enabled,
            }))
        },
    )
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NetworkBody {
    name: String,
    privacy_url: String,
    hosts: Vec<String>,
    enabled: bool,
}

async fn change_network(state: AppState, staff: Staff, id: Option<i32>, body: Value) -> Response {
    // A frame from the game's own site would not be a separate origin.
    let site = match platform_auth::public_site_url() {
        Ok(site) => site,
        Err(cause) => {
            tracing::error!(%cause, "a network cannot be checked against the site's own address");
            return error(StatusCode::SERVICE_UNAVAILABLE, "site_address_missing");
        }
    };
    run(
        &state.database,
        &staff.actor,
        body,
        move |body: NetworkBody| {
            if https_host(&site)
                .is_some_and(|own| body.hosts.iter().any(|host| is_related_host(host, own)))
            {
                return Err(StaffError::Conflict("own_site"));
            }
            Ok(StaffChange::Ads(AdChange::Network {
                id,
                name: body.name,
                privacy_url: body.privacy_url,
                hosts: body.hosts,
                enabled: body.enabled,
            }))
        },
    )
    .await
}

async fn create_network(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    change_network(state, staff, None, body).await
}

async fn save_network(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    change_network(state, staff, Some(id), body).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageBody {
    /// The file in base64.
    content: String,
}

/// Fits the largest place, 300 x 250, on a sharp screen with room to spare.
const LONGEST_SIDE: u32 = 2_000;
const LARGEST_FILE: usize = 1_000_000;
/// The same as base64 in JSON, with room for the reason.
const LARGEST_UPLOAD: usize = LARGEST_FILE / 3 * 4 + 16_384;

/// Decodes the file and writes the picture anew, so that nothing else that was
/// in it (metadata, a script, another file) reaches a player.
fn clean_image(file: &[u8]) -> Result<AdChange, StaffError> {
    const INVALID: StaffError = StaffError::Invalid("image");
    if file.len() > LARGEST_FILE {
        return Err(StaffError::Invalid("image_too_large"));
    }
    let format = image::guess_format(file).map_err(|_| INVALID)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(INVALID);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(LONGEST_SIDE);
    limits.max_image_height = Some(LONGEST_SIDE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(file), format);
    reader.limits(limits);
    let picture = reader.decode().map_err(|_| INVALID)?;
    let mut content = Vec::new();
    let content_type = if format == ImageFormat::Jpeg {
        picture
            .to_rgb8()
            .write_with_encoder(JpegEncoder::new_with_quality(&mut content, 88))
            .map_err(|_| INVALID)?;
        "image/jpeg"
    } else {
        DynamicImage::ImageRgba8(picture.to_rgba8())
            .write_to(&mut Cursor::new(&mut content), ImageFormat::Png)
            .map_err(|_| INVALID)?;
        "image/png"
    };
    if content.len() > 2 * 1024 * 1024 {
        return Err(StaffError::Invalid("image_too_large"));
    }
    Ok(AdChange::AddImage {
        content_type,
        width: picture.width() as i32,
        height: picture.height() as i32,
        content,
    })
}

async fn add_image(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |body: ImageBody| {
        let file = base64::engine::general_purpose::STANDARD
            .decode(body.content)
            .map_err(|_| StaffError::Invalid("image"))?;
        // Takes a moment for a large picture.
        tokio::task::block_in_place(|| clean_image(&file)).map(StaffChange::Ads)
    })
    .await
}

async fn show_image(State(state): State<AppState>, Path(id): Path<i32>) -> Response {
    match state.database.ad_image(id).await {
        Ok(Some((content_type, content))) => (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, "private, max-age=3600".to_string()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            content,
        )
            .into_response(),
        Ok(None) => staff_error(StaffError::NotFound),
        Err(cause) => staff_error(StaffError::Database(cause.to_string())),
    }
}

async fn delete_image(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    run(&state.database, &staff.actor, body, |_: Nothing| {
        Ok(StaffChange::Ads(AdChange::DeleteImage { id }))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CampaignBody {
    name: String,
    enabled: bool,
    starts_at_unix: i64,
    ends_at_unix: Option<i64>,
    placements: Vec<String>,
    pages: Vec<String>,
    languages: Vec<String>,
    daily_cap: Option<i32>,
    weight: i32,
    /// Exactly one of the two.
    house: Option<HouseBody>,
    network: Option<FrameBody>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct HouseBody {
    language: String,
    title: String,
    body: Option<String>,
    action: String,
    link_url: String,
    image_id: Option<i32>,
    image_text: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FrameBody {
    network_id: i32,
    frame_url: String,
}

async fn change_campaign(state: AppState, staff: Staff, id: Option<i32>, body: Value) -> Response {
    run(&state.database, &staff.actor, body, |body: CampaignBody| {
        let content = match (body.house, body.network) {
            (Some(house), None) => AdCampaignContent::House {
                language: house.language,
                title: house.title,
                body: house.body,
                action: house.action,
                link_url: house.link_url,
                image_id: house.image_id,
                image_text: house.image_text,
            },
            (None, Some(network)) => AdCampaignContent::Network {
                network_id: network.network_id,
                frame_url: network.frame_url,
            },
            _ => return Err(StaffError::Invalid("house_or_network")),
        };
        Ok(StaffChange::Ads(AdChange::Campaign {
            id,
            campaign: Box::new(AdCampaign {
                name: body.name,
                enabled: body.enabled,
                starts_at_unix: body.starts_at_unix,
                ends_at_unix: body.ends_at_unix,
                placements: body.placements,
                pages: body.pages,
                languages: body.languages,
                daily_cap: body.daily_cap,
                weight: body.weight,
                content,
            }),
        }))
    })
    .await
}

async fn create_campaign(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<Value>,
) -> Response {
    change_campaign(state, staff, None, body).await
}

async fn save_campaign(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i32>,
    Json(body): Json<Value>,
) -> Response {
    change_campaign(state, staff, Some(id), body).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut file = Vec::new();
        DynamicImage::new_rgb8(width, height)
            .write_to(&mut Cursor::new(&mut file), format)
            .unwrap();
        file
    }

    #[test]
    fn a_picture_is_written_anew_without_what_came_with_it() {
        for (format, expected) in [
            (ImageFormat::Png, "image/png"),
            (ImageFormat::WebP, "image/png"),
            (ImageFormat::Jpeg, "image/jpeg"),
        ] {
            let mut file = picture(40, 20, format);
            file.extend_from_slice(b"<script>alert(1)</script>");
            let AdChange::AddImage {
                content_type,
                width,
                height,
                content,
            } = clean_image(&file).unwrap()
            else {
                panic!("an image");
            };
            assert_eq!((content_type, width, height), (expected, 40, 20));
            assert!(!content.windows(7).any(|part| part == b"<script"));
        }
    }

    #[test]
    fn other_files_and_oversized_pictures_are_refused() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>"#;
        let cut = &picture(40, 20, ImageFormat::Png)[..40];
        let wide = picture(2_001, 1, ImageFormat::Png);
        for file in [&svg[..], b"GIF89a", b"<html>", b"", cut, &wide] {
            assert_eq!(clean_image(file), Err(StaffError::Invalid("image")));
        }
        assert_eq!(
            clean_image(&vec![0; LARGEST_FILE + 1]),
            Err(StaffError::Invalid("image_too_large"))
        );
    }
}

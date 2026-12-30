//! `GET /v1/config`: public, client-relevant configuration (`tiles/docs/api.md` §2.1, `tiles/docs/limits.md` §8).

use axum::{
    Json,
    extract::State,
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    app::AppState,
    config::{Config, MinClientVersions, PricingConfig, RentalLimits, TextLimits},
};

/// Everything a client needs before it draws the wall or renders a form.
#[derive(Debug, Serialize, ToSchema)]
pub struct ClientConfig {
    /// Highest Baldosa UI protocol version the server builds documents for.
    pub bui_version: String,
    /// Base URL of the public bucket: `world.json`, chunks, tile documents and images.
    pub cdn_base_url: String,
    /// Oldest supported client version per platform; older clients get `update_required`.
    pub min_client_versions: MinClientVersions,
    pub features: Features,
    /// Sign-in settings. Always sent by this server; optional in the contract so clients written
    /// against older servers (and their fixtures) stay valid: absent means no Google button.
    #[schema(required = false)]
    pub auth: AuthSettings,
    pub grid: GridSettings,
    /// Rental prices: coins per tile per day, the offered durations and the renewal grace window.
    /// Always sent by this server (from M3); optional in the contract so clients and fixtures written
    /// against older servers stay valid.
    #[schema(required = false)]
    pub pricing: PricingConfig,
    /// How long a new person's welcome coins light their first tile: 0 when they do not.
    #[serde(default)]
    pub first_tile_free_days: u32,
    pub limits: ClientLimits,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Features {
    /// Local development tools are enabled (`dev_auth`; never in production).
    pub dev_auth: bool,
}

/// Where clients sign people in and out: paths on the platform origin, served by the identity service
/// (`identity/docs/identity.md`).
#[derive(Debug, Serialize, ToSchema)]
pub struct AuthSettings {
    /// Navigate here to sign in; append `&return_to=<path inside the app>` to come back.
    #[schema(example = "/auth/login?app=tiles")]
    pub sign_in_url: String,
    /// `POST` here (same origin, credentials included) to sign out.
    #[schema(example = "/auth/logout")]
    pub sign_out_url: String,
}

/// Rendering constants shared by every client (`tiles/docs/grid-and-rendering.md`).
#[derive(Debug, Serialize, ToSchema)]
pub struct GridSettings {
    /// Tiles per chunk edge.
    pub chunk_size: i32,
    /// LOD boundaries on on-screen tile size in physical pixels: `[L0→L1, L1→L2, L2→L3]`.
    pub lod_thresholds_px: Vec<u32>,
    /// Hysteresis around each LOD boundary, in percent.
    pub lod_hysteresis_percent: u32,
    /// Never zoom out below this on-screen tile size, in dp.
    pub zoom_out_floor_dp: u32,
    /// One tile fills at most this share of the shorter viewport side, in percent.
    pub zoom_in_max_viewport_percent: u32,
}

/// The client-relevant subset of the server's limits.
#[derive(Debug, Serialize, ToSchema)]
pub struct ClientLimits {
    pub images: ClientImageLimits,
    pub text: TextLimits,
    pub rentals: RentalLimits,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ClientImageLimits {
    /// MIME types accepted for upload.
    pub accepted_content_types: Vec<String>,
    pub max_original_bytes: u64,
    /// Longest side of an original, in pixels.
    pub max_original_side_px: u32,
    pub max_original_megapixels: u32,
    /// Smallest allowed square crop, in pixels.
    pub min_crop_px: u32,
    /// Edge in pixels of each published image variant (`i/{image}/{size}.webp`), one per image LOD
    /// level in ascending order: `variant_sizes_px[k]` is drawn at L(k + 1). Same length as
    /// `grid.lod_thresholds_px`.
    pub variant_sizes_px: Vec<u32>,
    /// Images per listing; the first one is the tile.
    pub per_listing: u32,
}

impl From<&Config> for ClientConfig {
    fn from(c: &Config) -> Self {
        let images = &c.limits.images;
        Self {
            bui_version: bui::BUI_VERSION.to_owned(),
            cdn_base_url: c.public_base_url(),
            min_client_versions: c.public.min_client_versions.clone(),
            features: Features {
                dev_auth: c.dev_auth,
            },
            auth: AuthSettings {
                sign_in_url: c.auth.sign_in_url.clone(),
                sign_out_url: c.auth.sign_out_url.clone(),
            },
            grid: GridSettings {
                chunk_size: tiles_core::grid::CHUNK_SIZE,
                lod_thresholds_px: c.grid.lod_thresholds_px.clone(),
                lod_hysteresis_percent: c.grid.lod_hysteresis_percent,
                zoom_out_floor_dp: c.limits.world.zoom_out_floor_dp,
                zoom_in_max_viewport_percent: c.grid.zoom_in_max_viewport_percent,
            },
            pricing: c.pricing.clone(),
            first_tile_free_days: crate::ui::screens::first_tile::free_days(c).unwrap_or(0),
            limits: ClientLimits {
                images: ClientImageLimits {
                    accepted_content_types: images.accepted_content_types.clone(),
                    max_original_bytes: images.max_original_bytes,
                    max_original_side_px: images.max_original_side_px,
                    max_original_megapixels: images.max_original_megapixels,
                    min_crop_px: images.min_crop_px,
                    variant_sizes_px: images.variant_sizes_px.clone(),
                    per_listing: images.per_listing,
                },
                text: c.limits.text.clone(),
                rentals: c.limits.rentals.clone(),
            },
        }
    }
}

/// Public configuration and client-relevant limits.
#[utoipa::path(
    get,
    path = "/v1/config",
    tag = "config",
    responses((status = 200, description = "Public configuration", body = ClientConfig))
)]
pub async fn get_config(State(state): State<AppState>) -> Response {
    let body = ClientConfig::from(state.config.as_ref());
    let cache = cache_control(state.config.server.config_cache_secs);
    ([(header::CACHE_CONTROL, cache)], Json(body)).into_response()
}

/// `public, max-age=<secs>`.
pub fn cache_control(max_age_secs: u64) -> HeaderValue {
    // Digits and ASCII only, so this cannot fail; fall back to no-cache defensively.
    HeaderValue::from_str(&format!("public, max-age={max_age_secs}"))
        .unwrap_or(HeaderValue::from_static("no-cache"))
}

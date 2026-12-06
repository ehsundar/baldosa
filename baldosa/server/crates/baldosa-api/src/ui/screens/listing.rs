//! `/listing/edit` (`docs/06-api.md` §3.1): the listing editor, owner only.
//!
//! - `?listing={id}`: edit one of the viewer's listings.
//! - `?rental={id}`: the listing of one of the viewer's live rentals (a blank form when it has none
//!   yet); saving shows the listing on that tile.
//! - no query: a new, unattached listing (a draft to pick when renting).
//!
//! Pictures use the `image_upload` island (props from `[limits.images]`; uploads go through the data
//! API, `docs/08-media-pipeline.md`), the colour the `colour_picker` island (fallback: a `#RRGGBB` text
//! field) and the preview the `tile_preview` island. `listing.save` checks submissions with the same
//! form ([`editor_form`]).

use bui::{
    Island, Screen,
    build::*,
    islands::{ColourPickerProps, ImageUploadProps, TilePreviewProps},
};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    error::ApiError,
    listings::fields,
    published,
    repo::{
        listings::{self, Listing, ListingImage},
        rentals::{self, Rental},
    },
    ui::{RouteParams, UiCtx},
};

use super::{my_tiles::my_tiles_key, rfc3339};

/// Id of the editor form.
pub const LISTING_FORM: &str = "listing";
/// Colour of the preview before any picture or colour is chosen (the theme's accent).
const DEFAULT_PREVIEW: &str = "#E8590C";

/// What the editor shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorView {
    pub listing: Option<Listing>,
    pub images: Vec<ListingImage>,
    /// The rental being set up / the live rental showing the listing.
    pub rental: Option<Rental>,
    /// Submit with `rental_id` (the `?rental=` flow).
    pub attach: bool,
}

fn uuid_query(p: &RouteParams, name: &str) -> Result<Option<Uuid>, ApiError> {
    p.query(name)
        .map(|v| v.parse().map_err(|_| ApiError::NotFound))
        .transpose()
}

pub fn build<'a>(ctx: &'a UiCtx, p: &'a RouteParams) -> BoxFuture<'a, Result<Screen, ApiError>> {
    Box::pin(async move {
        let user = ctx.user()?;
        let db = &ctx.state.db;
        let now = OffsetDateTime::now_utc();
        let mut view = EditorView::default();
        if let Some(rental) = uuid_query(p, "rental")? {
            let r = rentals::get(db, rental)
                .await?
                .filter(|r| {
                    r.renter_id == user.user_id
                        && matches!(r.status.as_str(), "active" | "grace")
                        && r.blocked_until > now
                })
                .ok_or(ApiError::NotFound)?;
            if let Some(l) = r.listing_id {
                view.listing = listings::get(db, l).await?;
            }
            view.rental = Some(r);
            view.attach = true;
        } else if let Some(listing) = uuid_query(p, "listing")? {
            let l = listings::get(db, listing)
                .await?
                .filter(|l| l.owner_id == user.user_id)
                .ok_or(ApiError::NotFound)?;
            let mut conn = db.acquire().await?;
            view.rental = rentals::lock_live_of_listing(&mut conn, l.id)
                .await?
                .filter(|r| r.blocked_until > now);
            view.listing = Some(l);
        }
        if let Some(l) = &view.listing {
            view.images = listings::images_of(db, l.id).await?;
        }
        Ok(screen(ctx.config(), &view))
    })
}

fn route(v: &EditorView) -> String {
    match (&v.rental, &v.listing) {
        (Some(r), _) if v.attach => format!("/listing/edit?rental={}", r.id),
        (_, Some(l)) => format!("/listing/edit?listing={}", l.id),
        _ => "/listing/edit".to_owned(),
    }
}

/// The URL of an image variant on the CDN.
pub fn image_url(config: &Config, image: Uuid) -> Option<String> {
    let px = config.limits.images.variant_sizes_px.last().copied()?;
    Some(format!(
        "{}/{}",
        config.public.cdn_base_url.trim_end_matches('/'),
        published::image_key(image, px)
    ))
}

/// The editor form; `listing.save` checks submissions with it.
pub fn editor_form(config: &Config, v: &EditorView) -> Form {
    let t = &config.limits.text;
    let img = &config.limits.images;
    let l = v.listing.as_ref();
    let ids: Vec<String> = v.images.iter().map(|i| i.image_id.to_string()).collect();
    let accent = l
        .and_then(|l| l.accent_color.clone())
        .and_then(|c| Colour::parse(&c));
    let preview_colour = accent
        .clone()
        .or_else(|| {
            v.images
                .first()
                .and_then(|i| i.accent_color.as_deref())
                .and_then(Colour::parse)
        })
        .or_else(|| Colour::parse(DEFAULT_PREVIEW))
        .unwrap_or_else(|| Colour(DEFAULT_PREVIEW.to_owned()));
    let preview_image = v
        .images
        .first()
        .filter(|i| i.status == "ready")
        .and_then(|i| image_url(config, i.image_id));
    let title_value = l.map(|l| l.title.clone()).unwrap_or_default();

    let mut children: Vec<Component> = Vec::new();
    if let Some(l) = l {
        children.push(hidden(fields::LISTING_ID, l.id.to_string()).into());
    }
    if let (true, Some(r)) = (v.attach, &v.rental) {
        children.push(hidden(fields::RENTAL_ID, r.id.to_string()).into());
    }
    children.push(
        native(
            Island::TilePreview(TilePreviewProps {
                accent_color: preview_colour.clone(),
                image_url: preview_image,
                alt: if title_value.is_empty() {
                    "Your tile".to_owned()
                } else {
                    title_value.clone()
                },
                live: true,
            }),
            colour_swatch(preview_colour).label("Tile colour"),
        )
        .into(),
    );
    children.push(
        native(
            Island::ImageUpload(ImageUploadProps {
                name: fields::IMAGES.to_owned(),
                label: "Pictures".to_owned(),
                value: ids.clone(),
                min: 1,
                max: img.per_listing,
                min_crop_px: img.min_crop_px,
                max_bytes: img.max_original_bytes,
                accepted_types: img.accepted_content_types.clone(),
            }),
            vstack(ui![
                caption("Adding or reordering pictures needs an up-to-date app."),
                hidden(fields::IMAGES, ids),
            ]),
        )
        .into(),
    );
    children.push(
        caption(format!(
            "The first picture is your tile. Up to {} pictures, cropped square.",
            img.per_listing
        ))
        .into(),
    );
    children.push(
        text_field(fields::TITLE, "Title")
            .value(title_value)
            .autocapitalise(Autocapitalise::Sentences)
            .required()
            .min_len(t.title_min)
            .max_len(t.title_max)
            .into(),
    );
    children.push(
        text_area(fields::DESCRIPTION, "Description")
            .value(l.map(|l| l.description.clone()).unwrap_or_default())
            .max_len(t.description_max)
            .lines(5)
            .into(),
    );
    children.push(
        text_field(fields::LINK_URL, "Link")
            .value(l.and_then(|l| l.link_url.clone()).unwrap_or_default())
            .placeholder("https://example.org")
            .keyboard(Keyboard::Url)
            .autocapitalise(Autocapitalise::None)
            .max_len(t.link_url_max)
            .pattern("^(https://.+)?$", "Use a full https:// address.")
            .into(),
    );
    children.push(
        text_field(fields::CONTACT, "Contact")
            .value(l.and_then(|l| l.contact.clone()).unwrap_or_default())
            .help("An email address, a handle or a phone number, shown to everyone.")
            .max_len(t.contact_max)
            .into(),
    );
    children.push(
        native(
            Island::ColourPicker(ColourPickerProps {
                name: fields::ACCENT.to_owned(),
                label: "Tile colour".to_owned(),
                value: accent.clone(),
                required: false,
            }),
            text_field(fields::ACCENT, "Tile colour")
                .value(accent.map(|c| c.0).unwrap_or_default())
                .placeholder("#1A2B3C")
                .help("Leave empty to use your first picture's colour.")
                .autocapitalise(Autocapitalise::Characters)
                .pattern(
                    "^(#[0-9A-Fa-f]{6})?$",
                    "Use a colour like #1A2B3C, or leave it empty.",
                ),
        )
        .into(),
    );
    form(LISTING_FORM, children).on_submit(Action::submit("listing.save"))
}

/// The editor (pure: snapshot-tested).
pub fn screen(config: &Config, v: &EditorView) -> Screen {
    let mut refresh = vec![my_tiles_key()];
    if let Some(l) = &v.listing {
        refresh.push(Key::listing(l.id));
    }
    let mut body: Vec<Component> = Vec::new();
    if v.listing.as_ref().is_some_and(|l| l.moderation == "hidden") {
        body.push(
            banner(
                Tone::Danger,
                "A moderator hid this listing. It stays off the wall until an admin unhides it.",
            )
            .title("Hidden by a moderator")
            .into(),
        );
    }
    if let Some(r) = &v.rental {
        refresh.push(Key::tile(r.x, r.y));
        body.push(
            section(
                "Tile",
                ui![
                    key_value([
                        (
                            "Tile".to_owned(),
                            DisplayValue::text(format!("{}, {}", r.x, r.y))
                        ),
                        (
                            "Resets on".to_owned(),
                            DisplayValue::datetime(rfc3339(r.end), DateStyle::Date)
                        ),
                    ]),
                    row("Extend")
                        .icon(Icon::Refresh)
                        .action(Action::navigate(format!("/rent/{}/{}", r.x, r.y))),
                ],
            )
            .into(),
        );
    } else if v.listing.is_some() {
        body.push(
            banner(
                Tone::Info,
                "This listing is not on the wall. Pick it when you buy a tile.",
            )
            .into(),
        );
    }
    body.push(editor_form(config, v).into());
    body.push(
        section(
            "Tips",
            vec![super::crm_content(
                "blocks/listing-tips",
                "What a listing gets you",
                super::LISTING_FEATURES,
            )],
        )
        .into(),
    );
    let title = if v.listing.is_some() {
        "Edit listing"
    } else {
        "New listing"
    };
    Screen::push("listing_edit", route(v))
        .title(title)
        .refresh_on(refresh)
        .body(body)
        .footer(ui![button(
            "Save",
            Action::submit_form("listing.save", LISTING_FORM)
        )
        .primary()
        .icon(Icon::Check)])
}

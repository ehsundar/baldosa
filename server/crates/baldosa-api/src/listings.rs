//! Listings (`docs/04-data-model.md`, `docs/08-media-pipeline.md` §3): [`save`] (create or edit, and
//! show on a rental) and [`report`]. Text caps come from `[limits.text]`, image caps from
//! `[limits.images]`; every public change is queued through `crate::outbox` in the same transaction.

use std::collections::HashSet;

use baldosa_ui::{
    Colour,
    validate::{UrlUse, check_url},
};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    config::Config,
    outbox::{self, Queued},
    repo::{
        listing_images::{self, ListingImagesError},
        listings::{self as repo, Content},
        rentals, reports,
    },
};

/// SQLSTATE of a unique violation (`rentals_one_live_per_listing`, `reports_one_open_per_reporter`).
const UNIQUE_VIOLATION: &str = "23505";

/// Form field names shared with the editor screen and the `listing.save` action.
pub mod fields {
    pub const TITLE: &str = "title";
    pub const DESCRIPTION: &str = "description";
    pub const LINK_URL: &str = "link_url";
    pub const CONTACT: &str = "contact";
    pub const ACCENT: &str = "accent_color";
    pub const IMAGES: &str = "image_ids";
    pub const LISTING_ID: &str = "listing_id";
    pub const RENTAL_ID: &str = "rental_id";
}

#[derive(Debug, thiserror::Error)]
pub enum ListingError {
    /// A field is wrong; `message` is shown under it.
    #[error("{field}: {message}")]
    Field {
        field: &'static str,
        message: String,
    },
    #[error("no such listing")]
    NoSuchListing,
    #[error("no such rental")]
    NoSuchRental,
    #[error("you have reached the limit of {max} listings")]
    TooManyListings { max: u32 },
    #[error("the listing is already shown on tile {x}, {y}")]
    ListingInUse { x: i32, y: i32 },
    #[error("you cannot report your own listing")]
    OwnListing,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

fn field(field: &'static str, message: impl Into<String>) -> ListingError {
    ListingError::Field {
        field,
        message: message.into(),
    }
}

/// The media pipeline's image-list errors on the `image_ids` field.
fn images_error(e: ListingImagesError) -> ListingError {
    match e {
        ListingImagesError::Database(d) => ListingError::Database(d),
        other => field(fields::IMAGES, other.to_string()),
    }
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION)
}

/// What the owner submits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListingInput {
    /// Edit this listing (else create one).
    pub listing: Option<Uuid>,
    /// Show the listing on this rental of the owner's.
    pub rental: Option<Uuid>,
    pub title: String,
    pub description: String,
    pub link_url: String,
    pub contact: String,
    /// `#RRGGBB` or empty for the tile image's colour.
    pub accent_color: String,
    /// Ordered image ids, `[0]` = tile.
    pub image_ids: Vec<String>,
}

/// Checked, normalised content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedContent {
    pub title: String,
    pub description: String,
    pub link_url: Option<String>,
    pub contact: Option<String>,
    pub accent_color: Option<String>,
    pub image_ids: Vec<Uuid>,
}

fn count(s: &str) -> usize {
    s.chars().count()
}

/// Checks and normalises the submitted fields (`docs/14-limits.md` §3): trimmed text within caps, no
/// control characters (line breaks allowed in the description), an `https://` link, an upper-case
/// `#RRGGBB` colour, 1..=`limits.images.per_listing` distinct image ids.
pub fn check(config: &Config, input: &ListingInput) -> Result<CheckedContent, ListingError> {
    let t = &config.limits.text;
    let title = input.title.trim();
    if count(title) < t.title_min as usize || count(title) > t.title_max as usize {
        return Err(field(
            fields::TITLE,
            format!(
                "Title must be {} to {} characters.",
                t.title_min, t.title_max
            ),
        ));
    }
    if title.chars().any(char::is_control) {
        return Err(field(
            fields::TITLE,
            "Title cannot contain control characters.",
        ));
    }
    let description = input.description.trim();
    if count(description) > t.description_max as usize {
        return Err(field(
            fields::DESCRIPTION,
            format!(
                "Description must be {} characters or fewer.",
                t.description_max
            ),
        ));
    }
    if description
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(field(
            fields::DESCRIPTION,
            "Description cannot contain control characters.",
        ));
    }
    let link = input.link_url.trim();
    let link_url = if link.is_empty() {
        None
    } else {
        if count(link) > t.link_url_max as usize {
            return Err(field(
                fields::LINK_URL,
                format!("Link must be {} characters or fewer.", t.link_url_max),
            ));
        }
        if !link.starts_with("https://")
            || check_url(link, UrlUse::External, &Default::default()).is_err()
        {
            return Err(field(
                fields::LINK_URL,
                "Use a full https:// address, like https://example.org.",
            ));
        }
        Some(link.to_owned())
    };
    let contact = input.contact.trim();
    if count(contact) > t.contact_max as usize {
        return Err(field(
            fields::CONTACT,
            format!("Contact must be {} characters or fewer.", t.contact_max),
        ));
    }
    if contact.chars().any(char::is_control) {
        return Err(field(
            fields::CONTACT,
            "Contact cannot contain control characters.",
        ));
    }
    let accent = input.accent_color.trim();
    let accent_color = if accent.is_empty() {
        None
    } else {
        match Colour::parse(accent) {
            Some(c) => Some(c.0.to_ascii_uppercase()),
            None => {
                return Err(field(
                    fields::ACCENT,
                    "Use a colour like #1A2B3C, or leave it empty.",
                ));
            }
        }
    };
    let max = config.limits.images.per_listing as usize;
    if input.image_ids.is_empty() {
        return Err(field(
            fields::IMAGES,
            "Add at least one picture: the first one is your tile.",
        ));
    }
    if input.image_ids.len() > max {
        return Err(field(
            fields::IMAGES,
            format!("Up to {max} pictures per listing."),
        ));
    }
    let mut seen = HashSet::new();
    let mut image_ids = Vec::with_capacity(input.image_ids.len());
    for raw in &input.image_ids {
        let id: Uuid = raw
            .parse()
            .map_err(|_| field(fields::IMAGES, "One of the pictures is not valid."))?;
        if !seen.insert(id) {
            return Err(field(fields::IMAGES, "Each picture can be used only once."));
        }
        image_ids.push(id);
    }
    Ok(CheckedContent {
        title: title.to_owned(),
        description: description.to_owned(),
        link_url,
        contact: (!contact.is_empty()).then(|| contact.to_owned()),
        accent_color,
        image_ids,
    })
}

/// What a save did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub listing: Uuid,
    pub created: bool,
    /// The tile the listing is shown on now, if any.
    pub tile: Option<(i32, i32)>,
    pub queued: Queued,
}

/// Creates or edits a listing of `owner` and, with `input.rental`, shows it on that rental (taking it
/// off an old tile whose paid period is over, or replacing the rental's previous listing). One
/// transaction; the bucket updates are queued through the outbox.
///
/// Locks in the global order, listings (by id) before rentals, like the sweeper and `rental.renew`:
/// the listing and the rental's current listing (which is republished when replaced) are locked
/// first, then the rental. Retried up to `database.deadlock_retries` times as a deadlock victim.
pub async fn save(
    db: &PgPool,
    config: &Config,
    owner: Uuid,
    input: &ListingInput,
    now: OffsetDateTime,
) -> Result<Saved, ListingError> {
    let c = check(config, input)?;
    let mut retries = config.database.deadlock_retries;
    loop {
        match save_once(db, config, owner, input, &c, now).await {
            Err(ListingError::Database(e)) if crate::db::is_deadlock(&e) && retries > 0 => {
                tracing::info!(listing = ?input.listing, "listing.save was a deadlock victim; retrying");
                retries -= 1;
            }
            other => return other,
        }
    }
}

async fn save_once(
    db: &PgPool,
    config: &Config,
    owner: Uuid,
    input: &ListingInput,
    c: &CheckedContent,
    now: OffsetDateTime,
) -> Result<Saved, ListingError> {
    let mut tx = db.begin().await?;

    // The rental's current listing, looked up without a lock, is locked with ours in id order.
    let shown = match input.rental {
        Some(rental) => rentals::get(&mut *tx, rental)
            .await?
            .and_then(|r| r.listing_id),
        None => None,
    };
    let mut lock_first: Vec<Uuid> = input.listing.into_iter().chain(shown).collect();
    lock_first.sort_unstable();
    lock_first.dedup();
    let mut locked = Vec::with_capacity(lock_first.len());
    for l in &lock_first {
        if let Some(row) = repo::lock(&mut tx, *l).await? {
            locked.push(row);
        }
    }

    let (id, created, before) = match input.listing {
        Some(id) => match locked.into_iter().find(|l| l.id == id) {
            Some(l) if l.owner_id == owner => (id, false, Some(l)),
            _ => return Err(ListingError::NoSuchListing),
        },
        None => {
            let max = config.limits.text.listings_per_user;
            if repo::count_of_owner(&mut *tx, owner).await? >= i64::from(max) {
                return Err(ListingError::TooManyListings { max });
            }
            (Uuid::now_v7(), true, None)
        }
    };

    let per_listing = config.limits.images.per_listing;
    listing_images::check(&mut tx, owner, &c.image_ids, per_listing)
        .await
        .map_err(images_error)?;

    let content = Content {
        title: &c.title,
        description: &c.description,
        link_url: c.link_url.as_deref(),
        contact: c.contact.as_deref(),
        accent_color: c.accent_color.as_deref(),
    };
    if created {
        repo::insert(&mut *tx, id, owner, &content).await?;
    } else {
        repo::update(&mut *tx, id, &content).await?;
    }
    // The media pipeline's rules: 1..=per_listing distinct images, owned, not failed.
    listing_images::replace(&mut tx, owner, id, &c.image_ids, per_listing)
        .await
        .map_err(images_error)?;

    // Placement: show it on the given rental.
    let mut republish = vec![id];
    let mut tiles = Vec::new();
    let mut tile = None;
    if let Some(rental) = input.rental {
        let r = match rentals::lock(&mut tx, rental).await? {
            Some(r)
                if r.renter_id == owner
                    && matches!(r.status.as_str(), "active" | "grace")
                    && r.blocked_until > now =>
            {
                r
            }
            _ => return Err(ListingError::NoSuchRental),
        };
        if r.listing_id != Some(id) {
            if let Some(old) = rentals::lock_live_of_listing(&mut tx, id).await? {
                if old.end > now {
                    return Err(ListingError::ListingInUse { x: old.x, y: old.y });
                }
                rentals::set_listing(&mut *tx, old.id, None).await?;
                tiles.push((old.x, old.y));
            }
            if let Some(previous) = r.listing_id {
                if r.listing_id != shown {
                    // Changed since the look-up (rare): lock it now, out of order; a deadlock this
                    // causes is detected by Postgres and the save retried.
                    repo::lock(&mut tx, previous).await?;
                }
                // The rental's previous listing leaves the wall (archived).
                republish.push(previous);
            }
            match rentals::set_listing(&mut *tx, r.id, Some(id)).await {
                Ok(()) => {}
                Err(e) if is_unique_violation(&e) => {
                    return Err(ListingError::ListingInUse { x: r.x, y: r.y });
                }
                Err(e) => return Err(e.into()),
            }
        }
        tiles.push((r.x, r.y));
        tile = Some((r.x, r.y));
    } else if let Some(live) = rentals::lock_live_of_listing(&mut tx, id).await? {
        tile = Some((live.x, live.y));
    }

    let accent_only = before.as_ref().is_some_and(|b| {
        b.title == c.title
            && b.description == c.description
            && b.link_url == c.link_url
            && b.contact == c.contact
            && b.accent_color != c.accent_color
    });
    let queued = if !tiles.is_empty() {
        outbox::rental_changed(&mut tx, &republish, &tiles).await?
    } else if accent_only {
        outbox::accent_changed(&mut tx, id).await?
    } else {
        outbox::listing_edited(&mut tx, id).await?
    };
    tx.commit().await?;
    Ok(Saved {
        listing: id,
        created,
        tile,
        queued,
    })
}

/// Files a report about `listing` (`listing.report`). `Ok(false)` when the member already has an open
/// report on it.
pub async fn report(
    db: &PgPool,
    config: &Config,
    reporter: Uuid,
    listing: Uuid,
    reason: &str,
) -> Result<bool, ListingError> {
    let reason = reason.trim();
    let max = config.limits.text.report_reason_max;
    if reason.is_empty() || count(reason) > max as usize {
        return Err(field(
            "reason",
            format!("Tell us what is wrong, in up to {max} characters."),
        ));
    }
    if reason
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(field("reason", "Reason cannot contain control characters."));
    }
    let l = repo::get(db, listing)
        .await?
        .ok_or(ListingError::NoSuchListing)?;
    if l.owner_id == reporter {
        return Err(ListingError::OwnListing);
    }
    match reports::insert(db, Uuid::now_v7(), listing, reporter, reason).await {
        Ok(filed) => Ok(filed),
        Err(e) if is_unique_violation(&e) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn input() -> ListingInput {
        ListingInput {
            title: "  Ana's bakery ".into(),
            description: "Bread.\nCakes.".into(),
            link_url: "https://example.org/bakery".into(),
            contact: "ana@example.org".into(),
            accent_color: "#3b82f6".into(),
            image_ids: vec![Uuid::nil().to_string(), Uuid::max().to_string()],
            ..ListingInput::default()
        }
    }

    fn field_of(r: Result<CheckedContent, ListingError>) -> &'static str {
        match r {
            Err(ListingError::Field { field, .. }) => field,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn content_is_trimmed_and_normalised() {
        let c = check(&Config::defaults().unwrap(), &input()).unwrap();
        assert_eq!(c.title, "Ana's bakery");
        assert_eq!(c.accent_color.as_deref(), Some("#3B82F6"));
        assert_eq!(c.image_ids, vec![Uuid::nil(), Uuid::max()]);
        let empty = ListingInput {
            link_url: " ".into(),
            contact: String::new(),
            accent_color: String::new(),
            ..input()
        };
        let c = check(&Config::defaults().unwrap(), &empty).unwrap();
        assert_eq!((c.link_url, c.contact, c.accent_color), (None, None, None));
    }

    #[test]
    fn each_field_is_checked_against_its_cap() {
        let config = Config::defaults().unwrap();
        let t = &config.limits.text;
        let cases: Vec<(ListingInput, &str)> = vec![
            (
                ListingInput {
                    title: " ".into(),
                    ..input()
                },
                fields::TITLE,
            ),
            (
                ListingInput {
                    title: "x".repeat(t.title_max as usize + 1),
                    ..input()
                },
                fields::TITLE,
            ),
            (
                ListingInput {
                    description: "x".repeat(t.description_max as usize + 1),
                    ..input()
                },
                fields::DESCRIPTION,
            ),
            (
                ListingInput {
                    link_url: "http://example.org".into(),
                    ..input()
                },
                fields::LINK_URL,
            ),
            (
                ListingInput {
                    link_url: "javascript:alert(1)".into(),
                    ..input()
                },
                fields::LINK_URL,
            ),
            (
                ListingInput {
                    link_url: format!("https://{}", "x".repeat(t.link_url_max as usize)),
                    ..input()
                },
                fields::LINK_URL,
            ),
            (
                ListingInput {
                    contact: "x".repeat(t.contact_max as usize + 1),
                    ..input()
                },
                fields::CONTACT,
            ),
            (
                ListingInput {
                    accent_color: "blue".into(),
                    ..input()
                },
                fields::ACCENT,
            ),
            (
                ListingInput {
                    image_ids: vec![],
                    ..input()
                },
                fields::IMAGES,
            ),
            (
                ListingInput {
                    image_ids: vec![Uuid::nil().to_string(); 2],
                    ..input()
                },
                fields::IMAGES,
            ),
            (
                ListingInput {
                    image_ids: vec!["x".into()],
                    ..input()
                },
                fields::IMAGES,
            ),
            (
                ListingInput {
                    image_ids: (0..=config.limits.images.per_listing)
                        .map(|i| Uuid::from_u128(u128::from(i)).to_string())
                        .collect(),
                    ..input()
                },
                fields::IMAGES,
            ),
        ];
        for (i, (inp, expected)) in cases.into_iter().enumerate() {
            assert_eq!(field_of(check(&config, &inp)), expected, "case {i}");
        }
    }
}

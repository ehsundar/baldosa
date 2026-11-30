//! Who occupies a tile, for viewer-specific screens (`/tile/{x}/{y}/actions`).

use sqlx::PgExecutor;
use uuid::Uuid;

/// The listing shown on a tile and its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occupant {
    pub listing_id: Uuid,
    pub owner_id: Uuid,
}

/// The listing on canonical tile `(x, y)`, if it is on the wall (`public_tiles`).
pub async fn occupant(
    db: impl PgExecutor<'_>,
    x: i32,
    y: i32,
) -> Result<Option<Occupant>, sqlx::Error> {
    sqlx::query_as!(
        Occupant,
        r#"SELECT t.listing_id AS "listing_id!", l.owner_id
           FROM public_tiles t JOIN listings l ON l.id = t.listing_id
           WHERE t.x = $1 AND t.y = $2"#,
        x,
        y
    )
    .fetch_optional(db)
    .await
}

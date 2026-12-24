//! Versions of the device's own system (mosaic/docs/firmware.md, ADR-0051).

use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;

use media::storage::{CACHE_IMMUTABLE, ObjectStore};

use crate::{
    app::AppState,
    config::{Config, FirmwareLimits},
    events,
};

/// What `idf.py` calls the system (`project()` in mosaic/device/os/CMakeLists.txt).
const PROJECT: &str = "mosaic";
/// The signature has the last sector of the image for itself.
const SECTOR: usize = 4096;

/// An image that devices could install.
#[derive(Debug)]
pub struct Image {
    pub version: i32,
    pub size: i32,
    pub sha256: [u8; 32],
    pub bytes: Vec<u8>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ImageError {
    #[error("it has {size} bytes, and a device has room for {max}")]
    TooLarge { size: usize, max: usize },
    #[error("it is not a system for mosaic (os/build-release/mosaic.bin)")]
    NotMosaic,
    #[error("it is not signed")]
    NotSigned,
    #[error("version {0:?} is not a release: use `./dev build os release`")]
    NotARelease(String),
}

/// Text in a field of fixed size, up to the first zero.
fn text(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// Reads what the image says about itself: ESP-IDF's `esp_image_header_t`, the header of the first segment, then
/// `esp_app_desc_t`. Whether the signature is ours only a device can tell.
pub fn check(bytes: Vec<u8>, limits: &FirmwareLimits) -> Result<Image, ImageError> {
    let size = bytes.len();
    let too_large = ImageError::TooLarge {
        size,
        max: limits.image_bytes,
    };
    if size > limits.image_bytes {
        return Err(too_large);
    }
    let is = |at: usize, expected: &[u8]| bytes.get(at..at + expected.len()) == Some(expected);
    let esp32s3 = is(0, &[0xE9]) && is(12, &9u16.to_le_bytes());
    let described = is(32, &0xABCD_5432u32.to_le_bytes());
    let (Some(version), Some(project)) = (bytes.get(48..80), bytes.get(80..112)) else {
        return Err(ImageError::NotMosaic);
    };
    if !esp32s3 || !described || text(project) != PROJECT {
        return Err(ImageError::NotMosaic);
    }
    if size < 2 * SECTOR || !size.is_multiple_of(SECTOR) || !is(size - SECTOR, &[0xE7, 0x02]) {
        return Err(ImageError::NotSigned);
    }
    let version = text(version);
    let number = version.parse::<i32>().ok();
    // Written as the device writes it: no sign, no leading zeros
    let Some(number) = number.filter(|n| *n > 0 && n.to_string() == version) else {
        return Err(ImageError::NotARelease(version));
    };
    Ok(Image {
        version: number,
        size: i32::try_from(size).map_err(|_| too_large)?,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    })
}

/// What publishing an image did.
#[derive(Debug, PartialEq, Eq)]
pub enum Published {
    Yes,
    /// This very image was published before.
    Unchanged,
    /// There is this version with other contents, or a newer one. Devices only go forwards.
    Refused {
        newest: i32,
    },
}

/// Uploads an image and makes it the version devices are offered. `latest.json` follows over the bus.
pub async fn publish(state: &AppState, image: Image, notes: &str) -> anyhow::Result<Published> {
    anyhow::ensure!(
        state.config.storage_on(),
        "there is no bucket: set mosaic.storage"
    );
    let max = state.config.limits.firmware.notes_bytes;
    anyhow::ensure!(notes.len() <= max, "the notes are longer than {max} bytes");
    let mut tx = state.db.begin().await?;
    sqlx::query!("SELECT pg_advisory_xact_lock(hashtext('mosaic.firmware'))")
        .execute(&mut *tx)
        .await?;
    // Withdrawn ones count: some devices run them, and only a higher version repairs those
    let newest = sqlx::query!("SELECT version, sha256 FROM firmware ORDER BY version DESC LIMIT 1")
        .fetch_optional(&mut *tx)
        .await?;
    if let Some(newest) = newest.filter(|n| n.version >= image.version) {
        return Ok(
            if newest.version == image.version && newest.sha256 == image.sha256 {
                Published::Unchanged
            } else {
                Published::Refused {
                    newest: newest.version,
                }
            },
        );
    }
    // Before the row, so that nobody is sent to an image that is not there
    let key = state.config.firmware_key(image.version);
    state
        .bucket
        .put(
            &key,
            image.bytes,
            "application/octet-stream",
            CACHE_IMMUTABLE,
        )
        .await?;
    sqlx::query!(
        "INSERT INTO firmware (version, size, sha256, notes) VALUES ($1, $2, $3, $4)",
        image.version,
        image.size,
        &image.sha256[..],
        notes
    )
    .execute(&mut *tx)
    .await?;
    events::firmware(&state.bus, &mut tx, "published", image.version).await?;
    tx.commit().await?;
    tracing::info!(version = image.version, "firmware published");
    Ok(Published::Yes)
}

/// Stops offering a version. Devices that run it keep it until there is a higher one. `false` if it is not offered.
pub async fn withdraw(state: &AppState, version: i32) -> anyhow::Result<bool> {
    let mut tx = state.db.begin().await?;
    let found = sqlx::query!(
        "UPDATE firmware SET withdrawn_at = now() WHERE version = $1 AND withdrawn_at IS NULL",
        version
    )
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if found {
        events::firmware(&state.bus, &mut tx, "withdrawn", version).await?;
        tx.commit().await?;
        tracing::info!(version, "firmware withdrawn");
    }
    Ok(found)
}

#[derive(Debug)]
pub struct Release {
    pub version: i32,
    pub size: i32,
    pub notes: String,
    pub published_at: OffsetDateTime,
    pub withdrawn: bool,
}

/// All versions, the newest first.
pub async fn releases(db: &PgPool) -> Result<Vec<Release>, sqlx::Error> {
    sqlx::query_as!(
        Release,
        "SELECT version, size, notes, published_at, withdrawn_at IS NOT NULL AS \"withdrawn!\"
         FROM firmware ORDER BY version DESC"
    )
    .fetch_all(db)
    .await
}

/// `latest.json`: what a device needs to decide, and to download.
#[derive(Debug, Serialize)]
pub struct Latest {
    pub version: i32,
    /// A URL, or a path on the address the device knows the platform by.
    pub url: String,
    pub size: i32,
    pub sha256: String,
    pub notes: String,
}

/// The version devices are offered now, if there is one.
pub async fn latest(
    config: &Config,
    db: impl sqlx::PgExecutor<'_>,
) -> Result<Option<Latest>, sqlx::Error> {
    let row = sqlx::query!(
        "SELECT version, size, encode(sha256, 'hex') AS \"sha256!\", notes
         FROM firmware WHERE withdrawn_at IS NULL ORDER BY version DESC LIMIT 1"
    )
    .fetch_optional(db)
    .await?;
    Ok(row.map(|r| Latest {
        version: r.version,
        url: config.device_url(&config.firmware_key(r.version)),
        size: r.size,
        sha256: r.sha256,
        notes: r.notes,
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn image(version: &str) -> Vec<u8> {
        let mut image = vec![0; 3 * SECTOR];
        image[0] = 0xE9;
        image[12] = 9;
        image[32..36].copy_from_slice(&0xABCD_5432u32.to_le_bytes());
        image[48..48 + version.len()].copy_from_slice(version.as_bytes());
        image[80..86].copy_from_slice(b"mosaic");
        image[2 * SECTOR..2 * SECTOR + 2].copy_from_slice(&[0xE7, 0x02]);
        image
    }

    fn limits() -> FirmwareLimits {
        Config::defaults().unwrap().limits.firmware
    }

    #[test]
    fn a_signed_release_is_read() {
        let read = check(image("19"), &limits()).unwrap();
        assert_eq!((read.version, read.size), (19, 12_288));
    }

    #[test]
    fn everything_else_is_refused() {
        for version in ["19-dev", "v0.1.5-91-g9a695ef", "0", "-3", "+3", "019", ""] {
            assert_eq!(
                check(image(version), &limits()).unwrap_err(),
                ImageError::NotARelease(version.into())
            );
        }
        let broken = |change: fn(&mut Vec<u8>)| {
            let mut image = image("19");
            change(&mut image);
            check(image, &limits()).unwrap_err()
        };
        assert_eq!(broken(|i| i.truncate(2 * SECTOR)), ImageError::NotSigned);
        assert_eq!(broken(|i| i.truncate(5000)), ImageError::NotSigned);
        assert_eq!(broken(|i| i[80] = b'x'), ImageError::NotMosaic);
        assert_eq!(broken(|i| i[12] = 5), ImageError::NotMosaic);
        assert_eq!(broken(|i| i.clear()), ImageError::NotMosaic);
        let max = limits().image_bytes;
        let size = max + 1;
        assert_eq!(
            check(vec![0; size], &limits()).unwrap_err(),
            ImageError::TooLarge { size, max }
        );
    }
}

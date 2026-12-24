//! Versions of the device's system (mosaic/docs/firmware.md), against a real Postgres and MinIO.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{World, mosaic};
use media::storage::ObjectStore;
use mosaic::{
    MIGRATOR,
    firmware::{self, Image, Published},
    jobs,
};
use serde_json::{Value, json};
use sqlx::PgPool;

/// An image as `./dev build os release` makes it, as far as the server looks; `fill` is its contents.
fn image(w: &World, version: i32, fill: u8) -> Image {
    let mut image = vec![fill; 3 * 4096];
    image[0] = 0xE9;
    image[12..14].copy_from_slice(&[9, 0]);
    image[32..36].copy_from_slice(&0xABCD_5432u32.to_le_bytes());
    image[48..112].fill(0);
    let text = version.to_string();
    image[48..48 + text.len()].copy_from_slice(text.as_bytes());
    image[80..86].copy_from_slice(b"mosaic");
    image[8192..8194].copy_from_slice(&[0xE7, 0x02]);
    firmware::check(image, &w.state.config.limits.firmware).unwrap()
}

async fn latest(w: &World) -> Option<Value> {
    let key = w.state.config.latest_firmware_key();
    let json = w.state.bucket.get(&key).await.unwrap();
    json.map(|b| serde_json::from_slice(&b).unwrap())
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn versions_only_go_up_and_the_bucket_follows(db: PgPool) {
    let w = World::new(db).await;
    let bus = jobs::build(&w.state).await.unwrap();
    let publish = async |image, notes| firmware::publish(&w.state, image, notes).await.unwrap();

    assert_eq!(publish(image(&w, 19, 1), "The first").await, Published::Yes);
    bus.drain().await.unwrap();
    let offered = latest(&w).await.unwrap();
    assert_eq!(
        (&offered["version"], &offered["size"], &offered["notes"]),
        (&json!(19), &json!(12288), &json!("The first"))
    );
    assert_eq!(offered["sha256"].as_str().unwrap().len(), 64);
    let key = w.state.config.firmware_key(19);
    assert_eq!(offered["url"], format!("/cdn/{key}"));
    let stored = w.state.bucket.get(&key).await.unwrap().unwrap();
    assert_eq!(stored, image(&w, 19, 1).bytes);

    // The same again does nothing. Other contents and older versions are refused, and change nothing.
    assert_eq!(publish(image(&w, 19, 1), "").await, Published::Unchanged);
    for refused in [image(&w, 19, 2), image(&w, 18, 1)] {
        assert_eq!(
            publish(refused, "").await,
            Published::Refused { newest: 19 }
        );
    }
    assert_eq!(w.state.bucket.get(&key).await.unwrap().unwrap(), stored);

    // Withdrawing goes back to the one before, but its number is used up.
    assert_eq!(publish(image(&w, 23, 3), "").await, Published::Yes);
    bus.drain().await.unwrap();
    assert_eq!(latest(&w).await.unwrap()["version"], 23);
    assert!(firmware::withdraw(&w.state, 23).await.unwrap());
    assert!(!firmware::withdraw(&w.state, 23).await.unwrap());
    assert!(!firmware::withdraw(&w.state, 7).await.unwrap());
    bus.drain().await.unwrap();
    assert_eq!(latest(&w).await.unwrap()["version"], 19);
    assert_eq!(
        publish(image(&w, 22, 4), "").await,
        Published::Refused { newest: 23 }
    );

    // Nothing is offered when all are withdrawn; the list keeps everything.
    assert!(firmware::withdraw(&w.state, 19).await.unwrap());
    bus.drain().await.unwrap();
    assert_eq!(latest(&w).await, None);
    let releases = firmware::releases(&w.db).await.unwrap();
    let listed: Vec<_> = releases.iter().map(|r| (r.version, r.withdrawn)).collect();
    assert_eq!(listed, [(23, true), (19, true)]);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn a_device_is_told_where_to_look(db: PgPool) {
    let w = World::new(db).await;
    let (_, body) = w.register(&mosaic("c49e7e1d9d98", 'a')).await;
    let key = w.state.config.latest_firmware_key();
    assert_eq!(body["firmware"], format!("/cdn/{key}"));
}

//! Snapshot tests (`insta`) of every screen builder for representative viewers
//! (`docs/12-server-driven-ui.md` §12, §14). Each document is also validated against the server's
//! policy and adapted for both a full-capability and a baseline client.
#![allow(clippy::unwrap_used)]

use baldosa_ui::{Capabilities, Screen};
use time::macros::datetime;
use uuid::Uuid;

use super::{
    UiCtx,
    screens::{gallery, me, sign_in, tile},
    theme, update_required_screen,
};
use crate::{
    app::AppState,
    auth::SessionUser,
    config::Config,
    repo::{chunks::PublicTile, sessions::SessionSummary, tiles::Occupant, users::Role},
};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0000 | n)
}

fn user(role: Role) -> SessionUser {
    SessionUser {
        session_id: id(100),
        user_id: id(1),
        email: "ana@example.com".into(),
        display_name: "Ana Pérez".into(),
        avatar_url: Some("https://lh3.googleusercontent.com/a/ana".into()),
        role,
        expires_at: datetime!(2026-12-30 10:00 UTC),
    }
}

fn config() -> Config {
    Config::defaults().unwrap()
}

/// Validates `s` as served (full capabilities) and as a baseline client gets it.
fn checked(s: Screen) -> Screen {
    let policy = super::policy(&config());
    s.validate(&policy).unwrap();
    s.clone()
        .for_client(&Capabilities::baseline())
        .validate(&policy)
        .unwrap();
    s.for_client(&Capabilities::full())
}

/// A `UiCtx` without a database (builders under test here are pure).
fn ctx(viewer: Option<SessionUser>) -> UiCtx {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused@localhost/unused")
        .unwrap();
    UiCtx {
        state: AppState::new(pool, config()),
        caps: Capabilities::full(),
        viewer,
    }
}

#[test]
fn me_member() {
    let sessions = vec![
        SessionSummary {
            id: id(100),
            client: "web".into(),
            created_at: datetime!(2026-11-01 09:00 UTC),
            last_seen_at: datetime!(2026-11-30 09:00 UTC),
        },
        SessionSummary {
            id: id(101),
            client: "ios".into(),
            created_at: datetime!(2026-10-01 09:00 UTC),
            last_seen_at: datetime!(2026-11-20 18:30 UTC),
        },
    ];
    insta::assert_json_snapshot!(checked(me::screen(
        &config(),
        &user(Role::Member),
        &sessions
    )));
}

#[test]
fn me_admin() {
    let sessions = vec![SessionSummary {
        id: id(100),
        client: "web".into(),
        created_at: datetime!(2026-11-01 09:00 UTC),
        last_seen_at: datetime!(2026-11-30 09:00 UTC),
    }];
    insta::assert_json_snapshot!(checked(me::screen(
        &config(),
        &user(Role::Admin),
        &sessions
    )));
}

#[tokio::test]
async fn sign_in_visitor_with_then() {
    insta::assert_json_snapshot!(checked(sign_in::screen(&ctx(None), Some("/rent/3/-4"))));
}

#[tokio::test]
async fn sign_in_visitor_baseline_gets_the_fallback() {
    let s = sign_in::screen(&ctx(None), None);
    insta::assert_json_snapshot!(s.for_client(&Capabilities::baseline()));
}

#[tokio::test]
async fn sign_in_member() {
    insta::assert_json_snapshot!(checked(sign_in::screen(
        &ctx(Some(user(Role::Member))),
        None
    )));
}

fn occupant(owner: Uuid) -> Option<Occupant> {
    Some(Occupant {
        listing_id: id(500),
        owner_id: owner,
    })
}

#[test]
fn tile_actions_empty_visitor() {
    insta::assert_json_snapshot!(checked(tile::actions_screen(3, -4, None, None)));
}

#[test]
fn tile_actions_empty_member() {
    let u = user(Role::Member);
    insta::assert_json_snapshot!(checked(tile::actions_screen(3, -4, None, Some(&u))));
}

#[test]
fn tile_actions_occupied_visitor() {
    insta::assert_json_snapshot!(checked(tile::actions_screen(3, -4, occupant(id(2)), None)));
}

#[test]
fn tile_actions_occupied_member() {
    let u = user(Role::Member);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(id(2)),
        Some(&u)
    )));
}

#[test]
fn tile_actions_owner() {
    let u = user(Role::Member);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(u.user_id),
        Some(&u)
    )));
}

#[test]
fn tile_actions_admin() {
    let u = user(Role::Admin);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(id(2)),
        Some(&u)
    )));
}

#[test]
fn tile_actions_admin_owner() {
    let u = user(Role::Admin);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(u.user_id),
        Some(&u)
    )));
}

fn public_tile() -> PublicTile {
    PublicTile {
        x: 3,
        y: -4,
        listing_id: id(500),
        rev: 5,
        published_rev: None,
        title: "Ana's bakery".into(),
        description: "Sourdough every Saturday.".into(),
        link_url: Some("https://www.example.org/bakery".into()),
        contact: Some("hello@example.org".into()),
        accent: "#3B82F6".into(),
        tile_image_id: id(900),
        image_ids: vec![id(900), id(901), id(902)],
        owner_display_name: "Ana Pérez".into(),
        owner_avatar_url: Some("https://lh3.googleusercontent.com/a/ana".into()),
        rented_until: Some(datetime!(2026-12-28 00:00 UTC)),
    }
}

/// The published sheet must be baseline-only: what a 1.0 client with no islands gets is the same.
fn public_checked(s: Screen) -> Screen {
    let policy = super::policy(&config());
    s.validate(&policy).unwrap();
    assert_eq!(s.clone().for_client(&Capabilities::baseline()), s);
    assert!(s.walk().iter().all(|c| c.is_core()));
    s
}

#[test]
fn public_sheet_production() {
    let mut c = config();
    c.public.cdn_base_url = "https://baldosa-cdn.ehsandar.dev".into();
    c.public.web_base_url = "https://baldosa.ehsandar.dev".into();
    let s = tile::public_sheet(&public_tile(), &tile::SheetUrls::from(&c));
    insta::assert_json_snapshot!(public_checked(s));
}

#[test]
fn public_sheet_minimal_local() {
    // Local: http CDN (MinIO) and web app, so no share button; no optional fields.
    let mut t = public_tile();
    t.description = String::new();
    t.link_url = None;
    t.contact = Some("@ana on the corner".into());
    t.owner_avatar_url = None;
    t.rented_until = None;
    t.image_ids.truncate(1);
    let s = tile::public_sheet(&t, &tile::SheetUrls::from(&config()));
    insta::assert_json_snapshot!(public_checked(s));
}

#[test]
fn update_required_web() {
    let mut c = config();
    c.public.web_base_url = "https://baldosa.ehsandar.dev".into();
    let caps = Capabilities::from_headers(None, None, Some("web/0.1.0")).unwrap();
    insta::assert_json_snapshot!(checked(update_required_screen(&c, &caps)));
}

#[test]
fn gallery_index_lists_every_screen_fixture() {
    let s = checked(gallery::index());
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains("/dev/gallery/component.text"));
    assert!(json.contains("/dev/gallery/screen.public_tile"));
    assert!(
        !json.contains("compat."),
        "non-conforming fixtures are not served"
    );
}

#[test]
fn theme_document() {
    insta::assert_json_snapshot!(theme::theme());
}

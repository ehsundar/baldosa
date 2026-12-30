//! Snapshot tests (`insta`) of every screen builder for representative viewers
//! (`bui/docs/server-driven-ui.md` §12, §14). Each document is also validated against the server's
//! policy and adapted for both a full-capability and a baseline client.
#![allow(clippy::unwrap_used)]

use bui::{Capabilities, Screen};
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
    repo::{chunks::PublicTile, tiles::Occupant},
};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0000 | n)
}

/// Ana, a member, or (`admin`) with the platform permissions of an admin (ADR-0037).
fn user(admin: bool) -> SessionUser {
    let permissions = if admin {
        bui_server::permissions::Permissions::new(["tiles.*"])
    } else {
        bui_server::permissions::Permissions::new([
            "tiles.session.revoke_all",
            "tiles.rental.*",
            "tiles.listing.report",
            "tiles.media.upload",
            "tiles.content.document.*",
        ])
    };
    SessionUser {
        session_id: id(100),
        user_id: id(1),
        email: "ana@example.com".into(),
        display_name: "Ana Pérez".into(),
        avatar_url: Some("https://lh3.googleusercontent.com/a/ana".into()),
        permissions,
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
        state: AppState::new(pool, config()).unwrap(),
        caps: Capabilities::full(),
        viewer,
        idempotency_key: None,
        client_ip: None,
    }
}

#[test]
fn me_member() {
    insta::assert_json_snapshot!(checked(me::screen(
        &config(),
        &user(false),
        Some(30),
        false
    )));
}

#[test]
fn me_admin() {
    insta::assert_json_snapshot!(checked(me::screen(&config(), &user(true), None, true)));
}

#[test]
fn me_delete() {
    insta::assert_json_snapshot!(checked(me::delete_screen(me::Losses {
        tiles: 2,
        saved_pictures: true,
        coins: Some(30),
    })));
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
    insta::assert_json_snapshot!(checked(sign_in::screen(&ctx(Some(user(false))), None)));
}

fn occupant(owner: Uuid) -> Option<Occupant> {
    Some(Occupant {
        listing_id: id(500),
        owner_id: owner,
    })
}

#[test]
fn tile_actions_empty_visitor() {
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        None,
        None,
        None,
        Some(30),
        None
    )));
}

#[test]
fn tile_actions_empty_newcomer() {
    let u = user(false);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        None,
        Some(&u),
        Some(tile::Newcomer::Picture),
        Some(30),
        None
    )));
}

#[test]
fn tile_actions_empty_member() {
    let u = user(false);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        None,
        Some(&u),
        None,
        Some(30),
        None
    )));
}

#[test]
fn tile_actions_occupied_visitor() {
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(id(2)),
        None,
        None,
        None,
        None
    )));
}

#[test]
fn tile_actions_occupied_member() {
    let u = user(false);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(id(2)),
        Some(&u),
        None,
        None,
        None
    )));
}

#[test]
fn tile_actions_owner() {
    let u = user(false);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(u.user_id),
        Some(&u),
        None,
        None,
        None
    )));
}

#[test]
fn tile_actions_admin() {
    let u = user(true);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(id(2)),
        Some(&u),
        None,
        None,
        None
    )));
}

#[test]
fn tile_actions_admin_owner() {
    let u = user(true);
    insta::assert_json_snapshot!(checked(tile::actions_screen(
        3,
        -4,
        occupant(u.user_id),
        Some(&u),
        None,
        None,
        None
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
    c.public.cdn_base_url = "https://cdn.baldosa.app".into();
    c.public.web_base_url = "https://baldosa.app/tiles".into();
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
    c.public.web_base_url = "https://baldosa.app/tiles".into();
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

// --- M3: wallet and admin screens -----------------------------------------------------------------

mod coins {
    #![allow(clippy::unwrap_used)]

    use time::macros::datetime;

    use tiles_core::passes::PassKind;

    use super::{checked, config, id};
    use crate::{
        passes::PassBalance,
        repo::{audit::Entry, members::UserSummary},
        ui::screens::{
            admin::{self, audit, users},
            wallet,
        },
    };

    fn held() -> Vec<PassBalance> {
        vec![
            PassBalance {
                kind: PassKind::Tile,
                days: 30,
                available: 2,
            },
            PassBalance {
                kind: PassKind::Renewal,
                days: 7,
                available: 1,
            },
        ]
    }

    #[test]
    fn wallet_with_passes_on_the_web() {
        let mut c = config();
        c.store.offer_passes = true;
        c.public.web_base_url = "https://baldosa.app/tiles".into();
        let web = bui::Capabilities::from_headers(None, None, Some("web/1.0.0")).unwrap();
        let ios = bui::Capabilities::from_headers(None, None, Some("ios/1.0.0")).unwrap();
        let buy = wallet::buy_passes_url(&c, &web, "/wallet");
        assert_eq!(
            buy.as_deref(),
            Some("https://baldosa.app/store/plans/tiles-passes?return=/tiles/wallet")
        );
        let url = wallet::store_wallet_url(&c, &web);
        assert_eq!(url.as_deref(), Some("https://baldosa.app/store/wallet"));
        assert_eq!(wallet::store_wallet_url(&c, &ios), None);
        let held = held();
        insta::assert_json_snapshot!(checked(wallet::screen(
            Some(525),
            &wallet::Passes {
                held: &held,
                buy: buy.as_deref(),
            },
            url.as_deref(),
        )));
    }

    #[test]
    fn wallet_unavailable_on_ios() {
        insta::assert_json_snapshot!(checked(wallet::screen(
            None,
            &wallet::Passes::default(),
            None,
        )));
    }

    #[test]
    fn wallet_empty_on_the_web() {
        let mut c = config();
        c.public.web_base_url = "https://baldosa.app/tiles".into();
        let web = bui::Capabilities::from_headers(None, None, Some("web/1.0.0")).unwrap();
        insta::assert_json_snapshot!(checked(wallet::screen(
            Some(0),
            &wallet::Passes::default(),
            wallet::store_wallet_url(&c, &web).as_deref(),
        )));
    }

    #[test]
    fn admin_wallet_attention() {
        let open = vec![crate::repo::wallet::AttentionRow {
            id: 7,
            hold_id: id(70),
            reason: "hold_released".into(),
            detail: "the store released the hold before the capture".into(),
            created_at: datetime!(2026-12-12 10:00 UTC),
            resolved_at: None,
            user_id: id(1),
            rental_id: id(2),
            amount: 70,
            purpose: "rent".into(),
        }];
        let counts = vec![("captured".to_owned(), 12), ("lost".to_owned(), 1)];
        insta::assert_json_snapshot!(checked(admin::wallet::screen(&counts, &open, &[])));
        insta::assert_json_snapshot!(
            "admin_wallet_empty",
            checked(admin::wallet::screen(&[], &[], &[]))
        );
        // A misconfigured store wallet is listed for the admin (and nothing else on the screen moves).
        let problems = vec!["store.secret must be a random secret".to_owned()];
        let s = checked(admin::wallet::screen(&[], &[], &problems));
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("Configuration problems"));
        assert!(json.contains("store.secret must be a random secret"));
    }

    #[test]
    fn buy_passes_is_for_https_web_clients_only() {
        let mut c = config();
        let web = bui::Capabilities::from_headers(None, None, Some("web/1.0.0")).unwrap();
        let ios = bui::Capabilities::from_headers(None, None, Some("ios/1.0.0")).unwrap();
        c.public.web_base_url = "https://x.example".into();
        // Off by default: the store sells nothing for now.
        assert_eq!(wallet::buy_passes_url(&c, &web, "/wallet"), None);
        c.store.offer_passes = true;
        // Local web app over http: BUI opens https URLs only.
        c.public.web_base_url = "http://localhost:8000".into();
        assert_eq!(wallet::buy_passes_url(&c, &web, "/wallet"), None);
        c.public.web_base_url = "https://x.example".into();
        assert_eq!(
            wallet::buy_passes_url(&c, &web, "/wallet").as_deref(),
            Some("https://x.example/store/plans/tiles-passes?return=/wallet")
        );
        assert_eq!(wallet::buy_passes_url(&c, &ios, "/wallet"), None);
        assert_eq!(
            wallet::buy_passes_url(&c, &bui::Capabilities::full(), "/wallet"),
            None
        );
        // An iOS member with passes still sees them, without the buy button.
        let held = held();
        let s = wallet::screen(
            Some(0),
            &wallet::Passes {
                held: &held,
                buy: wallet::buy_passes_url(&c, &ios, "/wallet").as_deref(),
            },
            wallet::store_wallet_url(&c, &ios).as_deref(),
        );
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("Your passes") && !json.contains("Buy passes"));
    }

    fn ana(active: bool) -> UserSummary {
        UserSummary {
            id: id(1),
            email: "ana@example.com".into(),
            display_name: "Ana Pérez".into(),
            active,
            platform_suspended: false,
            created_at: datetime!(2026-11-01 09:00 UTC),
        }
    }

    #[test]
    fn admin_users_search() {
        let boss = UserSummary {
            id: id(2),
            email: "boss@example.com".into(),
            display_name: "Boss".into(),
            platform_suspended: true,
            ..ana(true)
        };
        let rows = [ana(true), ana(false), boss];
        insta::assert_json_snapshot!(checked(users::list_screen(
            &config(),
            "a p",
            None,
            &rows,
            Some(format!("/admin/users?q=a%20p&before={}", id(2)))
        )));
    }

    #[test]
    fn admin_users_empty() {
        insta::assert_json_snapshot!(checked(users::list_screen(&config(), "", None, &[], None)));
    }

    #[test]
    fn admin_user_member() {
        insta::assert_json_snapshot!(checked(users::detail_screen(
            &config(),
            &ana(true),
            Some(525),
            &held(),
            false
        )));
    }

    #[test]
    fn admin_user_suspended() {
        insta::assert_json_snapshot!(checked(users::detail_screen(
            &config(),
            &ana(false),
            None,
            &[],
            false
        )));
    }

    #[test]
    fn admin_user_self() {
        let me = ana(true);
        insta::assert_json_snapshot!(checked(users::detail_screen(
            &config(),
            &me,
            Some(0),
            &[],
            true
        )));
    }

    #[test]
    fn admin_audit() {
        let entry = |n: i64, actor: Option<&str>, action: &str, details: serde_json::Value| Entry {
            id: n,
            actor_id: actor.map(|_| id(2)),
            actor_name: actor.map(Into::into),
            action: action.into(),
            details,
            created_at: datetime!(2026-11-30 10:00 UTC),
        };
        let rows = [
            entry(
                5,
                Some("Boss"),
                "user.suspend",
                serde_json::json!({ "user_id": id(1), "email": "ana@example.com" }),
            ),
            entry(
                4,
                Some("Boss"),
                "listing.hide",
                serde_json::json!({ "owner_id": id(1), "title": "Bakery in Lisbon" }),
            ),
            entry(
                3,
                None,
                "wallet.capture_failed",
                serde_json::json!({ "user_id": id(1), "hold_id": id(70) }),
            ),
            entry(
                2,
                Some("Boss"),
                "grant",
                serde_json::json!({ "user_id": id(1), "email": "ana@example.com", "amount": 200, "memo": "Welcome, Ana!" }),
            ),
            entry(
                1,
                None,
                "user.reactivate",
                serde_json::json!({ "user_id": id(1), "email": "ana@example.com" }),
            ),
        ];
        insta::assert_json_snapshot!(checked(audit::screen(
            None,
            &rows,
            Some("/admin/audit?before=1".into())
        )));
    }

    #[test]
    fn admin_audit_empty() {
        insta::assert_json_snapshot!(checked(audit::screen(None, &[], None)));
    }
}

// --- M4: rentals, listings, reports and the world ---------------------------------------------------

mod rentals {
    #![allow(clippy::unwrap_used)]

    use tiles_core::{
        grid::WorldBounds,
        passes::PassKind,
        rentals::{Availability, Phase},
    };
    use time::macros::datetime;

    use super::{checked, config, id};
    use crate::{
        passes::PassBalance,
        repo::{
            listings::{Lit, OwnListing},
            rentals::{MyTile, Rental},
            reports::Report,
        },
        ui::screens::{
            admin::{reports, so_far, today, world},
            first_tile, my_tiles, rent, report, tile,
        },
    };

    const NOW: time::OffsetDateTime = datetime!(2026-12-01 12:00 UTC);

    fn rental(listing: bool) -> Rental {
        Rental {
            id: id(700),
            x: 3,
            y: -4,
            renter_id: id(1),
            listing_id: listing.then(|| id(500)),
            start: datetime!(2026-11-01 12:00 UTC),
            end: datetime!(2026-12-28 12:00 UTC),
            blocked_until: datetime!(2026-12-31 12:00 UTC),
            status: "active".into(),
            price_paid: 570,
            paused_at: None,
            pause_secs: None,
        }
    }

    fn view(availability: Availability, rental: Option<Rental>, balance: i64) -> rent::RentView {
        rent::RentView {
            x: 3,
            y: -4,
            availability,
            rental,
            paused: false,
            balance: Some(balance),
            archived: vec![
                OwnListing {
                    id: id(501),
                    title: "Old studio".into(),
                    moderation: "visible".into(),
                    tile_image_id: Some(id(601)),
                    accent: Some("#2F9E44".into()),
                },
                OwnListing {
                    id: id(502),
                    title: "Choir".into(),
                    moderation: "hidden".into(),
                    tile_image_id: None,
                    accent: None,
                },
            ],
            chosen: None,
            passes: Vec::new(),
            now: NOW,
        }
    }

    fn pass(kind: PassKind, days: u32, available: u32) -> PassBalance {
        PassBalance {
            kind,
            days,
            available,
        }
    }

    fn first(ads: Vec<OwnListing>, balance: i64) -> first_tile::FirstTile {
        first_tile::FirstTile {
            x: 3,
            y: -4,
            balance: Some(balance),
            ads,
            now: NOW,
            first: true,
        }
    }

    #[test]
    fn first_tile_start() {
        let mut c = config();
        c.pricing.coins_per_day = 1;
        insta::assert_json_snapshot!(checked(first_tile::start(&c, &first(Vec::new(), 30))));
    }

    #[test]
    fn first_tile_start_with_a_picture_and_too_few_coins() {
        let mut c = config();
        c.pricing.coins_per_day = 1;
        let ads = view(Availability::Free, None, 0).archived;
        insta::assert_json_snapshot!(checked(first_tile::start(&c, &first(ads, 5))));
    }

    #[test]
    fn first_tile_confirm() {
        let mut c = config();
        c.pricing.coins_per_day = 1;
        let ads = view(Availability::Free, None, 0).archived;
        let ad = ads[0].clone();
        let v = first(ads, 30);
        insta::assert_json_snapshot!(checked(first_tile::confirm(
            &c,
            &v,
            &ad,
            "Leila Haddad",
            None,
            None
        )));
        let moved = first_tile::confirm(&c, &v, &ad, "Leila Haddad", Some((3, -5)), Some(30));
        insta::assert_json_snapshot!("first_tile_somebody_was_faster", checked(moved));
    }

    #[test]
    fn first_tile_with_too_few_coins_and_with_none() {
        let mut c = config();
        c.pricing.coins_per_day = 1;
        let ads = view(Availability::Free, None, 0).archived;
        let ad = ads[0].clone();
        let screen = |balance| {
            checked(first_tile::confirm(
                &c,
                &first(ads.clone(), balance),
                &ad,
                "Leila Haddad",
                None,
                None,
            ))
        };
        insta::assert_json_snapshot!("first_tile_not_quite_a_month", screen(12));
        insta::assert_json_snapshot!("first_tile_out_of_coins", screen(0));
    }

    #[test]
    fn a_later_tile_has_lengths_to_choose_from() {
        let mut c = config();
        c.pricing.coins_per_day = 1;
        let ads = view(Availability::Free, None, 0).archived;
        let ad = ads[0].clone();
        let mut v = first(ads, 40);
        v.first = false;
        insta::assert_json_snapshot!(checked(first_tile::confirm(&c, &v, &ad, "Ana", None, None)));
    }

    #[test]
    fn own_tile_in_the_sheet_and_held() {
        let mut u = super::user(false);
        u.user_id = id(1);
        let r = rental(true);
        insta::assert_json_snapshot!(
            "own_tile",
            checked(tile::actions_screen(
                3,
                -4,
                super::occupant(id(1)),
                Some(&u),
                None,
                None,
                Some((&r, NOW))
            ))
        );
        let held = checked(tile::held_screen(&r, Some(id(1)), r.end, 3));
        insta::assert_json_snapshot!("own_tile_held", held);
    }

    #[test]
    fn rent_free_tile_with_a_tile_pass_and_no_coins() {
        let mut v = view(Availability::Free, None, 0);
        v.archived.clear();
        // A renewal pass is not offered for a free tile.
        v.passes = vec![pass(PassKind::Tile, 14, 2), pass(PassKind::Renewal, 7, 1)];
        insta::assert_json_snapshot!(checked(rent::screen(&config(), &v)));
    }

    #[test]
    fn rent_free_tile_with_the_wallet_unavailable() {
        let mut v = view(Availability::Free, None, 0);
        v.balance = None;
        v.passes = vec![pass(PassKind::Tile, 14, 1)];
        let s = checked(rent::screen(&config(), &v));
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("Coins left after"), "{json}");
        assert!(!json.contains("out of coins"), "{json}");
        insta::assert_json_snapshot!(s);
    }

    #[test]
    fn rent_free_tile_with_tile_passes_of_two_lengths() {
        let mut v = view(Availability::Free, None, 1_200);
        // 90 days is beyond the paid-ahead cap: not offered.
        v.passes = vec![
            pass(PassKind::Tile, 14, 2),
            pass(PassKind::Tile, 30, 1),
            pass(PassKind::Tile, 90, 1),
        ];
        let s = checked(rent::screen(&config(), &v));
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("Use a tile pass\""), "{json}");
        assert!(!json.contains("90 days"));
        insta::assert_json_snapshot!(s);
    }

    #[test]
    fn rent_own_tile_with_a_renewal_pass() {
        let mut v = view(Availability::Yours(Phase::Active), Some(rental(true)), 900);
        // The rental resets on 2026-12-28; 60 more days would end beyond the paid-ahead cap.
        v.passes = vec![
            pass(PassKind::Tile, 30, 1),
            pass(PassKind::Renewal, 7, 3),
            pass(PassKind::Renewal, 60, 1),
        ];
        insta::assert_json_snapshot!(checked(rent::screen(&config(), &v)));
    }

    #[test]
    fn rent_free_tile() {
        insta::assert_json_snapshot!(checked(rent::screen(
            &config(),
            &view(Availability::Free, None, 1_200)
        )));
    }

    #[test]
    fn rent_free_tile_without_enough_coins() {
        let mut v = view(Availability::Free, None, 20);
        v.archived.clear();
        insta::assert_json_snapshot!(checked(rent::screen(&config(), &v)));
    }

    #[test]
    fn rent_own_tile_active() {
        insta::assert_json_snapshot!(checked(rent::screen(
            &config(),
            &view(Availability::Yours(Phase::Active), Some(rental(true)), 900)
        )));
    }

    #[test]
    fn rent_own_tile_in_grace() {
        let mut r = rental(false);
        r.end = datetime!(2026-11-30 12:00 UTC);
        r.blocked_until = datetime!(2026-12-03 12:00 UTC);
        r.status = "grace".into();
        let v = view(Availability::Yours(Phase::Grace), Some(r), 900);
        insta::assert_json_snapshot!(checked(rent::screen(&config(), &v)));
    }

    #[test]
    fn rent_taken_and_reserved() {
        let until = datetime!(2026-12-28 12:00 UTC).unix_timestamp();
        insta::assert_json_snapshot!(
            "rent_taken",
            checked(rent::screen(
                &config(),
                &view(Availability::Taken { until }, None, 0)
            ))
        );
        insta::assert_json_snapshot!(
            "rent_reserved",
            checked(rent::screen(
                &config(),
                &view(Availability::Reserved { until }, None, 0)
            ))
        );
    }

    #[test]
    fn report_listing() {
        insta::assert_json_snapshot!(checked(report::screen(&config(), id(500))));
    }

    #[test]
    fn my_tiles_with_rentals_and_archive() {
        let tiles = vec![
            MyTile {
                rental_id: id(700),
                x: 3,
                y: -4,
                end: datetime!(2026-12-28 12:00 UTC),
                blocked_until: datetime!(2026-12-31 12:00 UTC),
                listing_id: Some(id(500)),
                title: Some("Ana's bakery".into()),
                tile_image_id: Some(id(600)),
                accent: Some("#E8590C".into()),
                paused: false,
            },
            MyTile {
                rental_id: id(701),
                x: 0,
                y: 0,
                end: datetime!(2026-11-30 12:00 UTC),
                blocked_until: datetime!(2026-12-03 12:00 UTC),
                listing_id: None,
                title: None,
                tile_image_id: None,
                accent: None,
                paused: false,
            },
            MyTile {
                rental_id: id(702),
                x: 5,
                y: 6,
                end: datetime!(2026-12-28 12:00 UTC),
                blocked_until: datetime!(2026-12-31 12:00 UTC),
                listing_id: Some(id(503)),
                title: Some("Picture still processing".into()),
                tile_image_id: None,
                accent: Some("#1C7ED6".into()),
                paused: false,
            },
            MyTile {
                rental_id: id(703),
                x: 7,
                y: 8,
                end: datetime!(2027-03-28 12:00 UTC),
                blocked_until: datetime!(2027-03-31 12:00 UTC),
                listing_id: Some(id(504)),
                title: Some("Taken off by us".into()),
                tile_image_id: Some(id(604)),
                accent: None,
                paused: true,
            },
        ];
        let archived = vec![OwnListing {
            id: id(501),
            title: "Old studio".into(),
            moderation: "visible".into(),
            tile_image_id: Some(id(601)),
            accent: Some("#2F9E44".into()),
        }];
        insta::assert_json_snapshot!(checked(my_tiles::screen(
            &config(),
            &tiles,
            &archived,
            None,
            NOW
        )));
        // A day before the end the first one asks for its renter.
        let late = datetime!(2026-12-27 12:00 UTC);
        insta::assert_json_snapshot!(
            "my_tiles_comes_down_tomorrow",
            checked(my_tiles::screen(&config(), &tiles[..1], &[], None, late))
        );
    }

    #[test]
    fn my_tiles_empty() {
        let mut c = config();
        c.pricing.coins_per_day = 1;
        insta::assert_json_snapshot!(checked(my_tiles::screen(&c, &[], &[], Some(30), NOW)));
        insta::assert_json_snapshot!(
            "my_tiles_empty_without_coins",
            checked(my_tiles::screen(&c, &[], &[], Some(0), NOW))
        );
    }

    fn report_row(status: &str, moderation: &str) -> Report {
        Report {
            id: id(600),
            listing_id: id(500),
            listing_title: "Ana's bakery".into(),
            listing_moderation: moderation.into(),
            owner_id: id(1),
            owner_name: "Ana Pérez".into(),
            image_id: Some(id(700)),
            link_url: Some("https://bakery.example/".into()),
            up_since: Some(datetime!(2026-11-03 09:00 UTC)),
            first_tile: true,
            shown: moderation == "visible",
            kind: "scam".into(),
            reason: "The link goes to a spam site.".into(),
            status: status.into(),
            created_at: datetime!(2026-11-30 09:00 UTC),
            resolved_at: None,
        }
    }

    #[test]
    fn admin_today() {
        let now = datetime!(2027-03-29 09:00 UTC);
        insta::assert_json_snapshot!(checked(today::screen(
            &config(),
            &[report_row("open", "visible"), report_row("open", "hidden")],
            true,
            &[Lit {
                x: 3,
                y: -1,
                title: "Pots by Leila".into(),
                image_id: id(701),
            }],
            true,
            now,
        )));
        insta::assert_json_snapshot!(
            "admin_today_quiet",
            checked(today::screen(&config(), &[], false, &[], false, now))
        );
    }

    #[test]
    fn admin_so_far() {
        let since = datetime!(2027-03-13 09:00 UTC);
        insta::assert_json_snapshot!(checked(so_far::screen(&config(), id(2), Some(since), &[])));
    }

    #[test]
    fn admin_reports_queue() {
        insta::assert_json_snapshot!(checked(reports::list_screen(
            "/admin/reports",
            &[report_row("open", "visible")],
            Some(format!("/admin/reports?after={}", id(600)))
        )));
    }

    #[test]
    fn admin_reports_empty() {
        insta::assert_json_snapshot!(checked(reports::list_screen("/admin/reports", &[], None)));
    }

    #[test]
    fn admin_report_open() {
        insta::assert_json_snapshot!(checked(reports::detail_screen(
            &config(),
            &report_row("open", "visible")
        )));
    }

    #[test]
    fn admin_report_resolved_hidden() {
        let mut r = report_row("resolved", "hidden");
        r.resolved_at = Some(datetime!(2026-11-30 10:00 UTC));
        insta::assert_json_snapshot!(checked(reports::detail_screen(&config(), &r)));
    }

    #[test]
    fn admin_world_and_preview() {
        let before = WorldBounds::new(-8, 7, -8, 7).unwrap();
        let after = WorldBounds::new(-8, 15, -8, 11).unwrap();
        insta::assert_json_snapshot!("admin_world", checked(world::screen(&config(), before, 3)));
        insta::assert_json_snapshot!(
            "admin_world_preview",
            checked(world::preview_screen(before, after, [0, 4, 8, 0]))
        );
    }
}

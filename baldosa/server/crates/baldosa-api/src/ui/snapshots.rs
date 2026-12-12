//! Snapshot tests (`insta`) of every screen builder for representative viewers
//! (`docs/12-server-driven-ui.md` §12, §14). Each document is also validated against the server's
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
    repo::{chunks::PublicTile, tiles::Occupant, users::Role},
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
        permissions: bui_server::permissions::Permissions::new(["baldosa.*"]),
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
    insta::assert_json_snapshot!(checked(me::screen(&config(), &user(Role::Member))));
}

#[test]
fn me_admin() {
    insta::assert_json_snapshot!(checked(me::screen(&config(), &user(Role::Admin))));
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

// --- M3: wallet and admin screens -----------------------------------------------------------------

mod coins {
    #![allow(clippy::unwrap_used)]

    use time::macros::datetime;

    use baldosa_core::passes::PassKind;

    use super::{checked, config, id};
    use crate::{
        passes::PassBalance,
        repo::{
            audit::Entry,
            ledger::HistoryRow,
            users::{Role, UserSummary},
            vouchers::{Redemption, Voucher},
        },
        ui::screens::{
            admin::{self, audit, users, vouchers},
            wallet,
        },
    };

    fn history() -> Vec<HistoryRow> {
        let row =
            |posting_id, amount, kind: &str, memo: Option<&str>, code: Option<&str>| HistoryRow {
                posting_id,
                amount,
                kind: kind.into(),
                memo: memo.map(Into::into),
                created_at: datetime!(2026-11-30 10:00 UTC),
                voucher_code: code.map(Into::into),
            };
        vec![
            row(9, -70, "rent", None, None),
            row(7, 300, "voucher", None, Some("SOL-TEJA-4821")),
            row(5, 200, "grant", Some("Welcome, Ana!"), None),
            row(3, 25, "welcome", None, None),
            row(2, 70, "refund", Some("Tile removed"), None),
        ]
    }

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
    fn wallet_empty() {
        insta::assert_json_snapshot!(checked(wallet::screen(
            &config(),
            "/wallet",
            0,
            &wallet::Passes::default(),
            &[],
            None
        )));
    }

    #[test]
    fn wallet_with_history_and_next_page() {
        insta::assert_json_snapshot!(checked(wallet::screen(
            &config(),
            "/wallet",
            525,
            &wallet::Passes::default(),
            &history(),
            Some("/wallet?before=2".into())
        )));
    }

    #[test]
    fn wallet_with_passes_on_the_web() {
        let mut c = config();
        c.public.web_base_url = "https://ehsandar.dev/baldosa".into();
        let web = bui::Capabilities::from_headers(None, None, Some("web/1.0.0")).unwrap();
        let url = wallet::buy_passes_url(&c, &web, "/wallet");
        assert_eq!(
            url.as_deref(),
            Some("https://ehsandar.dev/store/plans/baldosa-tiles?return=/baldosa/wallet")
        );
        let held = held();
        insta::assert_json_snapshot!(checked(wallet::screen(
            &c,
            "/wallet",
            525,
            &wallet::Passes {
                held: &held,
                buy: url.as_deref(),
            },
            &[],
            None
        )));
    }

    #[test]
    fn wallet_from_the_store_on_the_web() {
        let mut c = config();
        c.public.web_base_url = "https://ehsandar.dev/baldosa".into();
        let web = bui::Capabilities::from_headers(None, None, Some("web/1.0.0")).unwrap();
        let ios = bui::Capabilities::from_headers(None, None, Some("ios/1.0.0")).unwrap();
        let url = wallet::store_wallet_url(&c, &web);
        assert_eq!(url.as_deref(), Some("https://ehsandar.dev/store/wallet"));
        assert_eq!(wallet::store_wallet_url(&c, &ios), None);
        let held = held();
        insta::assert_json_snapshot!(checked(wallet::store_screen(
            Some(525),
            &wallet::Passes {
                held: &held,
                buy: None,
            },
            url.as_deref(),
        )));
    }

    #[test]
    fn wallet_from_the_store_unavailable_on_ios() {
        insta::assert_json_snapshot!(checked(wallet::store_screen(
            None,
            &wallet::Passes::default(),
            None,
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
        insta::assert_json_snapshot!(checked(admin::wallet::screen(
            crate::config::WalletMode::Store,
            &counts,
            &open,
            &[]
        )));
        insta::assert_json_snapshot!(
            "admin_wallet_empty",
            checked(admin::wallet::screen(
                crate::config::WalletMode::Local,
                &[],
                &[],
                &[]
            ))
        );
        // A misconfigured store wallet is listed for the admin (and nothing else on the screen moves).
        let problems = vec!["store.secret must be a random secret".to_owned()];
        let s = checked(admin::wallet::screen(
            crate::config::WalletMode::Store,
            &[],
            &[],
            &problems,
        ));
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("Configuration problems"));
        assert!(json.contains("store.secret must be a random secret"));
    }

    #[test]
    fn buy_passes_is_for_https_web_clients_only() {
        let mut c = config();
        let web = bui::Capabilities::from_headers(None, None, Some("web/1.0.0")).unwrap();
        let ios = bui::Capabilities::from_headers(None, None, Some("ios/1.0.0")).unwrap();
        // Local web app over http: BUI opens https URLs only.
        assert_eq!(wallet::buy_passes_url(&c, &web, "/wallet"), None);
        c.public.web_base_url = "https://x.example".into();
        assert_eq!(
            wallet::buy_passes_url(&c, &web, "/wallet").as_deref(),
            Some("https://x.example/store/plans/baldosa-tiles?return=/wallet")
        );
        assert_eq!(wallet::buy_passes_url(&c, &ios, "/wallet"), None);
        assert_eq!(
            wallet::buy_passes_url(&c, &bui::Capabilities::full(), "/wallet"),
            None
        );
        // An iOS member with passes still sees them, without the buy button.
        let held = held();
        let s = wallet::screen(
            &c,
            "/wallet",
            0,
            &wallet::Passes {
                held: &held,
                buy: wallet::buy_passes_url(&c, &ios, "/wallet").as_deref(),
            },
            &[],
            None,
        );
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("Your passes") && !json.contains("Buy passes"));
    }

    #[test]
    fn admin_home() {
        insta::assert_json_snapshot!(checked(admin::home()));
    }

    fn ana(active: bool) -> UserSummary {
        UserSummary {
            id: id(1),
            email: "ana@example.com".into(),
            display_name: "Ana Pérez".into(),
            role: Role::Member,
            active,
            created_at: datetime!(2026-11-01 09:00 UTC),
        }
    }

    #[test]
    fn admin_users_search() {
        let boss = UserSummary {
            id: id(2),
            email: "boss@example.com".into(),
            display_name: "Boss".into(),
            role: Role::Admin,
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
            525,
            &held(),
            &history(),
            None,
            None,
            false
        )));
    }

    #[test]
    fn admin_user_suspended() {
        insta::assert_json_snapshot!(checked(users::detail_screen(
            &config(),
            &ana(false),
            0,
            &[],
            &[],
            None,
            None,
            false
        )));
    }

    #[test]
    fn admin_user_self() {
        let mut me = ana(true);
        me.role = Role::Admin;
        insta::assert_json_snapshot!(checked(users::detail_screen(
            &config(),
            &me,
            0,
            &[],
            &[],
            Some(5),
            None,
            true
        )));
    }

    fn voucher(n: u128, disabled: bool, redeemed: i32) -> Voucher {
        Voucher {
            id: id(300 + n),
            code: format!("SOL-TEJA-482{n}"),
            amount: 300,
            max_redemptions: 20,
            redeemed_count: redeemed,
            expires_at: Some(datetime!(2027-02-01 00:00 UTC)),
            disabled_at: disabled.then_some(datetime!(2026-11-30 12:00 UTC)),
            note: Some("Family".into()),
            created_at: datetime!(2026-11-29 09:00 UTC),
        }
    }

    const NOW: time::OffsetDateTime = datetime!(2026-11-30 12:00 UTC);

    #[test]
    fn admin_vouchers_list() {
        let mut expired = voucher(3, false, 0);
        expired.expires_at = Some(datetime!(2026-11-01 00:00 UTC));
        expired.note = None;
        let rows = [
            voucher(1, false, 3),
            voucher(2, true, 0),
            expired,
            voucher(4, false, 20),
        ];
        insta::assert_json_snapshot!(checked(vouchers::list_screen(
            None,
            &rows,
            Some(format!("/admin/vouchers?before={}", id(304))),
            NOW
        )));
    }

    #[test]
    fn admin_vouchers_empty() {
        insta::assert_json_snapshot!(checked(vouchers::list_screen(None, &[], None, NOW)));
    }

    #[test]
    fn admin_voucher_new() {
        insta::assert_json_snapshot!(checked(vouchers::new_screen(&config())));
    }

    #[test]
    fn admin_voucher_active_with_redemptions() {
        let r = Redemption {
            transfer_id: id(700),
            user_id: id(1),
            display_name: "Ana Pérez".into(),
            email: "ana@example.com".into(),
            created_at: datetime!(2026-11-30 10:00 UTC),
        };
        insta::assert_json_snapshot!(checked(vouchers::detail_screen(
            &voucher(1, false, 1),
            &[r],
            None,
            None,
            NOW
        )));
    }

    #[test]
    fn admin_voucher_disabled_never_expiring() {
        let mut v = voucher(2, true, 0);
        v.expires_at = None;
        v.note = None;
        insta::assert_json_snapshot!(checked(vouchers::detail_screen(&v, &[], None, None, NOW)));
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
                None,
                "voucher.disable",
                serde_json::json!({ "voucher_id": id(301), "code": "SOL-TEJA-4821" }),
            ),
            entry(
                3,
                Some("Boss"),
                "voucher.create",
                serde_json::json!({ "voucher_id": id(301), "code": "SOL-TEJA-4821" }),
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

    use baldosa_core::{
        grid::WorldBounds,
        passes::PassKind,
        rentals::{Availability, Phase},
    };
    use time::macros::datetime;

    use super::{checked, config, id};
    use crate::{
        passes::PassBalance,
        repo::{
            listings::{Listing, ListingImage, OwnListing},
            rentals::{MyTile, Rental},
            reports::Report,
        },
        ui::screens::{
            admin::{reports, world},
            listing::{self, EditorView},
            my_tiles, rent, report, tile,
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
            transfer_id: Some(id(800)),
        }
    }

    fn view(availability: Availability, rental: Option<Rental>, balance: i64) -> rent::RentView {
        rent::RentView {
            x: 3,
            y: -4,
            availability,
            rental,
            listing_title: Some("Ana's bakery".into()),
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
        assert!(json.contains("Unavailable right now"), "{json}");
        assert!(!json.contains("the shortest period costs"), "{json}");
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
        let mut v = view(Availability::Yours(Phase::Grace), Some(r), 900);
        v.listing_title = None;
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

    fn listing_row(moderation: &str) -> Listing {
        Listing {
            id: id(500),
            owner_id: id(1),
            title: "Ana's bakery".into(),
            description: "Sourdough every Saturday.".into(),
            link_url: Some("https://example.org/bakery".into()),
            contact: Some("hello@example.org".into()),
            accent_color: Some("#3B82F6".into()),
            moderation: moderation.into(),
            rev: 4,
        }
    }

    fn ready(n: u128) -> ListingImage {
        ListingImage {
            image_id: id(n),
            status: "ready".into(),
            accent_color: Some("#F59E0B".into()),
        }
    }

    #[test]
    fn listing_edit_new_for_a_rental() {
        insta::assert_json_snapshot!(checked(listing::screen(
            &config(),
            &EditorView {
                listing: None,
                images: Vec::new(),
                rental: Some(rental(false)),
                attach: true,
            }
        )));
    }

    #[test]
    fn listing_edit_existing() {
        insta::assert_json_snapshot!(checked(listing::screen(
            &config(),
            &EditorView {
                listing: Some(listing_row("visible")),
                images: vec![
                    ready(900),
                    ListingImage {
                        image_id: id(901),
                        status: "processing".into(),
                        accent_color: None,
                    },
                ],
                rental: Some(rental(true)),
                attach: false,
            }
        )));
    }

    #[test]
    fn listing_edit_hidden_archived() {
        insta::assert_json_snapshot!(checked(listing::screen(
            &config(),
            &EditorView {
                listing: Some(listing_row("hidden")),
                images: vec![ready(900)],
                rental: None,
                attach: false,
            }
        )));
    }

    #[test]
    fn listing_edit_baseline_client_gets_fallbacks() {
        let s = listing::screen(
            &config(),
            &EditorView {
                listing: Some(listing_row("visible")),
                images: vec![ready(900)],
                rental: None,
                attach: false,
            },
        );
        insta::assert_json_snapshot!(s.for_client(&bui::Capabilities::baseline()));
    }

    #[test]
    fn report_listing() {
        insta::assert_json_snapshot!(checked(report::screen(&config(), id(500), "Ana's bakery")));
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
            },
        ];
        let archived = vec![OwnListing {
            id: id(501),
            title: "Old studio".into(),
            moderation: "visible".into(),
            tile_image_id: Some(id(601)),
            accent: Some("#2F9E44".into()),
        }];
        let urls = tile::SheetUrls::from(&config());
        insta::assert_json_snapshot!(checked(my_tiles::screen(&urls, &tiles, &archived, NOW)));
    }

    #[test]
    fn my_tiles_empty() {
        let urls = tile::SheetUrls::from(&config());
        insta::assert_json_snapshot!(checked(my_tiles::screen(&urls, &[], &[], NOW)));
    }

    fn report_row(status: &str, moderation: &str) -> Report {
        Report {
            id: id(600),
            listing_id: id(500),
            listing_title: "Ana's bakery".into(),
            listing_moderation: moderation.into(),
            owner_id: id(1),
            owner_name: "Ana Pérez".into(),
            reporter_id: id(2),
            reporter_name: "Ben".into(),
            reason: "The link goes to a spam site.".into(),
            status: status.into(),
            created_at: datetime!(2026-11-30 09:00 UTC),
            resolved_at: None,
        }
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
        insta::assert_json_snapshot!(checked(reports::detail_screen(&report_row(
            "open", "visible"
        ))));
    }

    #[test]
    fn admin_report_resolved_hidden() {
        let mut r = report_row("resolved", "hidden");
        r.resolved_at = Some(datetime!(2026-11-30 10:00 UTC));
        insta::assert_json_snapshot!(checked(reports::detail_screen(&r)));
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

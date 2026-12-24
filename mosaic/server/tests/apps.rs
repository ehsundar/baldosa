//! The store, installs and the bucket (mosaic/docs/apps.md), against a real Postgres and MinIO.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::{Mosaic, World, mosaic};
use media::storage::ObjectStore;
use mosaic::{
    MIGRATOR,
    apps::{self, Build, Kind, Uploaded},
    jobs, package,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// The timer, as another version or with another name.
fn timer(world: &World, version: i32, name: &str) -> Build {
    let app = mosaic::builtin::ALL
        .iter()
        .find(|a| a.json.contains("\"id\": \"timer\""))
        .unwrap();
    let mut json: Value = serde_json::from_str(app.json).unwrap();
    json["version"] = json!(version);
    json["name"] = json!(name);
    package::check(
        &json.to_string(),
        app.icon,
        false,
        &world.state.config.limits.apps,
    )
    .unwrap()
    .try_into()
    .unwrap()
}

/// An app in C. Its signature is checked before the store sees it (`module`), so there is none here.
fn module(world: &World, id: &str, version: i32) -> Build {
    Build {
        id: id.into(),
        kind: Kind::C,
        api: 9,
        permissions: Vec::new(),
        package: format!("MAPP {id} {version}").into_bytes(),
        ..timer(world, version, "Game")
    }
}

/// Topics mosaic has published, in order, without those of `skip`.
async fn events(db: &PgPool, topic: &str) -> Vec<Value> {
    sqlx::query_scalar("SELECT payload FROM bus.messages WHERE topic = $1 ORDER BY id")
        .bind(topic)
        .fetch_all(db)
        .await
        .unwrap()
}

/// A request of the store on the device: its own header, and what the gateway adds for the person.
async fn store(
    w: &World,
    d: &Mosaic,
    user: Uuid,
    method: &str,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    w.send(
        Request::builder()
            .method(method)
            .uri(format!("/v1/device/ui{path}"))
            .header("x-mosaic-device", format!("{}:{}", d.hardware_id, d.secret))
            .header("x-mosaic-api", "2")
            .header("x-auth-user-id", user.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", "mosaic.store.*")
            .header("baldosa-ui", "1.0")
            .header("baldosa-client", "mosaic/1.0.0")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn sync(w: &World, d: &Mosaic, body: Value) -> Value {
    let (status, answer) = w.device(d, "POST", "/v1/device/apps", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["apps"].clone()
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn an_app_goes_from_the_store_to_the_device_and_away(db: PgPool) {
    let w = World::new(db).await;
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    apps::publish_builtin(&w.state).await.unwrap();

    // The store needs an owner.
    w.code(&d).await;
    let (status, body) = store(&w, &d, ana, "GET", "/screens/", json!({})).await;
    assert_eq!(
        (status, &body["error"]["code"]),
        (StatusCode::CONFLICT, &json!("not_paired"))
    );
    let route = w.pair(ana, &d).await;

    // It offers what can be installed, not the system's own apps.
    let (status, home) = store(&w, &d, ana, "GET", "/screens/", json!({})).await;
    let home = home.to_string();
    assert_eq!(status, StatusCode::OK);
    assert!(
        home.contains("Timer") && !home.contains("Settings") && !home.contains("Installed"),
        "{home}"
    );
    let (status, _) = store(&w, &d, ana, "GET", "/screens/apps/settings", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, page) = store(&w, &d, ana, "GET", "/screens/apps/timer", json!({})).await;
    assert!(page.to_string().contains("store.install"), "{page}");

    // Getting it twice is getting it once, and the device is told to fetch it.
    for _ in 0..2 {
        let (_, r) = store(
            &w,
            &d,
            ana,
            "POST",
            "/actions/store.install",
            json!({ "app": "timer" }),
        )
        .await;
        assert_eq!(r["status"], "ok", "{r}");
        assert_eq!(r["then"]["action_id"], "system.apps.install");
        assert_eq!(r["then"]["params"]["id"], "timer");
    }
    let installed = events(&w.db, "mosaic.app.installed").await;
    assert_eq!(installed.len(), 1);
    assert_eq!(
        (&installed[0]["app_id"], &installed[0]["user_id"]),
        (&json!("timer"), &json!(ana))
    );

    // The device follows the list and reports what it runs.
    assert_eq!(
        sync(&w, &d, json!({ "installed": {} })).await,
        json!(["timer"])
    );
    for _ in 0..2 {
        assert_eq!(
            sync(&w, &d, json!({ "installed": { "timer": 1 } })).await,
            json!(["timer"])
        );
    }
    let updated = events(&w.db, "mosaic.app.updated").await;
    assert_eq!(updated.len(), 1);
    assert_eq!(
        (&updated[0]["from"], &updated[0]["to"]),
        (&Value::Null, &json!(1))
    );
    let (_, page) = store(&w, &d, ana, "GET", "/screens/apps/timer", json!({})).await;
    assert!(page.to_string().contains("system.apps.open"), "{page}");
    assert!(w.screen(ana, &route).await.1.contains("Version 1"));

    // Deleted on the device while it was offline: the server hears of it later.
    assert_eq!(
        sync(
            &w,
            &d,
            json!({ "installed": {}, "removed": ["timer", "never_there"] })
        )
        .await,
        json!([])
    );
    let gone = events(&w.db, "mosaic.app.uninstalled").await;
    assert_eq!((gone.len(), &gone[0]["reason"]), (1, &json!("removed")));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_do_not_pass_to_the_next_owner(db: PgPool) {
    let w = World::new(db).await;
    let (ana, ben, d) = (Uuid::now_v7(), Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    apps::publish_builtin(&w.state).await.unwrap();
    w.pair(ana, &d).await;
    store(
        &w,
        &d,
        ana,
        "POST",
        "/actions/store.install",
        json!({ "app": "timer" }),
    )
    .await;

    // Ben is signed in, but this is not his device.
    let (status, _) = store(
        &w,
        &d,
        ben,
        "POST",
        "/actions/store.install",
        json!({ "app": "counter" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Let go and taken back: still there. Unpaired, the device keeps what it has and is told nothing.
    w.device(&d, "DELETE", "/v1/device/pairing", json!({}))
        .await;
    let (status, _) = w
        .device(&d, "POST", "/v1/device/apps", json!({ "installed": {} }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    w.pair(ana, &d).await;
    assert_eq!(
        sync(&w, &d, json!({ "installed": {} })).await,
        json!(["timer"])
    );

    w.device(&d, "DELETE", "/v1/device/pairing", json!({}))
        .await;
    w.pair(ben, &d).await;
    assert_eq!(
        sync(&w, &d, json!({ "installed": { "timer": 1 } })).await,
        json!([])
    );

    assert_eq!(events(&w.db, "mosaic.device.registered").await.len(), 1);
    assert_eq!(events(&w.db, "mosaic.device.paired").await.len(), 3);
    let released = events(&w.db, "mosaic.device.released").await;
    assert_eq!((released.len(), &released[0]["user_id"]), (2, &json!(ana)));
    let gone = events(&w.db, "mosaic.app.uninstalled").await;
    assert_eq!((gone.len(), &gone[0]["reason"]), (1, &json!("new_owner")));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn the_bucket_follows_the_store(db: PgPool) {
    let w = World::new(db).await;
    let mut config = (*w.state.config).clone();
    config.environment = mosaic::config::Environment::Production;
    config.storage.s3.access_key_id = "a-real-key".into(); // only to be "on"; the client is made already
    let production = mosaic::app::AppState {
        config: config.into(),
        ..w.state.clone()
    };
    let bus = jobs::build(&w.state).await.unwrap();
    let key = w.state.config.package_key("timer", "app.json");
    let stored = async || {
        w.state
            .bucket
            .get(&key)
            .await
            .unwrap()
            .map(|b| serde_json::from_slice::<Value>(&b).unwrap())
    };

    // Uploaded is not published: nobody gets it.
    let one = timer(&w, 1, "Timer");
    let up = async |b: &Build| apps::upload(&production, b, "abc").await.unwrap();
    let publish = async |version| apps::publish(&production, "timer", version, None).await;
    assert_eq!(up(&one).await, Uploaded::Yes);
    bus.drain().await.unwrap();
    assert_eq!(stored().await, None);
    assert!(apps::offered(&w.db).await.unwrap().is_empty());

    assert!(publish(1).await.unwrap());
    bus.drain().await.unwrap();
    assert_eq!(stored().await.unwrap()["name"], "Timer");
    let icon = w.state.config.package_key("timer", "icon.png");
    assert!(
        w.state
            .bucket
            .get(&icon)
            .await
            .unwrap()
            .unwrap()
            .starts_with(b"\x89PNG")
    );

    // The same again does nothing; other contents need another version.
    assert!(!publish(1).await.unwrap());
    assert_eq!(up(&one).await, Uploaded::Unchanged);
    assert_eq!(up(&timer(&w, 1, "Clock")).await, Uploaded::Different);
    assert!(publish(3).await.is_err());
    assert_eq!(events(&w.db, "mosaic.app.published").await.len(), 1);

    // A newer one, back to the one before, and forwards again.
    up(&timer(&w, 2, "Clock")).await;
    for (version, name) in [(2, "Clock"), (1, "Timer"), (2, "Clock")] {
        publish(version).await.unwrap();
        bus.drain().await.unwrap();
        let stored = stored().await.unwrap();
        assert_eq!(
            (&stored["version"], &stored["name"]),
            (&json!(version), &json!(name))
        );
    }

    // Withdrawn: out of the bucket, and off the devices at their next request.
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    store(
        &w,
        &d,
        ana,
        "POST",
        "/actions/store.install",
        json!({ "app": "timer" }),
    )
    .await;
    assert!(apps::withdraw(&production, "timer").await.unwrap());
    assert!(!apps::withdraw(&production, "timer").await.unwrap());
    bus.drain().await.unwrap();
    assert_eq!(stored().await, None);
    assert_eq!(
        sync(&w, &d, json!({ "installed": { "timer": 2 } })).await,
        json!([])
    );

    // It can come back
    publish(1).await.unwrap();
    bus.drain().await.unwrap();
    assert_eq!(stored().await.unwrap()["version"], 1);

    w.state
        .bucket
        .delete_prefix(&w.state.config.storage.key_prefix)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_in_c_are_a_file_next_to_a_description(db: PgPool) {
    let w = World::new(db).await;
    let bus = jobs::build(&w.state).await.unwrap();
    let game = module(&w, "game", 4);
    apps::upload(&w.state, &game, "abc").await.unwrap();
    apps::publish(&w.state, "game", 4, None).await.unwrap();
    bus.drain().await.unwrap();

    let get = async |file| {
        let key = w.state.config.package_key("game", file);
        w.state.bucket.get(&key).await.unwrap()
    };
    let about: Value = serde_json::from_slice(&get("app.json").await.unwrap()).unwrap();
    let size = game.package.len();
    assert_eq!(
        about,
        json!({ "id": "game", "name": "Game", "version": 4, "api": 9,
                "module": { "file": "4.app", "size": size } })
    );
    assert_eq!(get("4.app").await.unwrap(), game.package);

    // A system that does not say which modules it runs cannot get one.
    let (ana, d) = (Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    w.pair(ana, &d).await;
    let (_, page) = store(&w, &d, ana, "GET", "/screens/apps/game", json!({})).await;
    let page = page.to_string();
    assert!(
        page.contains("needs a newer system") && page.contains("Everything the device can"),
        "{page}"
    );

    apps::withdraw(&w.state, "game").await.unwrap();
    bus.drain().await.unwrap();
    assert_eq!((get("app.json").await, get("4.app").await), (None, None));
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn apps_are_installed_on_the_website_and_the_device_has_the_last_word(db: PgPool) {
    let w = World::new(db).await;
    let (ana, ben, d) = (Uuid::now_v7(), Uuid::now_v7(), mosaic("c49e7e1d9d98", 'a'));
    apps::publish_builtin(&w.state).await.unwrap();
    let poll = async || {
        let (_, r) = w
            .device(&d, "POST", "/v1/device/notifications", json!({}))
            .await;
        r["apps"].clone()
    };
    w.code(&d).await;
    assert_eq!(poll().await, Value::Null);
    let route = w.pair(ana, &d).await;
    let id = route.rsplit('/').next().unwrap();
    let app = |app: &str| json!({ "id": id, "app": app });
    let nothing = poll().await;

    let (status, page) = w.screen(ana, &format!("{route}/apps")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains("Timer") && !page.contains("Settings"),
        "{page}"
    );
    let (_, page) = w.screen(ana, &format!("{route}/apps/timer")).await;
    assert!(page.contains("store.install"), "{page}");

    // The device notices at its next question, and hears the same text when it asks for the list.
    let r = w.act(ana, "store.install", app("timer")).await;
    assert_eq!(r["status"], "ok", "{r}");
    let changed = poll().await;
    assert_ne!(changed, nothing);
    let (_, list) = w
        .device(&d, "POST", "/v1/device/apps", json!({ "installed": {} }))
        .await;
    assert_eq!(list, json!({ "apps": ["timer"], "revision": changed }));
    let (_, page) = w.screen(ana, &format!("{route}/apps/timer")).await;
    assert!(
        page.contains("On its way") && page.contains("store.remove"),
        "{page}"
    );

    // Deleted on the website: the device deletes it, though it still says that it has it.
    w.act(ana, "store.remove", app("timer")).await;
    assert_eq!(poll().await, nothing);
    let has = json!({ "installed": { "timer": 2 } });
    assert_eq!(sync(&w, &d, has).await, json!([]));

    // Deleted on the device without a network, and got again on the website before the device was back: it stays
    // deleted.
    w.act(ana, "store.install", app("timer")).await;
    let said = json!({ "installed": {}, "removed": ["timer"] });
    assert_eq!(sync(&w, &d, said).await, json!([]));
    assert_eq!(poll().await, nothing);

    // Neither someone else's device nor the system's own apps.
    for (user, body) in [(ben, app("timer")), (ana, app("settings"))] {
        let request = Request::post("/v1/ui/actions/store.install")
            .header("x-auth-user-id", user.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", "mosaic.store.*")
            .header("baldosa-ui", "1.3")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(w.send(request).await.0, StatusCode::NOT_FOUND);
    }
    let (status, _) = w.screen(ben, &format!("{route}/apps")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MIGRATOR")]
async fn admins_choose_what_the_store_offers(db: PgPool) {
    let w = World::new(db).await;
    let admin = Uuid::now_v7();
    let ask = async |permissions: &str, method: &str, path: &str, body: Value| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-auth-user-id", admin.to_string())
            .header("x-auth-email", "ana@example.com")
            .header("x-auth-permissions", permissions)
            .header("baldosa-ui", "1.3")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, body) = w.send(request).await;
        (status, body.to_string())
    };
    let (admins, members) = ("mosaic.admin.*", "mosaic.devices.*,mosaic.store.*");
    let screens = "/v1/ui/screens/admin";
    apps::upload(&w.state, &timer(&w, 1, "Timer"), "")
        .await
        .unwrap();
    apps::upload(&w.state, &module(&w, "timer", 2), "0123456789abcdef")
        .await
        .unwrap();

    assert_eq!(
        ask(members, "GET", "/v1/admin", json!({})).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        ask(members, "GET", screens, json!({})).await.0,
        StatusCode::FORBIDDEN
    );
    let publish = "/v1/ui/actions/admin.app.publish";
    let two = json!({ "app": "timer", "version": 2 });
    let (_, refused) = ask(members, "POST", publish, two.clone()).await;
    assert!(refused.contains("forbidden"), "{refused}");
    assert!(apps::offered(&w.db).await.unwrap().is_empty());

    assert_eq!(
        ask(admins, "GET", "/v1/admin", json!({})).await.0,
        StatusCode::OK
    );
    let (_, home) = ask(admins, "GET", screens, json!({})).await;
    assert!(
        home.contains("Version 2 waits") && home.contains("Not in the store"),
        "{home}"
    );
    let (_, page) = ask(admins, "GET", &format!("{screens}/apps/timer/2"), json!({})).await;
    assert!(
        page.contains("admin.app.publish") && page.contains("0123456789ab"),
        "{page}"
    );

    let (_, r) = ask(admins, "POST", publish, two).await;
    assert!(r.contains("Version 2 is in the store"), "{r}");
    let by: Option<Uuid> = sqlx::query_scalar("SELECT published_by FROM apps WHERE id = 'timer'")
        .fetch_one(&w.db)
        .await
        .unwrap();
    assert_eq!(by, Some(admin));
    let (_, page) = ask(admins, "GET", &format!("{screens}/apps/timer/1"), json!({})).await;
    assert!(page.contains("go back to it"), "{page}");
    let (_, page) = ask(admins, "GET", &format!("{screens}/apps/timer"), json!({})).await;
    assert!(page.contains("admin.app.withdraw"), "{page}");
    ask(
        admins,
        "POST",
        "/v1/ui/actions/admin.app.withdraw",
        json!({ "app": "timer" }),
    )
    .await;
    assert!(apps::offered(&w.db).await.unwrap().is_empty());

    // What a release asks before it builds.
    let (_, versions) = ask("", "GET", "/v1/apps", json!({})).await;
    assert_eq!(versions, r#"{"apps":{"timer":[1,2]}}"#);
}

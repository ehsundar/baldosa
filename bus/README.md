# bus

Pub/sub, retries, dead letters and one-second schedules inside each app's own PostgreSQL (schema `bus`),
with ready-made BUI admin screens. Design: [docs/21-bus.md](../docs/21-bus.md), decision:
[ADR-0027](../docs/adr/0027-postgres-bus.md).

```rust
bus::migrate(&pool).await?;
let bus = Bus::builder(pool, config.bus, config.limits.bus)
    .subscribe("rentals-sweep", "rentals.sweep", sweep_rentals)
    .schedule("rentals-sweep", "rentals.sweep", Every::secs(60))
    .build()
    .await?;
tokio::spawn(bus.run(shutdown));
```

- `just test` runs its tests (against the dev `bus` database, `just dev-dbs` on an older volume).
- `just bus-prepare` refreshes `.sqlx` after changing a query or a migration; commit the result.
- Feature `admin`: `bus::admin` screens and actions to mount under `/admin/bus`.

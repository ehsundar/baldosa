# bus

Pub/sub, retries, dead letters and one-second schedules in the platform's one PostgreSQL database
(schema `bus`, shared by every app), with BUI admin screens. Design: [bus/docs/bus.md](docs/bus.md),
decisions: [ADR-0027](../docs/adr/0027-postgres-bus.md), [ADR-0034](../docs/adr/0034-one-database-schema-per-app.md).

```rust
bus::migrate(&pool).await?;
let bus = Bus::builder(pool, "tiles", config.bus, config.limits.bus)
    .subscribe("rentals-sweep", "tiles.rentals.sweep", sweep_rentals)
    .schedule("rentals-sweep", "tiles.rentals.sweep", Every::secs(60))
    .build()
    .await?;
tokio::spawn(bus.run(shutdown));
```

- `just test` runs its tests (as `bus_dev`, starting from `baldosa_dev`).
- `just bus-prepare` refreshes `.sqlx` after changing a query or a migration; commit the result.
- Feature `admin`: `bus::admin` screens and actions, served by the bus app.
- `server/` is the bus app (package `bus-app`, `baldosa serve bus`): the admin site's one Bus section and
  the bus's upkeep (`bus::Upkeep`: expired leases, pruning), run once for every app.

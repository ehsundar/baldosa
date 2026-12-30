//! `tiles.people`: identity's events about people (`identity.user.*`, ADR-0037) keep Baldosa's people
//! cache, and move the person's tiles: a new name or picture republishes them, a platform
//! suspension takes them off the wall and a restoration puts them back (unless Baldosa suspended the
//! member itself). When somebody deletes their account (ADR-0070) their tiles come down, and their pictures and
//! everything else about them go; what was paid for tiles stays in the books, under an id that is nobody's.

use bus::{Ctx, Delivered, HandlerError, HandlerResult, Outcome};
use kit::people::Event;
use serde_json::json;

use crate::{
    outbox,
    publisher::Queue,
    repo::{listings, members, people},
};

pub async fn on_identity(ctx: &mut Ctx, msg: &Delivered) -> HandlerResult {
    let config = ctx
        .state::<std::sync::Arc<crate::config::Config>>()
        .ok_or_else(|| HandlerError::fatal("the bus was built without the configuration"))?
        .clone();
    let limits = &config.limits.bus;
    let q = Queue::new(limits);
    match kit::people::event(&msg.topic, &msg.payload).map_err(HandlerError::Fatal)? {
        Event::Changed { user_id, profile } => {
            let changed = people::store(ctx.tx(), user_id, &profile).await?;
            let member = members::get(ctx.tx(), user_id).await?;
            let live = member.as_ref().is_some_and(|m| m.active);
            let mut republished = false;
            match changed.suspended {
                Some(true) => {
                    outbox::user_suspended(&q, ctx.tx(), user_id).await?;
                }
                Some(false) if live => {
                    outbox::user_reinstated(&q, ctx.tx(), user_id).await?;
                    republished = true;
                }
                _ => {}
            }
            if changed.profile && live && !republished && !profile.suspended() {
                outbox::owner_profile_changed(&q, ctx.tx(), user_id).await?;
            }
            Ok(Outcome::Done(Some(json!({
                "member": member.is_some(),
                "profile": changed.profile,
                "suspended": changed.suspended,
            }))))
        }
        Event::Erased { user_id } => {
            let tiles = crate::rentals::take_down_all(&q, limits, ctx.tx(), user_id).await?;
            for ad in listings::ids_of(ctx.tx(), user_id).await? {
                crate::ads::apply_deleted(&q, ctx.tx(), ad).await?;
            }
            members::forget(ctx.tx(), user_id).await?;
            people::forget(ctx.tx(), user_id).await?;
            Ok(Outcome::Done(Some(json!({ "tiles": tiles }))))
        }
        Event::Ignored => Ok(Outcome::Skip("no profile in this event".into())),
    }
}

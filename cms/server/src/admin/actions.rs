//! Admin actions ([`crate::ui`] checks each one's permission, `cms.<action id>`, before it runs). Each runs in
//! one transaction and records an audit entry. Draft writes name the `version` they saw: a different
//! one is a `stale` error that reloads the editor.

use bui::{Action, ActionResult, Component, Key, Params, Presentation, Tone};
use sqlx::PgConnection;
use uuid::Uuid;

use super::{id, int, key, text, version};
use crate::{
    content::{
        Block, Entry, Kind, Layout, Refusal, Visibility, body, check_block, check_layout,
        check_meta, check_path, events,
        render::page_key,
        repo::{self, Meta},
    },
    error::{ActionError, ApiError, invalid, stale},
    ui::Ctx,
};

const ACTIONS: [&str; 10] = [
    "admin.page.create",
    "admin.page.update",
    "admin.page.body",
    "admin.page.publish",
    "admin.page.unpublish",
    "admin.page.delete",
    "admin.block.save",
    "admin.block.move",
    "admin.block.delete",
    "admin.revision.restore",
];

pub fn exists(action_id: &str) -> bool {
    ACTIONS.contains(&action_id)
        || super::sharing::ACTIONS.contains(&action_id)
        || super::documents::ACTIONS.contains(&action_id)
}

fn refused(r: Refusal) -> ActionError {
    invalid(r.field, r.message)
}

/// Publishes a page event (`crate::content::events`) in the action's transaction.
#[allow(clippy::too_many_arguments)]
async fn page_event(
    ctx: &Ctx,
    c: &mut PgConnection,
    topic: &str,
    page: Uuid,
    space: &str,
    path: &str,
    kind: &str,
    title: &str,
    by: Uuid,
    revision: Option<i32>,
) -> Result<(), ActionError> {
    let facts = events::PageFacts {
        id: page,
        space,
        path,
        kind,
        title,
    };
    events::publish(c, &ctx.state.publisher, topic, &facts, by, revision)
        .await
        .map_err(|e| ActionError::Api(ApiError::Internal(e.into())))
}

fn blog_key() -> Key {
    Key("blog".to_owned())
}

pub async fn run(ctx: &Ctx, action_id: &str, p: Params) -> Result<ActionResult, ActionError> {
    if super::sharing::ACTIONS.contains(&action_id) {
        return super::sharing::run(ctx, action_id, &p).await;
    }
    if !ACTIONS.contains(&action_id) {
        return super::documents::run(ctx, action_id, &p).await;
    }
    let user = ctx.signed_in()?.user_id;
    let mut tx = ctx.db().begin().await?;
    let c: &mut PgConnection = &mut tx;
    let result = match action_id {
        "admin.page.create" => create(ctx, c, user, &p).await?,
        "admin.page.update" => update(ctx, c, user, &p).await?,
        "admin.page.body" => body_save(ctx, c, user, &p).await?,
        "admin.page.publish" => {
            let page = id(&p, "id")?;
            let locked = lock_at(c, page, version(&p)?).await?;
            // The page editor publishes what is on the screen, also when it has not been saved yet.
            let draft = match p.contains_key("body") {
                true => write_body(ctx, c, page, &locked, &text(&p, "body")?, user).await?,
                false => locked.version,
            };
            if locked.published_version == Some(draft) {
                return Ok(ActionResult::ok()
                    .toast("Readers already see this", Tone::Neutral)
                    .value("version", i64::from(draft)));
            }
            let n = repo::publish(c, page, draft, Some(user))
                .await?
                .ok_or_else(stale)?;
            repo::audit(
                c,
                Some(user),
                "publish",
                Some(page),
                &format!(
                    "Published {}/{} (revision {n})",
                    locked.space_id, locked.path
                ),
            )
            .await?;
            page_event(
                ctx,
                c,
                events::PUBLISHED,
                page,
                &locked.space_id,
                &locked.path,
                &locked.kind,
                &locked.title,
                user,
                Some(n),
            )
            .await?;
            ActionResult::ok()
                .toast(format!("Published revision {n}"), Tone::Positive)
                .value("version", i64::from(draft))
                .invalidate([key(), page_key(page), blog_key()])
        }
        "admin.page.unpublish" => {
            let page = id(&p, "id")?;
            let locked = repo::lock(c, page).await?.ok_or(ApiError::NotFound)?;
            if repo::unpublish(c, page).await? {
                repo::audit(
                    c,
                    Some(user),
                    "unpublish",
                    Some(page),
                    &format!("Unpublished {}/{}", locked.space_id, locked.path),
                )
                .await?;
                page_event(
                    ctx,
                    c,
                    events::UNPUBLISHED,
                    page,
                    &locked.space_id,
                    &locked.path,
                    &locked.kind,
                    &locked.title,
                    user,
                    None,
                )
                .await?;
            }
            ActionResult::ok()
                .toast("Unpublished", Tone::Neutral)
                .invalidate([key(), page_key(page), blog_key()])
        }
        "admin.page.delete" => {
            let page = id(&p, "id")?;
            let locked = repo::lock(c, page).await?.ok_or(ApiError::NotFound)?;
            repo::delete(c, page).await?;
            repo::audit(
                c,
                Some(user),
                "delete",
                None,
                &format!("Deleted {}/{}", locked.space_id, locked.path),
            )
            .await?;
            page_event(
                ctx,
                c,
                events::DELETED,
                page,
                &locked.space_id,
                &locked.path,
                &locked.kind,
                &locked.title,
                user,
                None,
            )
            .await?;
            ActionResult::ok()
                .toast("Deleted", Tone::Neutral)
                .invalidate([key(), page_key(page), blog_key()])
                .then(Action::navigate_as(
                    format!("/admin/spaces/{}", locked.space_id),
                    Presentation::Replace,
                ))
        }
        "admin.block.save" => block_save(ctx, c, user, &p).await?,
        "admin.block.move" | "admin.block.delete" => {
            block_edit(ctx, c, user, action_id, &p).await?
        }
        "admin.revision.restore" => restore(ctx, c, user, &p).await?,
        _ => return Err(ApiError::NotFound.into()),
    };
    tx.commit().await?;
    Ok(result)
}

async fn create(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let limits = &ctx.config().limits.content;
    let space_id = text(p, "space")?;
    let space = repo::space(ctx.db(), &space_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let kind = Kind::parse(&text(p, "kind")?).ok_or_else(|| invalid("kind", "Pick a kind."))?;
    let path = text(p, "path")?.trim().to_owned();
    let title = text(p, "title")?.trim().to_owned();
    let summary = text(p, "summary")?.trim().to_owned();
    check_path(limits, &space.id, &path).map_err(refused)?;
    check_meta(limits, &title, &summary).map_err(refused)?;
    if repo::path_taken(c, &space.id, &path, None).await? {
        return Err(invalid("path", "Another page has this path."));
    }
    let page = repo::create_page(
        c,
        &repo::NewPage {
            space: &space.id,
            path: &path,
            kind: kind.as_str(),
            title: &title,
            summary: &summary,
            blocks: &[],
            by: Some(user),
        },
    )
    .await?;
    repo::audit(
        c,
        Some(user),
        "create",
        Some(page),
        &format!("Created {}/{path}", space.id),
    )
    .await?;
    page_event(
        ctx,
        c,
        events::CREATED,
        page,
        &space.id,
        &path,
        kind.as_str(),
        &title,
        user,
        None,
    )
    .await?;
    Ok(ActionResult::ok()
        .toast("Created", Tone::Positive)
        .invalidate([key()])
        .then(Action::navigate_as(
            format!("/admin/pages/{page}"),
            Presentation::Replace,
        )))
}

/// Locks the page and checks the version the editor saw.
async fn lock_at(c: &mut PgConnection, page: Uuid, seen: i32) -> Result<repo::Locked, ActionError> {
    let locked = repo::lock(c, page).await?.ok_or(ApiError::NotFound)?;
    if locked.version != seen {
        return Err(stale());
    }
    Ok(locked)
}

fn saved(page: Uuid, toast: &str) -> ActionResult {
    ActionResult::ok()
        .toast(toast, Tone::Positive)
        .invalidate([key(), page_key(page)])
        .then(Action::dismiss())
}

async fn update(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let limits = &ctx.config().limits.content;
    let page = id(p, "id")?;
    let locked = lock_at(c, page, version(p)?).await?;
    let kind = Kind::parse(&text(p, "kind")?).ok_or_else(|| invalid("kind", "Pick a kind."))?;
    if kind == Kind::Fragment && locked.visibility != Visibility::Public.as_str() {
        return Err(invalid(
            "kind",
            "A restricted page cannot be a fragment: make it public first (Settings).",
        ));
    }
    let path = text(p, "path")?.trim().to_owned();
    let title = text(p, "title")?.trim().to_owned();
    let summary = text(p, "summary")?.trim().to_owned();
    check_path(limits, &locked.space_id, &path).map_err(refused)?;
    check_meta(limits, &title, &summary).map_err(refused)?;
    let layout = layout_from(p, &locked.layout)?;
    check_layout(limits, &layout).map_err(refused)?;
    if repo::path_taken(c, &locked.space_id, &path, Some(page)).await? {
        return Err(invalid("path", "Another page has this path."));
    }
    repo::write_draft(
        c,
        page,
        locked.version,
        &Meta {
            path: &path,
            kind: kind.as_str(),
            title: &title,
            summary: &summary,
            layout: &layout,
        },
        &locked.blocks,
        user,
    )
    .await?
    .ok_or_else(stale)?;
    repo::audit(
        c,
        Some(user),
        "update",
        Some(page),
        &format!("Edited the details of {}/{path}", locked.space_id),
    )
    .await?;
    page_event(
        ctx,
        c,
        events::UPDATED,
        page,
        &locked.space_id,
        &path,
        kind.as_str(),
        &title,
        user,
        None,
    )
    .await?;
    Ok(saved(page, "Saved"))
}

/// The layout the details form describes; a form without the layout's fields keeps `current`.
fn layout_from(p: &Params, current: &Layout) -> Result<Layout, ActionError> {
    if !p.contains_key("print") {
        return Ok(current.clone());
    }
    let print = match text(p, "print")?.as_str() {
        "a4" => Some(bui::Paper::A4),
        "web" | "" => None,
        _ => return Err(invalid("print", "Pick how the page prints.")),
    };
    let look = match text(p, "look")?.as_str() {
        "paper" => bui::DocumentLook::Paper,
        "screen" | "" => bui::DocumentLook::Screen,
        _ => return Err(invalid("look", "Pick how the page looks.")),
    };
    let name = text(p, "file_name")?.trim().to_owned();
    Ok(Layout {
        print,
        look,
        file_name: (!name.is_empty()).then_some(name),
    })
}

/// Writes the page's whole text (`crate::content::body`) as its draft; the draft's version afterwards. The
/// same text again changes nothing.
async fn write_body(
    ctx: &Ctx,
    c: &mut PgConnection,
    page: Uuid,
    locked: &repo::Locked,
    body: &str,
    user: Uuid,
) -> Result<i32, ActionError> {
    let blocks =
        body::checked(ctx.config(), &locked.space_id, &locked.path, body).map_err(refused)?;
    if blocks == locked.blocks.0 {
        return Ok(locked.version);
    }
    let version = write_blocks(ctx, c, page, locked, &blocks, user).await?;
    repo::audit_session(
        c,
        user,
        "page.body",
        page,
        &format!("Edited {}/{}", locked.space_id, locked.path),
        ctx.config().limits.content.edit_session_secs,
    )
    .await?;
    Ok(version)
}

/// `admin.page.body`: the page editor saving while people write. Quiet: no toast, and the answer carries
/// the new version (and the text, where it is kept in another spelling than it was sent).
async fn body_save(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let page = id(p, "id")?;
    let locked = lock_at(c, page, version(p)?).await?;
    let sent = text(p, "body")?;
    let version = write_body(ctx, c, page, &locked, &sent, user).await?;
    let mut result = ActionResult::ok()
        .value("version", i64::from(version))
        .invalidate([key(), page_key(page)]);
    let kept = body::to_text(&body::parse(&sent).unwrap_or_default());
    if kept != sent {
        result = result.value("body", kept);
    }
    Ok(result)
}

/// The block a `admin.block.save` describes.
fn block_from(p: &Params) -> Result<Block, ActionError> {
    match text(p, "type")?.as_str() {
        "markdown" => Ok(Block::Markdown {
            text: text(p, "text")?,
        }),
        "bui" => {
            let json = text(p, "json")?;
            let component: Component = serde_json::from_str(&json)
                .map_err(|e| invalid("json", format!("Not a BUI component: {e}")))?;
            Ok(Block::Bui {
                component: Box::new(component),
            })
        }
        "fragment" => Ok(Block::Fragment {
            path: text(p, "path")?.trim().to_owned(),
        }),
        "entry" => Ok(Block::Entry(Entry {
            title: text(p, "title")?.trim().to_owned(),
            org: text(p, "org")?.trim().to_owned(),
            place: text(p, "place")?.trim().to_owned(),
            start: text(p, "start")?.trim().to_owned(),
            end: text(p, "end")?.trim().to_owned(),
            body: text(p, "body")?.trim_end().to_owned(),
        })),
        "tags" => Ok(Block::Tags {
            label: text(p, "label")?.trim().to_owned(),
            items: text(p, "items")?
                .split(['\n', ','])
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
                .collect(),
        }),
        _ => Err(ApiError::InvalidRequest("unknown block type".into()).into()),
    }
}

fn index(p: &Params, len: usize) -> Result<usize, ActionError> {
    usize::try_from(int(p, "index")?)
        .ok()
        .filter(|i| *i < len)
        .ok_or_else(stale)
}

async fn write_blocks(
    ctx: &Ctx,
    c: &mut PgConnection,
    page: Uuid,
    locked: &repo::Locked,
    blocks: &[Block],
    user: Uuid,
) -> Result<i32, ActionError> {
    let version = repo::write_draft(
        c,
        page,
        locked.version,
        &Meta {
            path: &locked.path,
            kind: &locked.kind,
            title: &locked.title,
            summary: &locked.summary,
            layout: &locked.layout,
        },
        blocks,
        user,
    )
    .await?
    .ok_or_else(stale)?;
    page_event(
        ctx,
        c,
        events::UPDATED,
        page,
        &locked.space_id,
        &locked.path,
        &locked.kind,
        &locked.title,
        user,
        None,
    )
    .await?;
    Ok(version)
}

async fn block_save(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let config = ctx.config();
    let page = id(p, "id")?;
    let locked = lock_at(c, page, version(p)?).await?;
    let block = block_from(p)?;
    check_block(config, &locked.space_id, &block).map_err(refused)?;
    if let Block::Fragment { path } = &block
        && *path == locked.path
    {
        return Err(invalid("path", "A page cannot include itself."));
    }
    let mut blocks = locked.blocks.0.clone();
    let at = int(p, "index")?;
    if at < 0 {
        if blocks.len() >= config.limits.content.blocks_per_page {
            return Err(invalid(
                content_field(&block),
                format!(
                    "A page holds at most {} blocks.",
                    config.limits.content.blocks_per_page
                ),
            ));
        }
        blocks.push(block);
    } else {
        let i = index(p, blocks.len())?;
        blocks[i] = block;
    }
    write_blocks(ctx, c, page, &locked, &blocks, user).await?;
    repo::audit(
        c,
        Some(user),
        "block.save",
        Some(page),
        &format!("Edited a block of {}/{}", locked.space_id, locked.path),
    )
    .await?;
    Ok(saved(page, "Saved"))
}

fn content_field(b: &Block) -> &'static str {
    match b {
        Block::Markdown { .. } => "text",
        Block::Bui { .. } => "json",
        Block::Fragment { .. } => "path",
        Block::Entry(_) => "title",
        Block::Tags { .. } => "items",
    }
}

async fn block_edit(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    action_id: &str,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let page = id(p, "id")?;
    let locked = lock_at(c, page, version(p)?).await?;
    let mut blocks = locked.blocks.0.clone();
    let i = index(p, blocks.len())?;
    let (what, toast) = if action_id == "admin.block.delete" {
        blocks.remove(i);
        ("Deleted a block of", "Block deleted")
    } else {
        let j = match text(p, "direction")?.as_str() {
            "up" if i > 0 => i - 1,
            "down" if i + 1 < blocks.len() => i + 1,
            _ => return Err(ApiError::InvalidRequest("cannot move there".into()).into()),
        };
        blocks.swap(i, j);
        ("Moved a block of", "Block moved")
    };
    write_blocks(ctx, c, page, &locked, &blocks, user).await?;
    repo::audit(
        c,
        Some(user),
        action_id.trim_start_matches("admin."),
        Some(page),
        &format!("{what} {}/{}", locked.space_id, locked.path),
    )
    .await?;
    Ok(saved(page, toast))
}

async fn restore(
    ctx: &Ctx,
    c: &mut PgConnection,
    user: Uuid,
    p: &Params,
) -> Result<ActionResult, ActionError> {
    let r = repo::revision(ctx.db(), id(p, "revision")?)
        .await?
        .ok_or(ApiError::NotFound)?;
    let locked = lock_at(c, r.page_id, version(p)?).await?;
    repo::write_draft(
        c,
        r.page_id,
        locked.version,
        &Meta {
            path: &locked.path,
            kind: &r.kind,
            title: &r.title,
            summary: &r.summary,
            layout: &r.layout,
        },
        &r.blocks,
        user,
    )
    .await?
    .ok_or_else(stale)?;
    repo::audit(
        c,
        Some(user),
        "revision.restore",
        Some(r.page_id),
        &format!(
            "Restored revision {} of {}/{} to the draft",
            r.number, locked.space_id, locked.path
        ),
    )
    .await?;
    page_event(
        ctx,
        c,
        events::UPDATED,
        r.page_id,
        &locked.space_id,
        &locked.path,
        &r.kind,
        &r.title,
        user,
        None,
    )
    .await?;
    Ok(ActionResult::ok()
        .toast(
            format!("Revision {} is the draft now", r.number),
            Tone::Positive,
        )
        .invalidate([key(), page_key(r.page_id)])
        .then(Action::navigate_as(
            format!("/admin/pages/{}", r.page_id),
            Presentation::Replace,
        )))
}

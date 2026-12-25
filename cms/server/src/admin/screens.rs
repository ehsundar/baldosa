//! Admin screens (permission `cms.admin.view`).
//!
//! | Route | Presentation | Shows |
//! |---|---|---|
//! | `/admin` | root | spaces with page counts; recent changes |
//! | `/admin/spaces/{space}` | push | the space's pages with their state |
//! | `/admin/spaces/{space}/new` | sheet | a new page: kind, path, title, summary |
//! | `/admin/pages/{id}` | push | the editor: state, the page's text (saved while people write), publish |
//! | `/admin/pages/{id}/details` | sheet | kind, path, title, summary |
//! | `/admin/pages/{id}/settings` | sheet | who may read it (public or restricted) |
//! | `/admin/pages/{id}/people` | push | the people it is shared with; add or remove someone |
//! | `/admin/pages/{id}/blocks/{n}`, `…/blocks/new?type=` | sheet | one block, for clients without the `editor` island; move, delete |
//! | `/admin/pages/{id}/preview` | push | the draft as readers would see it |
//! | `/admin/pages/{id}/revisions` | push | published revisions |
//! | `/admin/revisions/{id}` | push | one revision; restore it to the draft |

use std::collections::BTreeMap;

use bui::{
    Action, ChoiceStyle, Component, DateStyle, DisplayValue, Icon, Presentation, Screen, TextStyle,
    TextTone, Tone,
    build::*,
    islands::{EditorFieldKind, EditorImages},
};
use uuid::Uuid;

use super::key;
use crate::{
    content::{
        Block, Entry, Kind, Layout, SITE, Visibility, body, excerpt,
        render::{self, PageView, page_key, rfc3339},
        repo,
    },
    error::ApiError,
    ui::Ctx,
};

/// The pattern of a path, for instant feedback (the server checks again).
const PATH_PATTERN: &str = "^[a-z0-9]+(-[a-z0-9]+)*(/[a-z0-9]+(-[a-z0-9]+)*)*$";

pub async fn build(
    ctx: &Ctx,
    path: &str,
    query: &BTreeMap<String, String>,
) -> Result<Screen, ApiError> {
    ctx.require(crate::auth::ADMIN_VIEW)?;
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let uuid = |s: &str| s.parse::<Uuid>().map_err(|_| ApiError::NotFound);
    match segments.as_slice() {
        ["admin"] => home(ctx).await,
        ["admin", "spaces", space] => space_pages(ctx, space).await,
        ["admin", "spaces", space, "new"] => new_page(ctx, space).await,
        ["admin", "pages", id] => edit_page(ctx, uuid(id)?).await,
        ["admin", "pages", id, "details"] => details(ctx, uuid(id)?).await,
        ["admin", "pages", id, "settings"] => settings(ctx, uuid(id)?).await,
        ["admin", "pages", id, "people"] => people(ctx, uuid(id)?).await,
        ["admin", "pages", id, "blocks", "new"] => {
            let kind = query.get("type").map_or("markdown", String::as_str);
            block_editor(ctx, uuid(id)?, None, kind).await
        }
        ["admin", "pages", id, "blocks", n] => {
            let n: usize = n.parse().map_err(|_| ApiError::NotFound)?;
            block_editor(ctx, uuid(id)?, Some(n), "").await
        }
        ["admin", "pages", id, "preview"] => preview(ctx, uuid(id)?).await,
        ["admin", "pages", id, "revisions"] => revisions(ctx, uuid(id)?).await,
        ["admin", "revisions", id] => revision(ctx, uuid(id)?).await,
        ["admin", "documents"] => super::documents::documents_list(ctx, query).await,
        ["admin", "documents", "new", template] => {
            super::documents::new_document(ctx, template).await
        }
        ["admin", "documents", id] => super::documents::detail(ctx, uuid(id)?).await,
        ["admin", "documents", id, "edit"] => super::documents::edit_document(ctx, uuid(id)?).await,
        _ => Err(ApiError::NotFound),
    }
}

async fn page_or_404(ctx: &Ctx, id: Uuid) -> Result<repo::Page, ApiError> {
    repo::page(ctx.db(), id).await?.ok_or(ApiError::NotFound)
}

fn state_badge(published: bool, changes: bool) -> bui::Badge {
    match (published, changes) {
        (false, _) => badge("Draft", Tone::Neutral),
        (true, true) => badge("Changed", Tone::Warning),
        (true, false) => badge("Live", Tone::Positive),
    }
}

async fn home(ctx: &Ctx) -> Result<Screen, ApiError> {
    let limit = ctx.config().limits.content.audit_entries;
    let spaces = repo::spaces(ctx.db()).await?;
    let audit = repo::recent_audit(ctx.db(), limit).await?;
    let space_rows = spaces
        .into_iter()
        .map(|s| {
            row(s.name)
                .subtitle(s.description)
                .trailing_text(format!("{} pages · {} live", s.pages, s.published))
                .action(Action::navigate(format!("/admin/spaces/{}", s.id)))
        })
        .collect();
    let audit_rows = audit
        .into_iter()
        .map(|a| {
            let mut r = row(a.summary)
                .subtitle(a.email.unwrap_or_else(|| "seed".into()))
                .trailing_value(DisplayValue::datetime(rfc3339(a.at), DateStyle::Relative));
            if let Some(page) = a.page_id {
                r = r.action(Action::navigate(format!("/admin/pages/{page}")));
            }
            r
        })
        .collect();
    Ok(Screen::root("cms_admin", "/admin")
        .title("Content")
        .refresh_on([key()])
        .body(ui![
            section("Spaces", ui![list(space_rows)]),
            section(
                "Recent changes",
                ui![list(audit_rows).empty(empty_state("Nothing changed yet").icon(Icon::History))]
            ),
        ]))
}

async fn space_pages(ctx: &Ctx, space: &str) -> Result<Screen, ApiError> {
    let s = repo::space(ctx.db(), space)
        .await?
        .ok_or(ApiError::NotFound)?;
    let limit = ctx.config().limits.content.admin_page_size;
    let pages = repo::pages_in_space(ctx.db(), &s.id, limit).await?;
    let where_shown = if s.mounted {
        format!(
            "Pages show inside the app at {}/pages/…; fragments are embedded with the route /pages/<path>.",
            s.base_path
        )
    } else {
        format!(
            "Pages show at {}/<path>; posts are listed on {}/blog.",
            s.base_path, s.base_path
        )
    };
    let rows = pages
        .into_iter()
        .map(|p| {
            let kind = Kind::parse(&p.kind).map_or("Page", Kind::label);
            let mut r = row(p.title)
                .subtitle(format!("{kind} · {}", p.path))
                .badge(state_badge(
                    p.published_version.is_some(),
                    p.published_version != Some(p.version),
                ));
            if p.visibility == Visibility::Restricted.as_str() {
                r = r.badge(badge("Restricted", Tone::Info));
            }
            r.action(Action::navigate(format!("/admin/pages/{}", p.id)))
        })
        .collect();
    Ok(
        Screen::push("cms_admin_space", format!("/admin/spaces/{}", s.id))
            .title(s.name)
            .refresh_on([key()])
            .toolbar(ui![icon_button(
                Icon::Add,
                "New page",
                Action::navigate_as(format!("/admin/spaces/{}/new", s.id), Presentation::Sheet)
            )])
            .body(ui![
                text(where_shown)
                    .style(TextStyle::Callout)
                    .tone(TextTone::Secondary),
                list(rows).empty(empty_state("No pages yet").icon(Icon::Edit).button(button(
                    "New page",
                    Action::navigate_as(format!("/admin/spaces/{}/new", s.id), Presentation::Sheet)
                ))),
            ]),
    )
}

fn kind_choice(value: Kind) -> bui::Choice {
    choice(
        "kind",
        "Kind",
        Kind::ALL
            .into_iter()
            .map(|k| option(k.as_str(), k.label()))
            .collect(),
    )
    .style(ChoiceStyle::Segmented)
    .value(value.as_str())
    .required()
}

fn meta_fields(ctx: &Ctx, path: &str, title: &str, summary: &str) -> Vec<Component> {
    let l = &ctx.config().limits.content;
    let max = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    ui![
        text_field("path", "Path")
            .value(path)
            .placeholder("listing/features")
            .help("Lower-case words joined by - and segments by /.")
            .autocapitalise(bui::Autocapitalise::None)
            .required()
            .max_len(max(l.path_chars))
            .pattern(
                PATH_PATTERN,
                "Use lower-case letters and digits, words joined by - and segments by /."
            ),
        text_field("title", "Title")
            .value(title)
            .required()
            .max_len(max(l.title_chars)),
        text_area("summary", "Summary")
            .value(summary)
            .help("Shown on the blog and under a post's title.")
            .max_len(max(l.summary_chars))
            .lines(3),
    ]
}

/// How the page prints (cms/docs/shared-pages-and-print.md §2.1).
fn layout_fields(ctx: &Ctx, layout: &Layout) -> Vec<Component> {
    let max = u32::try_from(
        ctx.config()
            .limits
            .content
            .file_name_chars
            .min(bui::MAX_FILE_NAME_CHARS),
    )
    .unwrap_or(u32::MAX);
    ui![
        choice(
            "print",
            "Printing",
            vec![
                option("web", "As a web page"),
                option("a4", "As an A4 document, with a Print button"),
            ],
        )
        .value(if layout.print.is_some() { "a4" } else { "web" })
        .required(),
        choice(
            "look",
            "On screen",
            vec![
                option("screen", "Like any page"),
                option("paper", "As the A4 sheet"),
            ],
        )
        .style(ChoiceStyle::Segmented)
        .value(match layout.look {
            bui::DocumentLook::Screen => "screen",
            bui::DocumentLook::Paper => "paper",
        })
        .required(),
        text_field("file_name", "PDF file name")
            .value(layout.file_name.clone().unwrap_or_default())
            .placeholder("The title")
            .help("Offered when a reader saves the printed page as a PDF.")
            .max_len(max),
    ]
}

async fn new_page(ctx: &Ctx, space: &str) -> Result<Screen, ApiError> {
    let s = repo::space(ctx.db(), space)
        .await?
        .ok_or(ApiError::NotFound)?;
    let default_kind = if s.id == SITE { Kind::Post } else { Kind::Page };
    let mut children = ui![hidden("space", s.id.as_str()), kind_choice(default_kind)];
    children.extend(meta_fields(ctx, "", "", ""));
    Ok(
        Screen::sheet("cms_admin_new", format!("/admin/spaces/{}/new", s.id))
            .title(format!("New in {}", s.name))
            .body(ui![
                form("page", children).on_submit(Action::submit("admin.page.create"))
            ])
            .footer(ui![button(
                "Create",
                Action::submit_form("admin.page.create", "page")
            )
            .primary()]),
    )
}

async fn edit_page(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let config = ctx.config();
    let p = page_or_404(ctx, id).await?;
    let space = repo::space(ctx.db(), &p.space_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let kind = Kind::parse(&p.kind).unwrap_or(Kind::Page);
    let route = space.route_of(&p.path);

    let mut menu_items = vec![
        menu_item(
            "Edit details",
            Action::navigate_as(format!("/admin/pages/{id}/details"), Presentation::Sheet),
        )
        .icon(Icon::Edit),
        menu_item(
            "Who can read it",
            Action::navigate_as(format!("/admin/pages/{id}/settings"), Presentation::Sheet),
        )
        .icon(Icon::Lock),
        menu_item(
            format!("People ({})", p.shares),
            Action::navigate(format!("/admin/pages/{id}/people")),
        )
        .icon(Icon::User),
        menu_item(
            format!("Revisions ({})", p.revisions),
            Action::navigate(format!("/admin/pages/{id}/revisions")),
        )
        .icon(Icon::History),
    ];
    if p.is_published() {
        menu_items.push(
            menu_item(
                "Unpublish",
                Action::call("admin.page.unpublish").param("id", id.to_string()),
            )
            .icon(Icon::Hide)
            .confirm(
                confirm("Unpublish this page?", "Unpublish", "Cancel")
                    .message("Readers will get “not found” until it is published again."),
            ),
        );
    }
    menu_items.push(
        menu_item(
            "Delete",
            Action::call("admin.page.delete").param("id", id.to_string()),
        )
        .icon(Icon::Delete)
        .destructive()
        .confirm(
            confirm("Delete this page?", "Delete", "Cancel")
                .message("The draft and every revision are deleted. This cannot be undone.")
                .destructive(),
        ),
    );

    let state = match (p.is_published(), p.has_changes()) {
        (false, _) => {
            banner(Tone::Neutral, "Not published: only editors can see it.").title("Draft")
        }
        (true, true) => banner(
            Tone::Warning,
            "The draft has changes readers do not see yet.",
        )
        .title("Changed since publishing"),
        (true, false) => banner(Tone::Positive, "Readers see this version.").title("Live"),
    };
    let restricted = p.visibility == Visibility::Restricted.as_str();
    let readers = if restricted {
        format!(
            "Editors and {} {}",
            p.shares,
            if p.shares == 1 { "person" } else { "people" }
        )
    } else {
        "Everyone".to_owned()
    };
    let mut facts = vec![
        ("Space".to_owned(), DisplayValue::text(space.name.clone())),
        ("Kind".to_owned(), DisplayValue::text(kind.label())),
        ("Readers".to_owned(), DisplayValue::text(readers)),
        (
            "Address".to_owned(),
            DisplayValue::text(format!("{}{route}", space.base_path)),
        ),
        (
            "Draft version".to_owned(),
            DisplayValue::number(p.version.into()),
        ),
        (
            "Updated".to_owned(),
            DisplayValue::datetime(rfc3339(p.updated_at), DateStyle::Relative),
        ),
    ];
    if let Some(n) = p.published_number {
        facts.insert(
            5,
            ("Live revision".to_owned(), DisplayValue::number(n.into())),
        );
    }
    if let Some(e) = &p.updated_by_email {
        facts.push(("By".to_owned(), DisplayValue::text(e.clone())));
    }

    let mut links = Vec::new();
    if p.is_published() && kind != Kind::Fragment {
        links.push(
            row("Open the live page")
                .icon(Icon::External)
                .action(Action::open_url_trusted(space.url_of(config, &p.path))),
        );
    }
    if kind == Kind::Fragment {
        links.push(
            row("Copy the embed route")
                .subtitle(route.clone())
                .icon(Icon::Copy)
                .action(Action::copy(route.clone(), "Embed route copied")),
        );
    }

    let mut body = ui![state];
    if restricted {
        body.push(
            banner(
                Tone::Info,
                "Only editors and the people it is shared with can read it, after signing in. It is not listed anywhere.",
            )
            .title("Restricted")
            .button(button(
                "People",
                Action::navigate(format!("/admin/pages/{id}/people")),
            ))
            .into(),
        );
    }
    body.push(
        form(
            "page",
            ui![
                hidden("id", id.to_string()),
                hidden("version", i64::from(p.version)),
                page_editor(ctx, &p),
            ],
        )
        .into(),
    );
    let mut about = ui![key_value(facts)];
    if !links.is_empty() {
        about.push(list(links).into());
    }
    body.push(section("About this page", about).into());
    // Never disabled: what was just typed may not be saved yet, and publishing saves it.
    let publish = button(
        if p.is_published() {
            "Publish changes"
        } else {
            "Publish"
        },
        Action::submit_form("admin.page.publish", "page"),
    )
    .primary()
    .icon(Icon::Check);
    Ok(Screen::push("cms_admin_page", format!("/admin/pages/{id}"))
        .title(p.title.clone())
        .refresh_on([key(), page_key(id)])
        .refresh_on_appear()
        .toolbar(ui![
            icon_button(
                Icon::Show,
                "Preview draft",
                Action::navigate(format!("/admin/pages/{id}/preview"))
            ),
            menu("Page menu", menu_items)
        ])
        .body(body)
        .footer(ui![publish]))
}

fn max_len(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The page as one text (`crate::content::body`), saved while people write. Clients without the editor get
/// the blocks as a list, each with a sheet of its own.
fn page_editor(ctx: &Ctx, p: &repo::Page) -> Editor {
    let config = ctx.config();
    let l = &config.limits.content;
    let field_len = max_len(l.entry_field_chars);
    let short = |name: &str, label: &str, placeholder: &str| {
        editor_field(name, label, EditorFieldKind::Text)
            .placeholder(placeholder)
            .max_len(field_len)
    };
    let mut e = editor("body", "Page text")
        .value(body::to_text(&p.blocks))
        .placeholder("Write, or type / to add something…")
        .max_len(max_len(l.page_chars))
        .page()
        .autosave("admin.page.body", l.autosave_delay_ms)
        .block(
            editor_block("entry", body::label("entry"))
                .description("A role, a school or a project")
                .icon(Icon::Calendar)
                .field(short("title", "Title", "Senior software engineer").required())
                .field(short("org", "Organisation", "Acme"))
                .field(short("place", "Place", "Lisbon"))
                .field(short("start", "From", "Oct 2019"))
                .field(short("end", "To", "now"))
                .field(
                    editor_field("body", "Details", EditorFieldKind::Markdown)
                        .max_len(max_len(l.markdown_chars)),
                ),
        )
        .block(
            editor_block("tags", body::label("tags"))
                .description("A row of short words, like skills")
                .icon(Icon::Tag)
                .field(short("label", "Label", "Languages"))
                .field(
                    editor_field("items", "Items", EditorFieldKind::List)
                        .help("One per line, or separated by commas.")
                        .required()
                        .max_len(max_len(l.tag_chars))
                        .max_items(max_len(l.tags_per_block)),
                ),
        )
        .block(
            editor_block("fragment", body::label("fragment"))
                .description("A piece kept in one place and shown on many pages")
                .icon(Icon::Link)
                .field(
                    editor_field("path", "Path", EditorFieldKind::Text)
                        .placeholder("blocks/listing-tips")
                        .help("A fragment of this space; its published version is shown here.")
                        .required()
                        .max_len(max_len(l.path_chars)),
                ),
        )
        .block(
            editor_block("bui", body::label("bui"))
                .description("Buttons, banners and cards, as JSON")
                .icon(Icon::Grid)
                .field(
                    editor_field("component", "Component (JSON)", EditorFieldKind::Component)
                        .placeholder(r#"{"type": "banner", "tone": "info", "text": "…"}"#)
                        .help("One component of bui/contracts/bui.schema.json; no forms or inputs.")
                        .required(),
                ),
        )
        .fallback(block_list(config, p));
    if let Some(images) = page_images(ctx) {
        e = e.images(images);
    }
    e
}

/// Picture uploads for pages, for people who may.
fn page_images(ctx: &Ctx) -> Option<EditorImages> {
    let l = &ctx.config().limits.images;
    ctx.viewer
        .as_ref()
        .filter(|v| v.can(crate::media_routes::UPLOAD))
        .map(|_| EditorImages {
            endpoint: "/v1/media".into(),
            max_bytes: l.max_original_bytes,
            accepted_types: l.accepted_content_types.clone(),
        })
}

/// The page's blocks one by one, for clients without the editor.
fn block_list(config: &crate::config::Config, p: &repo::Page) -> Component {
    let id = p.id;
    let max = config.limits.content.excerpt_chars;
    let block_rows = p
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            row(format!("{} · {}", i + 1, block_label(b)))
                .subtitle(excerpt(b, max))
                .action(Action::navigate_as(
                    format!("/admin/pages/{id}/blocks/{i}"),
                    Presentation::Sheet,
                ))
        })
        .collect();
    let add = |t: &str, label: &str, icon: Icon| {
        row(label).icon(icon).action(Action::navigate_as(
            format!("/admin/pages/{id}/blocks/new?type={t}"),
            Presentation::Sheet,
        ))
    };
    vstack(ui![
        section(
            "Blocks",
            ui![list(block_rows).empty(
                empty_state("No blocks yet")
                    .icon(Icon::Edit)
                    .message("Add Markdown for prose, a BUI component for anything else.")
            )],
        ),
        section(
            "Add a block",
            ui![list(vec![
                add("markdown", "Markdown", Icon::Edit),
                add("bui", "BUI component", Icon::Grid),
                add("fragment", "Fragment of this space", Icon::Link),
                add(
                    "entry",
                    "Entry (a role, a school, a project)",
                    Icon::Calendar
                ),
                add("tags", "Tags (skills)", Icon::Tag),
            ])],
        ),
    ])
    .into()
}

fn block_label(b: &Block) -> &'static str {
    match b {
        Block::Markdown { .. } => "Markdown",
        other => body::label(other.type_name()),
    }
}

async fn details(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let p = page_or_404(ctx, id).await?;
    let mut children = ui![
        hidden("id", id.to_string()),
        hidden("version", i64::from(p.version)),
        kind_choice(Kind::parse(&p.kind).unwrap_or(Kind::Page)),
    ];
    children.extend(meta_fields(ctx, &p.path, &p.title, &p.summary));
    children.extend(layout_fields(ctx, &p.layout));
    Ok(
        Screen::sheet("cms_admin_details", format!("/admin/pages/{id}/details"))
            .title("Details")
            .refresh_on([page_key(id)])
            .body(ui![
                form("details", children).on_submit(Action::submit("admin.page.update"))
            ])
            .footer(ui![button(
                "Save",
                Action::submit_form("admin.page.update", "details")
            )
            .primary()]),
    )
}

async fn settings(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let p = page_or_404(ctx, id).await?;
    let route = format!("/admin/pages/{id}/settings");
    let screen = Screen::sheet("cms_admin_settings", route)
        .title("Who can read it")
        .refresh_on([page_key(id)]);
    if Kind::parse(&p.kind) == Some(Kind::Fragment) {
        return Ok(screen.body(ui![
            text("Fragments are shown inside other pages, so they are as visible as the page showing them. Restrict that page instead.")
                .tone(TextTone::Secondary)
        ]));
    }
    let visibility = Visibility::parse(&p.visibility).unwrap_or(Visibility::Public);
    let options = Visibility::ALL
        .into_iter()
        .map(|v| {
            option(v.as_str(), v.label()).detail(match v {
                Visibility::Public => "Anyone with the address; posts are listed on the blog.",
                Visibility::Restricted => {
                    "Editors and the people you add, after signing in. Not listed anywhere."
                }
            })
        })
        .collect();
    Ok(screen
        .body(ui![
            form(
                "settings",
                ui![
                    hidden("id", id.to_string()),
                    choice("visibility", "Readers", options)
                        .style(ChoiceStyle::List)
                        .value(visibility.as_str())
                        .required(),
                ]
            )
            .on_submit(Action::submit("admin.page.settings")),
            text("Takes effect at once, without publishing.")
                .style(TextStyle::Caption)
                .tone(TextTone::Secondary),
        ])
        .footer(ui![button(
            "Save",
            Action::submit_form("admin.page.settings", "settings")
        )
        .primary()]))
}

async fn people(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let config = ctx.config();
    let p = page_or_404(ctx, id).await?;
    let limit = config.limits.content.shares_per_page;
    let shares = repo::shares(ctx.db(), id, limit).await?;
    let max = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut body = Vec::new();
    if p.visibility != Visibility::Restricted.as_str() {
        body.push(
            banner(
                Tone::Neutral,
                "This page is public: everyone can read it. The people here matter once it is restricted.",
            )
            .button(button(
                "Restrict it",
                Action::navigate_as(format!("/admin/pages/{id}/settings"), Presentation::Sheet),
            ))
            .into(),
        );
    }
    body.push(
        form(
            "share",
            ui![
                hidden("id", id.to_string()),
                text_field("email", "Email")
                    .placeholder("someone@example.com")
                    .help("They read it after signing in with this email. Someone new gets an account waiting for them.")
                    .keyboard(bui::Keyboard::Email)
                    .autocapitalise(bui::Autocapitalise::None)
                    .required()
                    .max_len(max(config.limits.content.email_chars)),
                button("Add", Action::submit("admin.share.add"))
                    .primary()
                    .icon(Icon::Add),
            ],
        )
        .on_submit(Action::submit("admin.share.add"))
        .into(),
    );
    let people: Vec<Component> = shares
        .into_iter()
        .map(|s| {
            let by = s.added_by_email.unwrap_or_else(|| "an editor".into());
            card(ui![hstack(ui![
                vstack(ui![
                    text(s.email.clone()),
                    text(format!("Added by {by}"))
                        .style(TextStyle::Caption)
                        .tone(TextTone::Secondary),
                ])
                .spacing(bui::Spacing::Xs),
                spacer(),
                button(
                    "Remove",
                    Action::call("admin.share.remove")
                        .param("id", id.to_string())
                        .param("user_id", s.user_id.to_string()),
                )
                .destructive()
                .confirm(
                    confirm(
                        format!("Stop sharing with {}?", s.email),
                        "Remove",
                        "Cancel"
                    )
                    .message("They can no longer read this page.")
                    .destructive()
                ),
            ])
            .align(bui::Align::Centre)])
            .into()
        })
        .collect();
    body.push(if people.is_empty() {
        empty_state("Not shared with anyone")
            .icon(Icon::User)
            .message("Add someone by email above.")
            .into()
    } else {
        section(format!("Shared with ({})", people.len()), people).into()
    });
    Ok(
        Screen::push("cms_admin_people", format!("/admin/pages/{id}/people"))
            .title(format!("People · {}", p.title))
            .refresh_on([key(), page_key(id)])
            .body(body),
    )
}

async fn block_editor(
    ctx: &Ctx,
    id: Uuid,
    index: Option<usize>,
    new_type: &str,
) -> Result<Screen, ApiError> {
    let l = &ctx.config().limits.content;
    let p = page_or_404(ctx, id).await?;
    let existing = match index {
        Some(i) => Some(p.blocks.get(i).ok_or(ApiError::NotFound)?),
        None => None,
    };
    let kind: &str = match existing {
        Some(b) => b.type_name(),
        None => new_type,
    };
    let max = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let fields: Vec<Component> = match (kind, existing) {
        ("markdown", b) => {
            let value = match b {
                Some(Block::Markdown { text }) => text.as_str(),
                _ => "",
            };
            ui![text_area("text", "Markdown")
                .value(value)
                .help("Headings, **bold**, *italic*, [links](/pages/x), lists, > quotes, code, ![images](https://…) and ---.")
                .required()
                .max_len(max(l.markdown_chars))
                .lines(16)]
        }
        ("entry", b) => {
            let e = match b {
                Some(Block::Entry(e)) => e.clone(),
                _ => Entry::default(),
            };
            let short = |name: &str, label: &str, value: &str| {
                text_field(name, label)
                    .value(value)
                    .max_len(max(l.entry_field_chars))
            };
            ui![
                short("title", "Title", &e.title)
                    .placeholder("Senior software engineer")
                    .help("The role, degree or project.")
                    .required(),
                short("org", "Organisation", &e.org).placeholder("Acme"),
                short("place", "Place", &e.place).placeholder("Lisbon"),
                hstack(ui![
                    short("start", "From", &e.start).placeholder("Oct 2019"),
                    short("end", "To", &e.end).placeholder("now"),
                ]),
                text_area("body", "Details (Markdown)")
                    .value(e.body)
                    .help("Usually a list: one line per achievement, starting with -.")
                    .max_len(max(l.markdown_chars))
                    .lines(10),
            ]
        }
        ("tags", b) => {
            let (label, items) = match b {
                Some(Block::Tags { label, items }) => (label.clone(), items.join("\n")),
                _ => (String::new(), String::new()),
            };
            ui![
                text_field("label", "Label")
                    .value(label)
                    .placeholder("Languages")
                    .max_len(max(l.entry_field_chars)),
                text_area("items", "Items")
                    .value(items)
                    .help(format!(
                        "One per line (or separated by commas), at most {}.",
                        l.tags_per_block
                    ))
                    .required()
                    .lines(8),
            ]
        }
        ("bui", b) => {
            let value = match b {
                Some(Block::Bui { component }) => {
                    serde_json::to_string_pretty(component).unwrap_or_default()
                }
                _ => String::new(),
            };
            ui![text_area("json", "BUI component (JSON)")
                .value(value)
                .placeholder(r#"{"type": "banner", "tone": "info", "text": "…"}"#)
                .help("One component of bui/contracts/bui.schema.json; no forms or inputs.")
                .required()
                .lines(16)]
        }
        ("fragment", b) => {
            let value = match b {
                Some(Block::Fragment { path }) => path.as_str(),
                _ => "",
            };
            ui![text_field("path", "Fragment path")
                .value(value)
                .placeholder("blocks/listing-tips")
                .help("A fragment of this space; its published blocks are included here.")
                .autocapitalise(bui::Autocapitalise::None)
                .required()
                .pattern(
                    PATH_PATTERN,
                    "Use lower-case letters and digits, words joined by - and segments by /.",
                )]
        }
        _ => return Err(ApiError::NotFound),
    };
    let index_value = index.map_or(-1, |i| i64::try_from(i).unwrap_or(-1));
    let route = match index {
        Some(i) => format!("/admin/pages/{id}/blocks/{i}"),
        None => format!("/admin/pages/{id}/blocks/new?type={kind}"),
    };
    let mut screen = Screen::sheet("cms_admin_block", route)
        .title(match index {
            Some(i) => format!("Block {}", i + 1),
            None => "New block".to_owned(),
        })
        .detents([bui::Detent::Large])
        .body(ui![form("block", {
            let mut children = ui![
                hidden("id", id.to_string()),
                hidden("version", i64::from(p.version)),
                hidden("index", index_value),
                hidden("type", kind),
            ];
            children.extend(fields);
            children
        })
        .on_submit(Action::submit("admin.block.save"))])
        .footer(ui![button(
            "Save",
            Action::submit_form("admin.block.save", "block")
        )
        .primary()]);
    if let Some(i) = index {
        let call = |action: &str| {
            Action::call(action)
                .param("id", id.to_string())
                .param("version", i64::from(p.version))
                .param("index", index_value)
        };
        let mut items = Vec::new();
        if i > 0 {
            items.push(menu_item(
                "Move up",
                call("admin.block.move").param("direction", "up"),
            ));
        }
        if i + 1 < p.blocks.len() {
            items.push(menu_item(
                "Move down",
                call("admin.block.move").param("direction", "down"),
            ));
        }
        items.push(
            menu_item("Delete block", call("admin.block.delete"))
                .icon(Icon::Delete)
                .destructive()
                .confirm(confirm("Delete this block?", "Delete", "Cancel").destructive()),
        );
        screen = screen.toolbar(ui![menu("Block menu", items)]);
    }
    Ok(screen)
}

async fn preview(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let p = page_or_404(ctx, id).await?;
    let space = repo::space(ctx.db(), &p.space_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let includes = render::includes(ctx.db(), &space.id, &p.blocks).await?;
    let notice = match p.published_number {
        Some(n) => format!("Draft preview. Readers see revision {n}."),
        None => "Draft preview. Not published yet.".to_owned(),
    };
    let screen = render::page_screen(
        ctx.config(),
        &PageView {
            space: &space,
            path: &p.path,
            route: format!("/admin/pages/{id}/preview"),
            presentation: Presentation::Push,
            page_id: id,
            kind: Kind::parse(&p.kind).unwrap_or(Kind::Page),
            title: &p.title,
            summary: &p.summary,
            blocks: &p.blocks,
            layout: &p.layout,
            first_published_at: None,
            notice: Some(notice),
            shareable: false,
        },
        &includes,
    );
    Ok(screen)
}

async fn revisions(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let p = page_or_404(ctx, id).await?;
    let limit = ctx.config().limits.content.revisions_listed;
    let rows = repo::revisions(ctx.db(), id, limit)
        .await?
        .into_iter()
        .map(|r| {
            let mut row = row(format!("Revision {}", r.number))
                .subtitle(format!(
                    "{} · {}",
                    r.title,
                    r.published_by_email.unwrap_or_else(|| "seed".into())
                ))
                .trailing_value(DisplayValue::datetime(
                    rfc3339(r.published_at),
                    DateStyle::DateTime,
                ))
                .action(Action::navigate(format!("/admin/revisions/{}", r.id)));
            if r.live {
                row = row.badge(badge("Live", Tone::Positive));
            }
            row
        })
        .collect();
    Ok(Screen::push(
        "cms_admin_revisions",
        format!("/admin/pages/{id}/revisions"),
    )
    .title(format!("Revisions of {}", p.title))
    .refresh_on([key(), page_key(id)])
    .body(ui![list(rows).empty(
        empty_state("Never published")
            .icon(Icon::History)
            .message("Each publish keeps a revision you can go back to.")
    )]))
}

async fn revision(ctx: &Ctx, id: Uuid) -> Result<Screen, ApiError> {
    let r = repo::revision(ctx.db(), id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let p = page_or_404(ctx, r.page_id).await?;
    let space = repo::space(ctx.db(), &p.space_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let includes = render::includes(ctx.db(), &space.id, &r.blocks).await?;
    let mut notice = format!("Revision {}.", r.number);
    if r.live {
        notice.push_str(" Readers see this one.");
    }
    let screen = render::page_screen(
        ctx.config(),
        &PageView {
            space: &space,
            path: &p.path,
            route: format!("/admin/revisions/{id}"),
            presentation: Presentation::Push,
            page_id: p.id,
            kind: Kind::parse(&r.kind).unwrap_or(Kind::Page),
            title: &r.title,
            summary: &r.summary,
            blocks: &r.blocks,
            // A revision reads as a web page with its notice; the draft preview shows the print.
            layout: &Layout::default(),
            first_published_at: Some(r.published_at),
            notice: Some(notice),
            shareable: false,
        },
        &includes,
    );
    Ok(screen.footer(ui![button(
        "Restore to the draft",
        Action::call("admin.revision.restore")
            .param("revision", id.to_string())
            .param("version", i64::from(p.version))
    )
    .icon(Icon::History)
    .confirm(
        confirm("Restore this revision?", "Restore", "Cancel").message(
            "The draft's kind, title, summary and blocks are replaced. Publish to show it."
        )
    )]))
}

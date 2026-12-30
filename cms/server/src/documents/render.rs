//! A document as BUI: its template's view nodes (cms/docs/content-templates.md §2.4), and the form
//! generated from its fields (§5). Pure, so it is tested without a database.

use std::collections::HashMap;

use bui::{
    Action, Colour, Component, DateStyle, DisplayValue, FormValue, Icon, Island, Params, Screen,
    Tone,
    build::*,
    components::{Autocapitalise, Keyboard, RowLeading},
    islands::{ColourPickerProps, ImageUploadProps, TilePreviewProps},
    validate::{UrlUse, check_url},
};
use serde_json::Value;
use uuid::Uuid;

use super::repo::{Doc, ImageRow};
use crate::{
    config::Config,
    content::{
        policy,
        render::{prose, rfc3339},
    },
    templates::{Field, FieldType, NodeKind, Template, validate},
};

/// The form's id (one form per screen).
pub const FORM: &str = "document";
/// Accent colour of a preview before anything is chosen: an empty tile (docs/baldosa-logo/README.md).
const DEFAULT_ACCENT: &str = "#1F2A24";

/// The URL of a picture variant, when it can be shown.
pub fn picture_url(config: &Config, img: Option<&ImageRow>, id: Uuid, size: u32) -> Option<String> {
    img.filter(|i| i.status == "ready" && i.withdrawn_at.is_none())
        .map(|_| config.variant_url(id, size))
}

fn largest(config: &Config) -> u32 {
    config
        .limits
        .images
        .variant_sizes_px
        .last()
        .copied()
        .unwrap_or(256)
}

fn str_of<'a>(doc: &'a Doc, field: Option<&str>) -> Option<&'a str> {
    field
        .and_then(|f| doc.data.get(f))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn host_of(url: &str) -> String {
    url.split_once("://")
        .map_or(url, |(_, r)| r)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(url)
        .to_owned()
}

/// What a view screen needs.
pub struct View<'a> {
    pub template: &'a Template,
    pub doc: &'a Doc,
    pub images: &'a HashMap<Uuid, ImageRow>,
    /// The route the screen answers (the host app's, when mounted).
    pub route: String,
    /// The owner looks: an Edit button to this route, and the moderation banner.
    pub edit_route: Option<String>,
}

/// The document's view nodes as components.
pub fn body(config: &Config, v: &View<'_>) -> Vec<Component> {
    let t = v.template;
    let doc = v.doc;
    let accent = t
        .fields
        .iter()
        .find(|f| f.kind == FieldType::Colour)
        .and_then(|f| str_of(doc, Some(&f.name)))
        .and_then(Colour::parse);
    let mut out: Vec<Component> = Vec::new();
    let mut rows: Vec<Component> = Vec::new();
    let flush = |rows: &mut Vec<Component>, out: &mut Vec<Component>| {
        if !rows.is_empty() {
            out.push(group(std::mem::take(rows)).into());
        }
    };
    for node in &t.view {
        let field = node.field.as_deref();
        let label = |default: &str| node.label.clone().unwrap_or_else(|| default.to_owned());
        match node.node {
            NodeKind::Contact | NodeKind::Owner => {}
            _ => flush(&mut rows, &mut out),
        }
        match node.node {
            NodeKind::Hero => {
                let ids = field
                    .map(|f| validate::image_ids(&doc.data, f))
                    .unwrap_or_default();
                if let Some(id) = ids.first() {
                    let img = v.images.get(id);
                    let alt = t
                        .title_field()
                        .and_then(|f| str_of(doc, Some(&f.name)))
                        .unwrap_or(&t.name)
                        .to_owned();
                    let colour = accent.clone().or_else(|| {
                        img.and_then(|i| i.accent_color.as_deref())
                            .and_then(Colour::parse)
                    });
                    match picture_url(config, img, *id, largest(config)) {
                        Some(url) => {
                            let mut i = image(url, alt);
                            if let Some(c) = colour {
                                i = i.placeholder(c);
                            }
                            out.push(i.into());
                        }
                        None => {
                            if let Some(c) = colour {
                                out.push(colour_swatch(c).label("Picture on its way").into());
                            }
                        }
                    }
                }
            }
            NodeKind::Gallery => {
                let ids = field
                    .map(|f| validate::image_ids(&doc.data, f))
                    .unwrap_or_default();
                let pics: Vec<Component> = ids
                    .iter()
                    .skip(node.from.unwrap_or(0))
                    .filter_map(|id| {
                        picture_url(config, v.images.get(id), *id, largest(config))
                            .map(|u| image(u, "Picture").into())
                    })
                    .collect();
                if !pics.is_empty() {
                    out.push(section(label("Pictures"), pics).into());
                }
            }
            NodeKind::Title => {
                if let Some(s) = str_of(doc, field) {
                    out.push(title(s).into());
                }
            }
            NodeKind::Text => {
                if let Some(s) = str_of(doc, field) {
                    out.push(text(s).into());
                }
            }
            NodeKind::Markdown => {
                if let Some(s) = str_of(doc, field) {
                    out.extend(prose(config, s));
                }
            }
            NodeKind::Link => {
                if let Some(s) = str_of(doc, field) {
                    // The address itself is the label, so that nobody has to guess where it leads.
                    let shown = node.label.clone().unwrap_or_else(|| host_of(s));
                    if check_url(s, UrlUse::External, &policy(config)).is_ok() {
                        let go = Action::open_published_url(s);
                        out.push(button(shown, go).icon(Icon::External).into());
                    } else {
                        out.push(text(shown).into());
                    }
                }
            }
            NodeKind::Contact => {
                if let Some(s) = str_of(doc, field) {
                    let mut r = row(label("Contact")).icon(Icon::Mail).subtitle(s);
                    let mailto = format!("mailto:{s}");
                    if s.contains('@')
                        && !s.starts_with('@')
                        && check_url(&mailto, UrlUse::External, &policy(config)).is_ok()
                    {
                        r = r.action(Action::open_url(mailto));
                    }
                    rows.push(r.into());
                }
            }
            NodeKind::Owner => {
                let name = doc
                    .owner_name
                    .clone()
                    .filter(|n| !n.trim().is_empty())
                    .unwrap_or_else(|| "A member".to_owned());
                rows.push(
                    row(name.clone())
                        .leading(RowLeading::Avatar { name, url: None })
                        .subtitle(label("Owner"))
                        .into(),
                );
            }
            NodeKind::Facts => {
                let items: Vec<(String, DisplayValue)> = node
                    .fields
                    .iter()
                    .filter_map(|n| {
                        let f = t.field(n)?;
                        let v = doc.data.get(n)?;
                        let shown = match v {
                            Value::String(s) if f.kind == FieldType::Choice => f
                                .options
                                .iter()
                                .find(|o| &o.value == s)
                                .map_or_else(|| s.clone(), |o| o.label.clone()),
                            Value::String(s) => s.clone(),
                            Value::Bool(b) => if *b { "Yes" } else { "No" }.to_owned(),
                            Value::Number(n) => n.to_string(),
                            _ => return None,
                        };
                        Some((f.label.clone(), DisplayValue::text(shown)))
                    })
                    .collect();
                if !items.is_empty() {
                    out.push(key_value(items).into());
                }
            }
            NodeKind::Divider => out.push(divider().into()),
        }
    }
    flush(&mut rows, &mut out);
    out
}

/// The document on its own screen.
pub fn view_screen(config: &Config, v: &View<'_>) -> Screen {
    let t = v.template;
    let doc = v.doc;
    let name = t
        .title_field()
        .and_then(|f| str_of(doc, Some(&f.name)))
        .unwrap_or(&t.name)
        .to_owned();
    let mut body: Vec<Component> = Vec::new();
    if v.edit_route.is_some() && doc.hidden_at.is_some() {
        body.push(
            banner(
                Tone::Danger,
                doc.hidden_reason
                    .clone()
                    .unwrap_or_else(|| "A moderator hid this. Only you can see it.".into()),
            )
            .title("Hidden by a moderator")
            .into(),
        );
    }
    body.extend(body_of(config, v));
    let mut screen = Screen::push("content_document", v.route.clone())
        .title(name)
        .refresh_on([super::key(doc.id)])
        .body(body);
    if let Some(edit) = &v.edit_route {
        screen = screen.toolbar(ui![icon_button(
            Icon::Edit,
            format!("Edit {}", t.noun()),
            Action::navigate(edit.clone())
        )]);
    }
    screen
}

fn body_of(config: &Config, v: &View<'_>) -> Vec<Component> {
    let b = body(config, v);
    if b.is_empty() {
        vec![
            empty_state("Nothing here yet")
                .message(format!("This {} is empty.", v.template.noun()))
                .into(),
        ]
    } else {
        b
    }
}

fn value_text(values: &Params, name: &str) -> String {
    match values.get(name) {
        Some(FormValue::Text(s)) => s.clone(),
        Some(FormValue::Integer(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn value_list(values: &Params, name: &str) -> Vec<String> {
    match values.get(name) {
        Some(FormValue::List(l)) => l.clone(),
        Some(FormValue::Text(s)) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn input(config: &Config, f: &Field, values: &Params) -> Component {
    let limits = &config.limits.documents;
    let img = &config.limits.images;
    match f.kind {
        FieldType::Image | FieldType::Images => {
            let ids = value_list(values, &f.name);
            native(
                Island::ImageUpload(ImageUploadProps {
                    name: f.name.clone(),
                    label: f.label.clone(),
                    value: ids.clone(),
                    min: f.min_images(),
                    max: f.max_images(limits),
                    min_crop_px: img.min_crop_px,
                    max_bytes: img.max_original_bytes,
                    accepted_types: img.accepted_content_types.clone(),
                }),
                vstack(ui![
                    caption("Adding or reordering pictures needs an up-to-date app."),
                    hidden(f.name.clone(), ids),
                ]),
            )
            .into()
        }
        FieldType::Colour => {
            let value = Colour::parse(&value_text(values, &f.name));
            let mut fallback = text_field(f.name.clone(), f.label.clone())
                .value(value.clone().map(|c| c.0).unwrap_or_default())
                .placeholder("#1A2B3C")
                .autocapitalise(Autocapitalise::Characters)
                .pattern(
                    "^(#[0-9A-Fa-f]{6})?$",
                    "Use a colour like #1A2B3C, or leave it empty.",
                );
            if let Some(h) = &f.help {
                fallback = fallback.help(h.clone());
            }
            native(
                Island::ColourPicker(ColourPickerProps {
                    name: f.name.clone(),
                    label: f.label.clone(),
                    value,
                    required: f.required,
                }),
                fallback,
            )
            .into()
        }
        FieldType::Choice => {
            let mut c = choice(
                f.name.clone(),
                f.label.clone(),
                f.options
                    .iter()
                    .map(|o| option(o.value.clone(), o.label.clone()))
                    .collect(),
            );
            let v = value_text(values, &f.name);
            if !v.is_empty() {
                c = c.value(v);
            }
            if f.required {
                c = c.required();
            }
            c.into()
        }
        FieldType::Boolean => toggle(
            f.name.clone(),
            f.label.clone(),
            matches!(values.get(&f.name), Some(FormValue::Bool(true))),
        )
        .into(),
        FieldType::Number => {
            let min = f.min.unwrap_or(0);
            let max = f.max.unwrap_or(i64::from(i32::MAX));
            let v = match values.get(&f.name) {
                Some(FormValue::Integer(n)) => *n,
                _ => min,
            };
            let mut s = stepper(f.name.clone(), f.label.clone(), min, max, v.clamp(min, max));
            if let Some(step) = f.step.filter(|s| *s > 0) {
                s = s.step(step);
            }
            s.into()
        }
        FieldType::Markdown => {
            let mut e = editor(f.name.clone(), f.label.clone())
                .value(value_text(values, &f.name))
                .max_len(f.max_chars(limits))
                .lines(f.lines.unwrap_or(5));
            if f.required {
                e = e.required();
            }
            if let Some(h) = &f.help {
                e = e.help(h.clone());
            }
            if let Some(p) = &f.placeholder {
                e = e.placeholder(p.clone());
            }
            e.into()
        }
        FieldType::LongText => {
            let mut a = text_area(f.name.clone(), f.label.clone())
                .value(value_text(values, &f.name))
                .max_len(f.max_chars(limits))
                .lines(f.lines.unwrap_or(5));
            if f.required {
                a = a.required();
            }
            if let Some(h) = &f.help {
                a = a.help(h.clone());
            }
            if let Some(p) = &f.placeholder {
                a = a.placeholder(p.clone());
            }
            a.into()
        }
        _ => {
            let mut tf = text_field(f.name.clone(), f.label.clone())
                .value(value_text(values, &f.name))
                .max_len(f.max_chars(limits));
            if let Some(m) = f.min_len {
                tf = tf.min_len(m);
            }
            if f.required {
                tf = tf.required();
            }
            match f.kind {
                FieldType::Url => {
                    tf = tf
                        .keyboard(Keyboard::Url)
                        .autocapitalise(Autocapitalise::None)
                        .placeholder(f.placeholder.clone().unwrap_or("example.org".into()));
                }
                FieldType::Email => {
                    tf = tf
                        .keyboard(Keyboard::Email)
                        .autocapitalise(Autocapitalise::None);
                }
                _ => {
                    tf = tf.autocapitalise(Autocapitalise::Sentences);
                    if let Some(p) = &f.placeholder {
                        tf = tf.placeholder(p.clone());
                    }
                }
            }
            if let Some(h) = &f.help {
                tf = tf.help(h.clone());
            }
            tf.into()
        }
    }
}

/// The form generated from `template`, filled with `values`; `extra` are hidden inputs (the
/// document id and version).
pub fn form_of(
    config: &Config,
    template: &Template,
    fields: Vec<&Field>,
    values: &Params,
    images: &HashMap<Uuid, ImageRow>,
    extra: Vec<(String, FormValue)>,
    action_id: &str,
) -> bui::components::Form {
    let mut children: Vec<Component> = extra
        .into_iter()
        .map(|(k, v)| hidden(k, v).into())
        .collect();
    if let Some(p) = &template.form.preview {
        let first = value_list(values, &p.image)
            .first()
            .and_then(|s| s.parse::<Uuid>().ok());
        let first_img = first.and_then(|id| images.get(&id));
        let chosen = p
            .accent
            .as_deref()
            .and_then(|a| Colour::parse(&value_text(values, a)));
        let colour = chosen
            .or_else(|| {
                first_img
                    .and_then(|i| i.accent_color.as_deref())
                    .and_then(Colour::parse)
            })
            .unwrap_or_else(|| Colour(DEFAULT_ACCENT.to_owned()));
        let title_value = value_text(values, &p.title);
        children.push(
            native(
                Island::TilePreview(TilePreviewProps {
                    accent_color: colour.clone(),
                    image_url: first
                        .and_then(|id| picture_url(config, first_img, id, largest(config))),
                    alt: if title_value.is_empty() {
                        format!("Your {}", template.noun())
                    } else {
                        title_value
                    },
                    live: true,
                }),
                colour_swatch(colour).label("Colour"),
            )
            .into(),
        );
    }
    for f in fields {
        children.push(input(config, f, values));
    }
    form(FORM, children).on_submit(Action::submit(action_id))
}

/// The edit (or new) screen.
#[allow(clippy::too_many_arguments)]
pub fn editor_screen(
    template: &Template,
    form: bui::components::Form,
    route: String,
    action_id: &str,
    doc: Option<&Doc>,
    view_route: Option<String>,
    delete: bool,
) -> Screen {
    let mut body: Vec<Component> = Vec::new();
    if let Some(d) = doc.filter(|d| d.hidden_at.is_some()) {
        body.push(
            banner(
                Tone::Danger,
                d.hidden_reason
                    .clone()
                    .unwrap_or_else(|| "A moderator hid this. Only you can see it.".into()),
            )
            .title("Hidden by a moderator")
            .into(),
        );
    }
    body.push(form.into());
    // A new document's short form is all there is to do on its screen.
    let new = template.form.new.as_ref().filter(|_| doc.is_none());
    if let Some(tips) = template.form.tips.as_ref().filter(|_| new.is_none()) {
        body.push(
            section(
                "Tips",
                vec![
                    embed(
                        format!("/pages/{tips}"),
                        caption("Tips are not available right now."),
                    )
                    .id(format!("cms-{}", tips.replace('/', "-")))
                    .into(),
                ],
            )
            .into(),
        );
    }
    if let (Some(d), true) = (doc, delete) {
        body.push(
            section(
                "",
                ui![button(
                    format!("Delete {}", template.noun()),
                    Action::call("content.document.delete")
                        .param("id", d.id.to_string())
                        .param("version", d.version)
                )
                .destructive()
                .confirm(
                    confirm(
                        format!("Delete this {}?", template.noun()),
                        "Delete",
                        "Keep"
                    )
                    .message("This cannot be undone.")
                    .destructive()
                )],
            )
            .into(),
        );
    }
    let mut refresh = vec![super::list_key(&template.id)];
    if let Some(d) = doc {
        refresh.push(super::key(d.id));
    }
    let title = if doc.is_some() {
        format!("Edit {}", template.noun())
    } else {
        new.map_or_else(|| format!("New {}", template.noun()), |n| n.title.clone())
    };
    let submit = new
        .map(|n| n.submit_label.clone())
        .or_else(|| template.form.submit_label.clone())
        .unwrap_or_else(|| "Save".into());
    let mut s = Screen::push(
        if doc.is_some() {
            "content_edit"
        } else {
            "content_new"
        },
        route,
    )
    .title(title)
    // All of the form in view, also beside a phone's keyboard.
    .detents([bui::Detent::Large])
    .refresh_on(refresh)
    .body(body)
    .footer(ui![button(submit, Action::submit_form(action_id, FORM))
        .primary()
        .icon(Icon::Check)]);
    if let Some(r) = view_route {
        s = s.toolbar(ui![icon_button(
            Icon::Image,
            "Preview",
            Action::navigate(r)
        )]);
    }
    s
}

/// One document in a list: its title, picture and when it changed.
pub fn list_row(
    config: &Config,
    template: &Template,
    doc: &Doc,
    images: &HashMap<Uuid, ImageRow>,
    action: Action,
) -> bui::components::Row {
    let name = template
        .title_field()
        .and_then(|f| str_of(doc, Some(&f.name)))
        .map_or_else(|| format!("Untitled {}", template.noun()), str::to_owned);
    let mut r = row(name)
        .action(action)
        .trailing_value(DisplayValue::datetime(
            rfc3339(doc.updated_at),
            DateStyle::Date,
        ));
    if let Some(f) = template.image_field()
        && let Some(id) = validate::image_ids(&doc.data, &f.name).first()
        && let Some(url) = picture_url(
            config,
            images.get(id),
            *id,
            config
                .limits
                .images
                .variant_sizes_px
                .first()
                .copied()
                .unwrap_or(64),
        )
    {
        r = r.leading(RowLeading::Image {
            url,
            alt: "Picture".into(),
            large: false,
        });
    }
    if doc.hidden_at.is_some() {
        r = r.subtitle("Hidden by a moderator");
    }
    r
}

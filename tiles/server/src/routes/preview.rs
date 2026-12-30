//! `GET /v1/preview/@x,y`: what a link to a tile looks like in a message (ADR-0071). The gateway asks for it when
//! the program that reads the link is one that draws previews; everybody else gets the app. Public: it says only
//! what the wall shows.

use axum::{
    extract::{Path, State},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use tiles_core::grid::{format_deep_link, parse_deep_link};
use time::OffsetDateTime;

use crate::{
    app::AppState,
    error::ApiError,
    repo::{rentals, tiles, world},
    ui::screens::tile::SheetUrls,
};

/// What one preview says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Preview {
    title: String,
    text: String,
    image: String,
    /// The picture is the wide one of the wall, not a tile's square.
    wide: bool,
    url: String,
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// A page of nothing but a head: programs read it, people never see it.
fn html(p: &Preview) -> String {
    let card = if p.wide {
        "summary_large_image"
    } else {
        "summary"
    };
    let (title, text) = (escape(&p.title), escape(&p.text));
    let (image, url) = (escape(&p.image), escape(&p.url));
    format!(
        r#"<!doctype html>
<html lang="en-GB">
<head>
<meta charset="utf-8">
<title>{title}</title>
<link rel="canonical" href="{url}">
<meta name="description" content="{text}">
<meta property="og:site_name" content="Baldosa">
<meta property="og:type" content="website">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{text}">
<meta property="og:url" content="{url}">
<meta property="og:image" content="{image}">
<meta name="twitter:card" content="{card}">
</head>
<body><a href="{url}">{title}</a></body>
</html>
"#
    )
}

/// `/v1/preview/{at}`: `at` is the deep link without its slash (`@3,-4`).
pub async fn get_preview(
    State(state): State<AppState>,
    Path(at): Path<String>,
) -> Result<Response, ApiError> {
    let db = &state.db;
    let link = parse_deep_link(&format!("/{at}")).map_err(|_| ApiError::NotFound)?;
    let bounds = world::get(db)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .ok_or(ApiError::NotFound)?
        .bounds;
    let (x, y) = bounds.canonical(link.x.into(), link.y.into());
    let urls = SheetUrls::from(state.config.as_ref());
    let site = urls.web_base_url.split("/tiles").next().unwrap_or_default();
    let now = OffsetDateTime::now_utc();
    let free_next_door = async {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = bounds.canonical(i64::from(x) + dx, i64::from(y) + dy);
            if rentals::blocking(db, nx, ny, now).await?.is_none() {
                return Ok::<_, sqlx::Error>(true);
            }
        }
        Ok(false)
    };
    let shown = tiles::shown(db, x, y).await?;
    let (title, text) = match &shown {
        Some(t) => (
            t.title.clone(),
            if free_next_door.await? {
                "There\u{2019}s a free tile next door."
            } else {
                "On Baldosa, a wall anyone can hang a picture on."
            },
        ),
        None => (
            "A wall anyone can hang a picture on".to_owned(),
            "Your first tile is free.",
        ),
    };
    let picture = shown
        .and_then(|t| t.image)
        .map(|id| format!("{}/i/{id}/{}.webp", urls.cdn_base_url, urls.image_px));
    let page = html(&Preview {
        title,
        text: text.to_owned(),
        wide: picture.is_none(),
        image: picture.unwrap_or_else(|| format!("{site}/icons/preview.png")),
        url: format!("{}{}", urls.web_base_url, format_deep_link(x, y, None)),
    });
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'"),
            ),
        ],
        page,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_never_become_markup() {
        let page = html(&Preview {
            title: "\"><script>x</script>".into(),
            text: "a & b".into(),
            image: "https://cdn.test/i/1/1024.webp".into(),
            wide: false,
            url: "https://baldosa.app/tiles/@1,2".into(),
        });
        assert!(!page.contains("<script>") && page.contains("a &amp; b"));
        assert!(page.contains(r#"content="summary""#));
    }
}

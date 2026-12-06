+++
kind = "page"
title = "ehsandar.dev"
summary = "Small apps, built carefully, on one platform."
+++
# Hello

This is the home of a few small apps that share one sign-in, one design and one way of drawing screens. The words on this page, on the blog and inside the apps come from one place: this content service.

```bui
{
  "type": "vstack",
  "spacing": "s",
  "align": "start",
  "children": [
    { "type": "card", "action": { "type": "open_url", "url": "{{origin}}/baldosa/", "trusted": true }, "children": [
      { "type": "text", "text": "Baldosa", "style": "headline", "tone": "default" },
      { "type": "text", "text": "One wall of square tiles that everyone shares. Buy a tile, make it yours.", "style": "body", "tone": "secondary" }
    ] },
    { "type": "card", "action": { "type": "open_url", "url": "{{origin}}/finexito/", "trusted": true }, "children": [
      { "type": "text", "text": "Finexito", "style": "headline", "tone": "default" },
      { "type": "text", "text": "A calm task manager: an Inbox, projects, labels and one-line quick add.", "style": "body", "tone": "secondary" }
    ] }
  ]
}
```

## From the blog

```bui
{
  "type": "embed",
  "route": "/blog",
  "fallback": { "type": "link", "label": "Read the blog", "action": { "type": "navigate", "route": "/blog" } }
}
```

[About this site](/about)

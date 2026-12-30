+++
kind = "fragment"
title = "Why a tile"
summary = "Shown when someone is about to light a free tile."
+++
```bui
{
  "type": "card",
  "children": [
    { "type": "text", "text": "Your square on the wall", "style": "headline", "tone": "default" },
    { "type": "rich_text", "style": "body", "tone": "secondary", "spans": [
      { "text": "A tile is yours until it comes down. Put a picture, a title and a link on it, and everyone who passes this part of the wall sees it. " },
      { "text": "See what a listing gets you", "link": { "type": "navigate", "route": "/pages/listing/features" } },
      { "text": "." }
    ] }
  ]
}
```

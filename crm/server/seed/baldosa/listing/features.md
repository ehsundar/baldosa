+++
kind = "page"
title = "What a listing gets you"
summary = "Everything a tile on the wall carries, and how to make it count."
+++
# A square of your own

Baldosa is one wall of square tiles that everyone shares. Buy a tile with coins and it is yours until it resets: put your picture on it, say what it is, and link to wherever people should go next.

```bui
{
  "type": "vstack",
  "spacing": "s",
  "align": "start",
  "children": [
    { "type": "row", "title": "A picture that is the tile", "subtitle": "Up to ten pictures; the first is drawn on the wall.", "leading": { "type": "icon", "icon": "image" } },
    { "type": "row", "title": "A title and a description", "subtitle": "The title is the caption; the description opens with the tile.", "leading": { "type": "icon", "icon": "edit" } },
    { "type": "row", "title": "Your colour", "subtitle": "Shown while the picture loads and when the wall is zoomed out.", "leading": { "type": "icon", "icon": "colour" } },
    { "type": "row", "title": "Links and contact", "subtitle": "A website, an email or a phone number, one tap away.", "leading": { "type": "icon", "icon": "link" } },
    { "type": "row", "title": "A place people can share", "subtitle": "Every tile has its own address on the wall.", "leading": { "type": "icon", "icon": "location" } }
  ]
}
```

## How long it lasts

You pick how many days to buy, at one coin a day. When the period ends the tile **resets**; you then have a few days of grace to extend it before anyone else can buy it.

## Make it count

```fragment
blocks/listing-tips
```

---

```bui
{
  "type": "button",
  "label": "Find a free tile",
  "style": "primary",
  "icon": "grid",
  "action": { "type": "navigate", "route": "/" }
}
```

# Baldosa on the device

**Summary.** The [wall of tiles](../../tiles/docs/product.md) as an app in C, [`device/apps/tiles`](../device/apps/tiles). It only looks: renting is on the website.
It reads the public bucket like every other client. Decision: [ADR-0061](../../docs/adr/0061-modules-read-the-public-bucket.md).

| The whole wall | Zoomed out | Closer |
|---|---|---|
| <img src="images/tiles/whole-wall.png" width="220" alt="64 by 64 tiles as small squares of colour"> | <img src="images/tiles/zoomed-out.png" width="220" alt="16 by 16 tiles with small pictures"> | <img src="images/tiles/closer.png" width="220" alt="8 by 8 tiles with pictures"> |

| Close up | A tile | Its text |
|---|---|---|
| <img src="images/tiles/close-up.png" width="220" alt="One tile with its neighbours"> | <img src="images/tiles/tile.png" width="220" alt="The page of tile 2, 0 with its picture"> | <img src="images/tiles/tile-text.png" width="220" alt="Title, description and owner of the tile"> |

The tiles are the sample ones of a development server. The grey corners are what the rounded glass covers.

## Using it

| Do | What happens |
|---|---|
| Drag | Look around. The wall has no end: past one edge comes the other |
| `+`, `-` | Zoom in and out, in steps of 8, 15, 30, 60, 120 and 240 pixels for each tile. It stops where the whole wall is on the screen |
| Tap while zoomed out | Zoom into that spot, because tiles under 60 pixels are too small to hit |
| Tap from 60 pixels on | Open the tile: picture, title, description, link and owner |

It opens where it was left. Without a network, it shows the wall as it was last seen, in colours without pictures.

## How it works

| File | What it does |
|---|---|
| [`main.c`](../device/apps/tiles/main/main.c) | Loads what is on the screen, from the middle outwards; dragging and zooming |
| [`tile_page.c`](../device/apps/tiles/main/tile_page.c) | The page of a tile |
| [`wall.c`](../device/apps/tiles/main/wall.c) | Chunks of tiles, and drawing them into a picture of the screen, in about 25 ms |
| [`pictures.c`](../device/apps/tiles/main/pictures.c) | Keeps 3.5 MB of pictures, those that were seen last |
| [`grid.c`](../device/apps/tiles/main/grid.c) | The [maths of the grid](../../tiles/docs/grid-and-rendering.md#74-the-wall-on-mosaic), held to the shared vectors by `./dev test tiles` |

It asks for the wall again every minute with power from USB, and every 5 minutes on the battery.

Try it over USB: `./dev send "wall 3 -4 3"` goes to a tile at a step of zoom, 0 to 5, and `wall` alone prints what is loaded.

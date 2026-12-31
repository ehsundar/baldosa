# UI kit: `components/ui`

Apple-style building blocks for every app. The functions are listed and explained in [`ui.h`](../device/components/ui/include/ui.h).

The kit follows **watchOS** rather than iOS: at 480 × 480 pixels and about 313 ppi, this screen has almost the same size and density as an Apple Watch. One Apple point is about 2 pixels.

## Design rules

- **One purpose per screen.** Make the main thing huge, and put everything else in corners or on another page.
- **Black background.** Unlit AMOLED pixels are true black, so the screen blends into the case. Use `UI_SURFACE` for cards.
- **Keep a margin.** Content starts `UI_MARGIN` (24 px) from the screen edge. The black border of the case does not replace it: 4 px was tried and looked wrong.
- **Keep out of the corners.** The glass is rounded there and covers what is behind it. Put a corner button of 64 px at `UI_CORNER` from both edges. `./dev shot` shows the covered part in grey.
- **One accent colour per state**, from the system colours. Red also marks destructive actions, blue ordinary ones.
- **Touch targets of at least 88 px** (`UI_TOUCH`). Smaller icon buttons extend their touch area by themselves.
- **Lifting the finger outside a button cancels the click.** The system does this for every clickable object, and the pressed look follows the finger. Just handle `LV_EVENT_CLICKED`, not `LV_EVENT_RELEASED`.
- **Four type sizes**: caption, body or headline, title, and the number fonts. Do not add in-between sizes.
- **Settings apply immediately.** No Save buttons. Use `ui_confirm()` only for things that cannot be undone.
- **Every page can be left** with the back button or by swiping right. `ui_page_push()` provides both.
- Write labels in sentence case and keep them short: a row fits about 25 characters, label and value together.

## Which component?

| Need | Use |
| --- | --- |
| First screen | `ui_screen()` + `ui_nav_root()` |
| Page with title, back and scrolling | `ui_page_push()`; `ui_page_root()` for a first page without a way back |
| Settings list | `ui_group()` with `ui_row()`, `ui_row_switch()`, `ui_row_slider()`, `ui_row_action()`; `ui_row_box()` for your own content |
| Type a text | `ui_entry_push()`, a page of its own with a keyboard |
| Choose a number | `ui_picker_push()`, or `ui_wheel()` inside your own page |
| Buttons | `ui_icon_button()`, `ui_button()` |
| Button or bar floating over colourful content | `ui_glass()` on it, see below |
| "Are you sure?" | `ui_confirm()` |
| Something went wrong | `ui_alert()` |
| Progress | `ui_ring()`, or `ui_dots()` for a few steps |
| Values per day or category | `ui_bars()` |

```c
lv_obj_t *page = ui_page_push("Settings");
lv_obj_t *group = ui_group(page, "Alerts");
ui_row_switch(group, "Sound", sound_on, on_sound_changed, NULL);
box_settings_add(page); // volume, brightness, time and so on
```

## Frosted glass

`ui_glass()` blurs what is behind a button or bar.

- **Use it only for one small element**, up to `UI_TOUCH` high. The screen is drawn in strips of 96 lines that are blurred separately. Where two strips meet, a small element can show a faint line; larger panels show clear seams.
- **Use it only over colourful content.** Over black it is just a grey button.
- **It costs time while something moves behind it**, about 8 ms per frame for a button of 240 × 88 px.

The header of `ui_page_push()` is blurred as well, once the page is scrolled. It is 92 lines high, so it fits into the first strip and shows no line; `STRIP` in [`box_display.c`](../device/components/box/src/box_display.c) must not become smaller than that. While scrolling, a page takes about 65 ms per frame, compared with 38 ms for a header with nothing underneath. 6 ms of that come from the strips, which were 50 lines before.

## Adding a component

1. Add it here, not in the app, if another app could use it. Leave out options nobody needs yet.
2. Prefix it with `ui_`, return the `lv_obj_t *`, and take a callback with `user_data`.
3. Start from `ui_box()` or `lv_obj_remove_style_all()`, and use only the colours, fonts and spacing from `ui.h`.
4. Keep it free of hardware and ESP-IDF code; that belongs in [`components/box`](system.md).
5. Free any allocated state on `LV_EVENT_DELETE`.
6. Look at it with `./dev shot`, then describe it in `ui.h` and in the table above.

## Fonts and icons

Text is [Inter](https://rsms.me/inter/), the closest freely licensed match to Apple's San Francisco, which may not be used on other platforms. Digits in the number fonts all have the same width, so clocks do not jitter. Icons are from [Phosphor](https://phosphoricons.com).

To change sizes, characters or icons, edit and run [`generate.sh`](../device/components/ui/fonts/generate.sh). The fonts cover Western European languages. Body text also has Persian ([Vazirmatn](https://github.com/rastikerdar/vazirmatn)): `ui_font_body` falls back to `ui_font_persian`, and LVGL joins the letters, and a text with Persian in it runs from right to left. The BUI renderer prepares such texts first (`bui_format_rtl()`: the half-space, digits as 0 to 9, quotes), because LVGL would turn numbers around. The other sizes show Persian as empty boxes.

## Gotchas

- The panel shows 16-bit colour, which tints some dark greys green. Use the `UI_SURFACE` colours.
- Avoid transform scaling, shadows and large transparent areas: they are drawn in software and slow.
- `UI_ICON_...` needs an icon font. In a text font it shows as an empty box.

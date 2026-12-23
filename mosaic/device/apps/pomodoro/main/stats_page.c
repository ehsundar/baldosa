#include <stdio.h>
#include "app.h"
#include "box.h"

void stats_page_open(void)
{
    static const char *const letters[] = {"S", "M", "T", "W", "T", "F", "S"};
    int today = box_clock_day();
    history_day_t record = history_get(&history, today);
    int minutes = record.seconds / 60;

    lv_obj_t *page = ui_page_push("Today");
    lv_obj_set_style_pad_row(page, UI_GAP_S, 0);

    char text[32];
    snprintf(text, sizeof(text), minutes >= 60 ? "%2$dh %1$dm" : "%1$dm", minutes % 60, minutes / 60);
    lv_obj_t *total = ui_text(page, &ui_font_number, FOCUS_COLOR, text);
    lv_obj_set_style_margin_top(total, UI_GAP_S, 0);
    lv_obj_set_style_margin_left(total, UI_GAP, 0);
    snprintf(text, sizeof(text), "%d focus session%s", (int)record.sessions, record.sessions == 1 ? "" : "s");
    lv_obj_set_style_margin_left(ui_text(page, &ui_font_body, UI_TEXT_2, text), UI_GAP, 0);

    if (!box_clock_is_set()) {
        lv_obj_t *hint = ui_text(page, &ui_font_body, UI_TEXT, "Set the time and date in Settings to see your week here.");
        lv_obj_set_width(hint, lv_pct(100));
        lv_obj_set_style_margin_top(hint, UI_MARGIN, 0);
        return;
    }

    int values[HISTORY_DAYS];
    const char *labels[HISTORY_DAYS];
    int weekday = box_clock_now().tm_wday;
    for (int i = 0; i < HISTORY_DAYS; i++) {
        int days_ago = HISTORY_DAYS - 1 - i;
        values[i] = history_get(&history, today - days_ago).seconds;
        labels[i] = letters[(weekday - days_ago + 7) % 7];
    }
    lv_obj_t *bars = ui_bars(page, 210, HISTORY_DAYS, values, labels, HISTORY_DAYS - 1, FOCUS_COLOR);
    lv_obj_set_style_margin_top(bars, UI_MARGIN, 0);
}

#include <stdio.h>
#include "app.h"
#include "box.h"

// A number the user can pick, with everything needed to show and edit it.
typedef struct {
    const char *title, *format;
    int min, max, step;
    int *value;
    lv_obj_t *row; // valid while the page exists
} number_t;

static number_t numbers[] = {
    {"Focus", "%d min", 5, 90, 5, &pomo.config.minutes[POMO_FOCUS], NULL},
    {"Short break", "%d min", 1, 30, 1, &pomo.config.minutes[POMO_SHORT_BREAK], NULL},
    {"Long break", "%d min", 5, 60, 5, &pomo.config.minutes[POMO_LONG_BREAK], NULL},
    {"Cycle", "%d sessions", 2, 8, 1, &pomo.config.cycle, NULL},
};

static void show_number(const number_t *number)
{
    char text[24];
    snprintf(text, sizeof(text), number->format, *number->value);
    ui_row_set_value(number->row, text);
}

static void on_number(int value, void *user_data)
{
    number_t *number = user_data;
    *number->value = value;
    show_number(number);
    app_config_changed();
}

static void on_number_row(lv_event_t *event)
{
    number_t *number = lv_event_get_user_data(event);
    ui_picker_push(number->title, number->min, number->max, number->step, *number->value, number->format,
                   on_number, number);
}

static void on_auto(int on, void *setting)
{
    *(bool *)setting = on;
    app_config_changed();
}

static void restart_cycle(void *unused)
{
    app_restart_cycle();
}

static void on_restart_cycle(lv_event_t *event)
{
    ui_confirm("Restart cycle?", "Goes back to the first focus session. Your statistics are kept.", "Restart",
               restart_cycle, NULL);
}

void settings_page_open(void)
{
    lv_obj_t *page = ui_page_push("Settings");

    lv_obj_t *timer = ui_group(page, "Timer");
    for (size_t i = 0; i < sizeof(numbers) / sizeof(numbers[0]); i++) {
        numbers[i].row = ui_row(timer, numbers[i].title, NULL, on_number_row, &numbers[i]);
        show_number(&numbers[i]);
    }

    lv_obj_t *automatic = ui_group(page, "Start automatically");
    ui_row_switch(automatic, "Breaks", pomo.config.auto_break, on_auto, &pomo.config.auto_break);
    ui_row_switch(automatic, "Focus", pomo.config.auto_focus, on_auto, &pomo.config.auto_focus);

    box_settings_add(page);

    ui_row_action(ui_group(page, NULL), "Restart cycle", UI_RED, on_restart_cycle, NULL);
}

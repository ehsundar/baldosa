idf_component_register(SRCS "main.c" "pomodoro.c" "history.c" "settings_page.c" "stats_page.c"
                       INCLUDE_DIRS "."
                       PRIV_REQUIRES box ui esp_timer)

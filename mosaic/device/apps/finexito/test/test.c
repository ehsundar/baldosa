// Run with ./dev test finexito
#include "../main/board.c"

#define CHECK(condition) \
    do { if (!(condition)) { printf("line %d: %s\n", __LINE__, #condition); exit(1); } } while (0)
#define TODAY 20811 // 24 December 2026, a Thursday

static board_t board;

static void server_says(void)
{
    static const task_t tasks[] = {
        {.id = 1, .title = "Write", .project = 1, .priority = 4, .due = TODAY},
        {.id = 2, .title = "Pay", .project = 1, .priority = 1, .due = TODAY - 3},
        {.id = 3, .title = "Read", .project = 2, .priority = 1, .due = NO_DAY},
        {.id = 4, .title = "Call", .project = 2, .priority = 2, .due = TODAY + 1},
    };
    memcpy(board.tasks, tasks, sizeof(tasks));
    board.task_count = 4;
    board.day = TODAY;
    board.labels[0] = (named_t){7, "home"};
    board.labels[1] = (named_t){9, "work"};
    board.label_count = 2;
}

static void test_lists(void)
{
    task_t *list[BOARD_TASKS];
    server_says();
    CHECK(board_list(&board, TODAY, 0, list) == 2 && list[0]->id == 2 && list[1]->id == 1);
    CHECK(board_list(&board, TODAY + 1, 0, list) == 3 && list[1]->id == 4); // after midnight
    CHECK(board_list(&board, TODAY, 2, list) == 2 && list[0]->id == 3);
}

static void test_changes_survive_the_server(void)
{
    task_t *list[BOARD_TASKS];
    server_says();
    board.queued = 0;
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_PRIORITY, .task = 1, .value = 2}));
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_LABEL, .task = 1, .label = 9, .on = true}));
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_LABEL, .task = 1, .label = 7, .on = true}));
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_PRIORITY, .task = 1, .value = 1}));
    CHECK(board.queued == 3 && board.queue[2].value == 1 && board_find(&board, 1)->labels == 3);
    board.sending = board.queued;
    // While that is on its way, more happens, also to the same thing
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_PRIORITY, .task = 1, .value = 3}) && board.queued == 4);
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_DONE, .task = 2, .value = 1}));
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_FOCUS, .task = 3, .value = 1500, .day = TODAY}));
    CHECK(board_change(&board, &(change_t){.kind = CHANGE_FOCUS, .task = 3, .value = 600, .day = TODAY - 1}));
    server_says(); // what it knew before them
    board_synced(&board);
    CHECK(board.queued == 4 && board_find(&board, 1)->priority == 3 && board_find(&board, 2)->done);
    CHECK(board_find(&board, 3)->seconds == 2100 && board_find(&board, 3)->seconds_today == 1500);
    CHECK(board_list(&board, TODAY, 0, list) == 2 && list[0]->id == 3); // worked on today, and 2 is done

    board.queued = 0;
    for (int i = 0; i < BOARD_QUEUE; i++) {
        CHECK(board_change(&board, &(change_t){.kind = CHANGE_FOCUS, .task = 3, .value = 60}));
    }
    CHECK(!board_change(&board, &(change_t){.kind = CHANGE_FOCUS, .task = 3, .value = 60}));
}

static void test_words(void)
{
    static const struct {
        int day;
        const char *iso, *shown;
    } days[] = {
        {TODAY, "2026-12-24", "Today"},          {TODAY + 1, "2026-12-25", "Tomorrow"},
        {TODAY - 1, "2026-12-23", "Yesterday"},  {TODAY + 4, "2026-12-28", "Monday"},
        {TODAY + 7, "2026-12-31", "31 Dec"},     {TODAY + 67, "2027-03-01", "1 Mar"},
        {TODAY - 10, "2026-12-14", "14 Dec"},
    };
    char text[24];
    for (size_t i = 0; i < sizeof(days) / sizeof(days[0]); i++) {
        board_write_day(text, days[i].day);
        CHECK(strcmp(text, days[i].iso) == 0 && board_read_day(text) == days[i].day);
        board_show_day(text, days[i].day, TODAY);
        CHECK(strcmp(text, days[i].shown) == 0);
    }
    CHECK(board_read_day("") == NO_DAY && board_read_day("2026-13-01") == NO_DAY);
    board_show_length(text, 3900);
    CHECK(strcmp(text, "1 h 5 min") == 0);
}

int main(void)
{
    test_lists();
    test_changes_survive_the_server();
    test_words();
    puts("all tests passed");
}

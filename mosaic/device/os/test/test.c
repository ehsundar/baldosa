// The placeholders of packages, against the cases that the server passes too, and the name on the splash screen.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../main/idle.c"
#include "../main/pieces.c"
#include "../main/template.c"
#include "../main/wordmark.c"
#include "../main/zone.c"
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations" // sprintf()
#include "../managed_components/espressif__cjson/cJSON/cJSON.c"
#pragma clang diagnostic pop

static char *read_file(const char *path)
{
    FILE *file = fopen(path, "rb");
    if (file == NULL) {
        perror(path);
        exit(1);
    }
    fseek(file, 0, SEEK_END);
    long size = ftell(file);
    rewind(file);
    char *text = calloc(1, size + 1);
    if (fread(text, size, 1, file) != 1) {
        exit(1);
    }
    fclose(file);
    return text;
}

// The name has to fill its mask, with every pixel around it empty and the inside of letters too
static int check_wordmark(void)
{
    static uint8_t mask[WORDMARK_HEIGHT][WORDMARK_WIDTH + 1];
    int left = WORDMARK_WIDTH, right = 0, top = WORDMARK_HEIGHT, bottom = 0;
    bool drawn = wordmark_draw(mask[0], sizeof(mask[0]));
    for (int y = 0; y < WORDMARK_HEIGHT; y++) {
        for (int x = 0; x < WORDMARK_WIDTH; x++) {
            if (mask[y][x] > 0) {
                left = x < left ? x : left;
                right = x > right ? x : right;
                top = y < top ? y : top;
                bottom = y > bottom ? y : bottom;
            }
        }
    }
    bool fills = left == 0 && right == WORDMARK_WIDTH - 1 && top == 0 && bottom == WORDMARK_HEIGHT - 1;
    bool letters_open = mask[70][253] == 0 && mask[50][15] == 255; // inside the o, and the stem of the B
    // Letters move on their own, so together they have to cover every column that is not empty, and none twice
    int end = 0;
    bool apart = true;
    for (int i = 0; i < WORDMARK_LETTERS; i++) {
        int from, to;
        wordmark_letter(i, &from, &to);
        apart = apart && from >= end && to > from && to <= WORDMARK_WIDTH;
        for (int y = 0; y < WORDMARK_HEIGHT; y++) {
            for (int x = end; x < from; x++) {
                apart = apart && mask[y][x] == 0;
            }
        }
        end = to;
    }
    if (!apart) {
        printf("FAILED: the letters of the name overlap, or miss a part of it\n");
        return 1;
    }
    if (!drawn || !fills || !letters_open) {
        printf("FAILED: the name covers %d-%d x %d-%d, o %d, B %d\n", left, right, top, bottom, mask[70][253],
               mask[50][15]);
        return 1;
    }
    return 0;
}

// Right before and right after every change, against the time zone database
static int check_zones(void)
{
    static const struct {
        const char *rule;
        int64_t at;
        int offset;
    } changes[] = {
#include "changes.inc"
    };
    int failed = 0, count = sizeof(changes) / sizeof(changes[0]);
    for (int i = 0; i < count; i++) {
        bool is_first = i == 0 || strcmp(changes[i].rule, changes[i - 1].rule) != 0;
        int after = zone_offset(changes[i].rule, changes[i].at);
        int before = is_first ? 0 : zone_offset(changes[i].rule, changes[i].at - 1);
        if (after != changes[i].offset || (!is_first && before != changes[i - 1].offset)) {
            printf("FAILED: %s at %lld: %d, then %d\n", changes[i].rule, (long long)changes[i].at, before, after);
            failed++;
        }
    }
    bool dates = zone_parse_date("Thu, 24 Dec 2026 15:53:35 GMT") == 1798127615 && zone_parse_date("Sun, 29 Feb 2032 00:00:00 GMT") == 1961625600
                 && zone_parse_date("") == 0 && zone_parse_date("Thu, 24 Foo 2026 15:53:35 GMT") == 0;
    bool countries = zone_of_country("GB") && strcmp(zone_of_country("GB")->place, "London") == 0
                     && zone_of_country("US") == NULL && zone_of_country("XX") == NULL && zone_find("Denver", "US");
    if (!dates || !countries) {
        printf("FAILED: dates %d, countries %d\n", dates, countries);
        failed++;
    }
    printf("%d clock changes checked\n", count);
    return failed;
}

// `count` blocks of 50 ms, all of `value`
static int64_t clock_ms;
static void hear(pieces_t *pieces, int count, uint8_t value, float decibels)
{
    uint8_t block[PIECES_BLOCK];
    memset(block, value, sizeof(block));
    for (int i = 0; i < count; i++) {
        pieces_add(pieces, block, decibels, clock_ms += 50);
    }
}

#define CHECK(what) do { if (!(what)) { printf("pieces, line %d: %s\n", __LINE__, #what); return 1; } } while (0)

static int check_pieces(void)
{
    enum { ROOM = 5 };
    static uint8_t sound[(ROOM + 1) * PIECES_SIZE], got[PIECES_SIZE];
    piece_t list[ROOM + 1], p;
    pieces_t pieces;
    pieces_init(&pieces, sound, list, ROOM);

    hear(&pieces, 100, 1, -68); // silence is not sent
    CHECK(!pieces_next(&pieces, &p, got) && pieces_all_sent(&pieces));
    int64_t began = clock_ms;
    hear(&pieces, 15, 2, -30);
    CHECK(pieces_next(&pieces, &p, got));
    CHECK(p.seq == 1 && p.fresh && !p.end && p.size == PIECES_SIZE && p.at == began - 50 * PIECES_BEFORE);
    CHECK(got[0] == 1 && got[PIECES_BEFORE * PIECES_BLOCK - 1] == 1 && got[PIECES_BEFORE * PIECES_BLOCK] == 2);
    pieces_done(&pieces, 1, 0);
    CHECK(!pieces_next(&pieces, &p, got) && pieces.count == 1); // sent, but the server may still need it
    hear(&pieces, 60, 1, -68); // 5 blocks were left, and silence ends it 40 later: two pieces and a quarter
    CHECK(pieces_next(&pieces, &p, got) && p.seq == 2 && !p.fresh && !p.end);
    pieces_done(&pieces, 2, 1);
    CHECK(pieces.count == 3 && pieces_next(&pieces, &p, got) && p.seq == 3 && !p.end);

    // The server has forgotten everything: what is here goes again, the first as a beginning
    pieces_restart(&pieces);
    CHECK(pieces_next(&pieces, &p, got) && p.seq == 2 && p.fresh);
    pieces_done(&pieces, 2, 1);
    CHECK(pieces_next(&pieces, &p, got) && p.seq == 3 && !p.fresh);
    pieces_skip(&pieces, 9); // not the one that waits
    CHECK(pieces_next(&pieces, &p, got) && p.seq == 3 && !p.fresh);
    pieces_skip(&pieces, 3);
    CHECK(pieces_next(&pieces, &p, got) && p.seq == 4 && p.fresh && pieces.count == 1);
    CHECK(pieces_next(&pieces, &p, got) && p.seq == 4 && p.end && p.size == 5 * PIECES_BLOCK);
    pieces_done(&pieces, 4, 4);
    CHECK(pieces.count == 0 && pieces_all_sent(&pieces));

    // No server for longer than there is room: the oldest are lost, and the rest is in order
    for (int i = 0; i < 8; i++) {
        hear(&pieces, PIECES_BLOCKS, 10 + i, -20);
    }
    CHECK(pieces.count == ROOM && pieces.lost);
    CHECK(pieces_next(&pieces, &p, got) && p.fresh && p.seq == pieces.last_seq - ROOM + 1);
    for (uint32_t seq = p.seq; pieces_next(&pieces, &p, got); seq++) {
        CHECK(p.seq == seq && got[PIECES_SIZE - 1] <= 17);
        pieces_done(&pieces, p.seq, p.seq);
    }
    CHECK(got[0] >= 16);

    // Stopped in the middle of speech, also right after a whole piece
    while (pieces.open.size) {
        hear(&pieces, 1, 3, -20);
    }
    pieces_end(&pieces);
    p.end = false;
    while (pieces_next(&pieces, &p, got)) {
        pieces_done(&pieces, p.seq, p.seq);
    }
    CHECK(p.end && p.size == PIECES_BLOCK && got[0] == 0xFF);
    pieces_end(&pieces);
    CHECK(pieces_all_sent(&pieces));

    // A fan is speech at first, and then silence
    hear(&pieces, 20 * 60, 4, -45);
    CHECK(!pieces.speech);

    // The level is measured from how quiet it is, rises at once and falls slowly
    pieces_init(&pieces, sound, list, ROOM);
    hear(&pieces, 400, 1, -55);
    CHECK(pieces.level < 5);
    hear(&pieces, 1, 1, -41);
    CHECK(pieces.level > 40 && pieces.level < 60);
    hear(&pieces, 1, 1, -55);
    CHECK(pieces.level > 30 && pieces.level < 45);
    hear(&pieces, 1, 1, -5);
    CHECK(pieces.level == 100);
    puts("pieces of sound: all checks passed");
    return 0;
}

static int check_idle(void)
{
    idle_t idle = {.ask_after_ms = 600000, .answer_ms = 60000, .free_ms = 600000};
    CHECK(idle_update(&idle, false, 599000, 1000) == IDLE_WAIT);
    CHECK(idle_update(&idle, true, 900000, 1000) == IDLE_WAIT); // Always on, a cable, a timer
    for (int s = 1; s < 600; s++) { // the ten minutes begin when the cable is pulled out
        CHECK(idle_update(&idle, false, 900000 + s * 1000, 1000) == IDLE_WAIT);
    }
    CHECK(idle_update(&idle, false, 600000, 1000) == IDLE_ASK);
    for (int s = 1; s < 60; s++) {
        CHECK(idle_update(&idle, false, s * 1000, 1000) == IDLE_WAIT);
    }
    CHECK(idle_update(&idle, false, 60000, 1000) == IDLE_OFF);

    // Any use is an answer, and the next question comes as late as the first
    idle.asked = false;
    CHECK(idle_update(&idle, false, 600000, 1000) == IDLE_ASK);
    for (int s = 1; s < 30; s++) {
        CHECK(idle_update(&idle, false, s * 1000, 1000) == IDLE_WAIT);
    }
    for (int s = 0; s < 600; s++) {
        CHECK(idle_update(&idle, false, s * 1000, 1000) == IDLE_WAIT);
    }
    CHECK(idle_update(&idle, false, 600000, 1000) == IDLE_ASK);

    // Also at once
    CHECK(idle_update(&idle, false, 500, 1000) == IDLE_WAIT && !idle.asked);
    CHECK(idle_update(&idle, false, 600000, 1000) == IDLE_ASK);

    // Plugged in while it asks
    CHECK(idle_update(&idle, true, 1000, 1000) == IDLE_WAIT);
    CHECK(idle_update(&idle, false, 120000, 1000) == IDLE_WAIT);
    puts("idle: all checks passed");
    return 0;
}

int main(void)
{
    if (check_idle() != 0 || check_pieces() != 0) {
        return 1;
    }
    char *text = read_file("../contracts/template.json");
    cJSON *contract = cJSON_Parse(text);
    const cJSON *data = cJSON_GetObjectItem(contract, "data"), *test;
    int count = 0, failed = 0;
    cJSON_ArrayForEach(test, cJSON_GetObjectItem(contract, "cases")) {
        cJSON *got = template_expand(cJSON_GetObjectItem(test, "template"), data);
        count++;
        if (!cJSON_Compare(got, cJSON_GetObjectItem(test, "result"), true)) {
            char *shown = cJSON_PrintUnformatted(got);
            printf("FAILED: %s: got %s\n", cJSON_GetObjectItem(test, "name")->valuestring, shown);
            free(shown);
            failed++;
        }
        cJSON_Delete(got);
    }
    cJSON_Delete(contract);
    free(text);
    printf("%d of %d cases passed\n", count - failed, count);
    return check_wordmark() || check_zones() || failed || count == 0;
}

// The placeholders of packages, against the cases that the server passes too, and the name on the splash screen.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../main/template.c"
#include "../main/wordmark.c"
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

int main(void)
{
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
    return check_wordmark() || failed || count == 0;
}

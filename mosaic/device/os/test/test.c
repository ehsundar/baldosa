// The placeholders of packages, against the cases that the server passes too.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "../main/template.c"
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
    return failed || count == 0;
}

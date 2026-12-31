#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "../src/bui_format.c"

static char text[64];

int main(void)
{
#define IS(expected) assert(strcmp(text, expected) == 0)
    bui_format_number(text, sizeof(text), 0, true), IS("0");
    bui_format_number(text, sizeof(text), 999, false), IS("999");
    bui_format_number(text, sizeof(text), 1234567, true), IS("+1,234,567");
    bui_format_number(text, sizeof(text), -1000, false), IS("–1,000");
    bui_format_number(text, sizeof(text), -9223372036854775807LL - 1, false), IS("–9,223,372,036,854,775,808");
    bui_format_coins(text, sizeof(text), 1250, false), IS("1,250 ¢");
    bui_format_coins(text, sizeof(text), -120, true), IS("–120 ¢");
    bui_format_date(text, sizeof(text), "2026-12-04T14:05:00Z", false), IS("4 Dec 2026");
    bui_format_date(text, sizeof(text), "2026-12-04T14:05:00Z", true), IS("4 Dec 2026, 14:05");
    bui_format_date(text, sizeof(text), "soon", true), IS("soon");
    bui_format_date(text, sizeof(text), "2026-13-04T14:05:00Z", true), IS("2026-13-04T14:05:00Z");
    bui_format_time(text, sizeof(text), "2026-12-31T09:05:00Z", 0), IS("09:05");
    bui_format_time(text, sizeof(text), "2026-12-31T22:45:00.120Z", 12600), IS("02:15");
    bui_format_time(text, sizeof(text), "2026-12-31T01:00:00Z", -18000), IS("20:00");
    bui_format_time(text, sizeof(text), "now", 0), IS("now");
    bui_format_initials(text, "Ana Pérez"), IS("AP");
    bui_format_initials(text, "Émile"), IS("É");
    bui_format_initials(text, "Ana María de la Ólvega"), IS("AÓ");
    bui_format_initials(text, ""), IS("");
    bui_format_initials(text, "Ana "), IS("A");
#define SHOWN(from, expected) do { char *shown = bui_format_rtl(from); assert(strcmp(shown, expected) == 0); free(shown); } while (0)
    SHOWN("Ana’s “list” – 14…", "Ana’s “list” – 14…");
    SHOWN("ساعت ۱۴، ٢٥", "ساعت 14، 25");
    SHOWN("می\u200Cدادیم", "می\u061Cدادیم");
    SHOWN("«بله» — خب…", "\"بله\" - خب...");
    SHOWN("", "");
    puts("all tests passed");
}

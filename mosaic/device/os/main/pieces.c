#include "pieces.h"

#include <string.h>

#define FLOOR_START -60.0f
#define FLOOR_LEAST -75.0f
#define FLOOR_RISE  0.02f // decibels in 50 ms: a fan that starts is quiet again half a minute later
#define ABOVE       8.0f  // speech is this much louder
#define FULL        28.0f // and this much is a full level: somebody speaking right in front of it
#define FALL        0.75f // of the level is left 50 ms later
#define HANG_ON     40    // blocks of silence that still belong to speech: 2 s. The server ends a sentence after 1.6 s

void pieces_init(pieces_t *pieces, uint8_t *sound, piece_t *list, int room)
{
    *pieces = (pieces_t){.sound = sound, .list = list, .room = room, .fresh = true, .floor = FLOOR_START};
}

static int place(const pieces_t *pieces, int index) { return (pieces->first + index) % (pieces->room + 1); }

static piece_t *at(const pieces_t *pieces, int index) { return &pieces->list[place(pieces, index)]; }

static void drop_first(pieces_t *pieces)
{
    pieces->first = place(pieces, 1);
    pieces->count--;
    if (pieces->sent > 0) {
        pieces->sent--;
    }
}

static void close_piece(pieces_t *pieces, bool end)
{
    if (pieces->open.size == 0) {
        return;
    }
    if (pieces->count == pieces->room) { // the oldest goes. If the server never had it, the next one starts something new
        if (pieces->sent == 0) {
            pieces->fresh = true;
            pieces->lost = true;
        }
        drop_first(pieces);
    }
    pieces->open.seq = ++pieces->last_seq;
    pieces->open.end = end;
    *at(pieces, pieces->count) = pieces->open;
    pieces->count++; // its sound is in the right place already
    pieces->open = (piece_t){0};
}

static void add_block(pieces_t *pieces, const uint8_t *block, int64_t at_ms)
{
    if (pieces->open.size == 0) {
        pieces->open.at = at_ms;
    }
    uint8_t *sound = pieces->sound + (size_t)place(pieces, pieces->count) * PIECES_SIZE;
    memcpy(sound + pieces->open.size, block, PIECES_BLOCK);
    pieces->open.size += PIECES_BLOCK;
    pieces->next_at = at_ms + 50;
}

void pieces_add(pieces_t *pieces, const uint8_t block[PIECES_BLOCK], float decibels, int64_t now)
{
    float rising = pieces->floor + FLOOR_RISE;
    pieces->floor = decibels < rising ? decibels : rising;
    pieces->floor = pieces->floor < FLOOR_LEAST ? FLOOR_LEAST : pieces->floor;
    float level = (decibels - pieces->floor) / FULL * 100, falling = pieces->level * FALL;
    level = level > falling ? level : falling;
    pieces->level = level < 0 ? 0 : level > 100 ? 100 : level;
    bool loud = decibels > pieces->floor + ABOVE;
    if (!pieces->speech && !loud) {
        memcpy(pieces->before[pieces->before_next], block, PIECES_BLOCK);
        pieces->before_next = (pieces->before_next + 1) % PIECES_BEFORE;
        pieces->before_count += pieces->before_count < PIECES_BEFORE;
        return;
    }
    if (!pieces->speech) { // it begins, a little earlier than it was noticed
        pieces->speech = true;
        for (int i = pieces->before_count; i > 0; i--) {
            add_block(pieces, pieces->before[(pieces->before_next - i + PIECES_BEFORE) % PIECES_BEFORE], now - 50 * (i + 1));
        }
        pieces->before_count = 0;
    }
    pieces->quiet = loud ? 0 : pieces->quiet + 1;
    add_block(pieces, block, now - 50);
    if (pieces->quiet >= HANG_ON) {
        pieces->speech = false;
        pieces->quiet = 0;
        close_piece(pieces, true);
    } else if (pieces->open.size == PIECES_SIZE) {
        close_piece(pieces, false);
    }
}

void pieces_end(pieces_t *pieces)
{
    if (pieces->speech && pieces->open.size == 0) { // the last piece did not say that it was the last
        uint8_t silence[PIECES_BLOCK];
        memset(silence, 0xFF, sizeof(silence));
        add_block(pieces, silence, pieces->next_at);
    }
    pieces->speech = false;
    pieces->quiet = 0;
    pieces->before_count = 0;
    close_piece(pieces, true);
}

bool pieces_next(const pieces_t *pieces, piece_t *piece, uint8_t sound[PIECES_SIZE])
{
    if (pieces->sent >= pieces->count) {
        return false;
    }
    *piece = *at(pieces, pieces->sent);
    piece->fresh = pieces->fresh;
    memcpy(sound, pieces->sound + (size_t)place(pieces, pieces->sent) * PIECES_SIZE, piece->size);
    return true;
}

void pieces_done(pieces_t *pieces, uint32_t seq, uint32_t kept)
{
    // It may have been dropped meanwhile
    if (pieces->sent < pieces->count && at(pieces, pieces->sent)->seq == seq) {
        pieces->sent++;
        pieces->fresh = false;
    }
    while (pieces->sent > 0 && at(pieces, 0)->seq <= kept) {
        drop_first(pieces);
    }
}

void pieces_restart(pieces_t *pieces)
{
    pieces->sent = 0;
    pieces->fresh = true;
}

void pieces_skip(pieces_t *pieces, uint32_t seq)
{
    if (pieces->sent < pieces->count && at(pieces, pieces->sent)->seq == seq) {
        pieces_done(pieces, seq, seq);
        pieces->fresh = true;
    }
}

bool pieces_all_sent(const pieces_t *pieces) { return pieces->sent == pieces->count; }

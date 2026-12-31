// The sound that is on its way to the server: speech without the silence around it, in pieces of a second, kept until the
// server has written down what was said (scribe/docs/scribe.md §2). Plain C, tested by ./dev test os.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define PIECES_BLOCK  1102 // bytes that come at once: 50 ms
#define PIECES_BLOCKS 20   // in a piece
#define PIECES_SIZE   (PIECES_BLOCK * PIECES_BLOCKS)
#define PIECES_BEFORE 10 // blocks before speech is noticed, which belong to it

typedef struct {
    uint32_t seq; // 1, 2, 3...
    int64_t at;   // of its first sample, in milliseconds
    int size;
    bool fresh; // the server knows nothing of what came before
    bool end;   // silence follows
} piece_t;

typedef struct {
    uint8_t *sound; // room for `room` pieces
    piece_t *list;
    int room;
    int first, count; // of the whole pieces, in a ring
    int sent;         // how many of those the server has had
    uint32_t last_seq;
    bool fresh; // for the next one that is sent

    piece_t open; // being filled, behind the last whole one
    int64_t next_at; // when the sound goes on
    float floor;  // how quiet it is here, in decibels
    float level;  // how loud it is above that, 0 to 100. Falls slowly, so that the eye can follow
    int quiet;    // blocks since speech
    bool speech;
    uint8_t before[PIECES_BEFORE][PIECES_BLOCK]; // a ring as well
    int before_count, before_next;
    bool lost; // some were dropped, because the server was away for too long
} pieces_t;

// `sound` and `list` have room for `room` + 1: one is being filled
void pieces_init(pieces_t *pieces, uint8_t *sound, piece_t *list, int room);

// The next 50 ms, which ended at `now` in milliseconds.
void pieces_add(pieces_t *pieces, const uint8_t block[PIECES_BLOCK], float decibels, int64_t now);

// Nothing more comes: what there is of a piece is one.
void pieces_end(pieces_t *pieces);

// Copies the next piece to send. False if there is none.
bool pieces_next(const pieces_t *pieces, piece_t *piece, uint8_t sound[PIECES_SIZE]);

// The server had `seq`, and does not need those up to `kept` again.
void pieces_done(pieces_t *pieces, uint32_t seq, uint32_t kept);

// The server has lost its memory: all that are still here go again.
void pieces_restart(pieces_t *pieces);

// The server cannot do anything with `seq`: go on without it.
void pieces_skip(pieces_t *pieces, uint32_t seq);

// Has the server had everything?
bool pieces_all_sent(const pieces_t *pieces);

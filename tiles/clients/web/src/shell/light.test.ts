import { describe, expect, it } from 'vitest';
import type { HangState } from './hang/flow';
import type { Draft } from './hang/draft';
import { cardTile, isPriceOf, lightFor, newPictureTile, upTile } from './light';

const tile = { x: 3, y: -4 };
const draft: Draft = {
  tile,
  title: 'Boat',
  picture: new Blob(['x']),
  key: 'k',
  imageId: null,
  documentId: null,
  owner: null,
  leftAt: null,
};
const none: HangState = { step: null, tile: null, draft: null };
const free = () => true;

describe('the light on the wall', () => {
  it('is on the free tile, then on the picture in its place', () => {
    expect(lightFor({ step: { at: 'free' }, tile, draft: null }, null, free)).toMatchObject({
      tile,
      offered: true,
    });
    const placed: HangState = { step: { at: 'place', error: null }, tile, draft };
    expect(lightFor(placed, null, free)).toMatchObject({ tile, draft: true });
  });

  it('shows the picture in its place while it is framed, where that is one step', () => {
    const step = { at: 'frame' } as HangState['step'];
    const framing: HangState = { step, tile, draft: null };
    expect(lightFor(framing, null, free)).toMatchObject({ offered: true });
    expect(lightFor(framing, null, free, false, true)).toMatchObject({ tile, draft: true });
  });

  it('knows the tile a card of "My tiles" is about', () => {
    expect(cardTile('/tile/3/-4')).toEqual(tile);
    expect(cardTile('/rent/3/-4?from=x')).toEqual(tile);
    for (const route of [null, '/content/documents/7/edit', '/rent/3/-4/with/abc'])
      expect(cardTile(route)).toBeNull();
  });

  it('stays on the tile of the price, with the picture when there is one', () => {
    const route = '/rent/3/-4/with/abc?from_x=3&from_y=-5';
    const saved = { ...draft, documentId: 'abc' };
    expect(isPriceOf(route, saved)).toBe(true);
    expect(lightFor({ ...none, draft: saved }, route, free)).toMatchObject({ tile, draft: true });
    expect(lightFor(none, '/rent/3/-4', free)).toMatchObject({ tile, offered: true });
    expect(lightFor(none, '/rent/3/-4', () => false)).toMatchObject({ tile, offered: false });
  });

  it('keeps an unfinished picture off tiles that are about something else', () => {
    const saved = { ...draft, documentId: 'abc' };
    for (const route of ['/rent/3/-4', '/rent/3/-4/with/other']) {
      expect(isPriceOf(route, saved)).toBe(false);
      expect(isPriceOf(route, draft)).toBe(false);
      expect(lightFor({ ...none, draft: saved }, route, free)?.draft).toBeFalsy();
    }
    expect(lightFor({ ...none, draft: saved }, '/up/3/-4', free)?.draft).toBe(false);
    expect(lightFor({ ...none, draft: saved }, '/up/3/-4', free, true)?.draft).toBe(true);
  });

  it('turns the lights back up when it is on the wall', () => {
    expect(upTile('/up/3/-4')).toEqual(tile);
    expect(lightFor(none, '/up/3/-4', free)).toMatchObject({ tile, dim: 1 });
  });

  it('leaves the wall alone otherwise', () => {
    expect(lightFor(none, null, free)).toBeNull();
    expect(lightFor({ ...none, draft }, '/me/tiles', free)).toBeNull();
  });

  it('knows which tile a new picture is for', () => {
    const form = '/content/new/tiles.ad?then=rental.choose_ad&x=3&y=-4';
    expect(newPictureTile(form)).toEqual({ x: 3, y: -4 });
    expect(newPictureTile('/content/new/tiles.ad?then=rental.attach_ad&rental_id=r')).toBeNull();
    expect(newPictureTile('/content/new/tiles.ad?then=rental.choose_ad')).toBeNull();
    expect(newPictureTile('/me/tiles')).toBeNull();
  });
});

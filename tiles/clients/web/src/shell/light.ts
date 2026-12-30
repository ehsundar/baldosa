/**
 * Which tile the wall is lit for: what a picture is being put on, or what the screen on top is about. A
 * selected tile needs nothing here, the wall lights it by itself.
 */
import type { Tile } from '../grid/math';
import { DIM_DECISION, DIM_TILE, type Spotlight } from '../grid/wall';
import type { Draft } from './hang/draft';
import type { HangState } from './hang/flow';

/** While a free tile is offered. */
export const DIM_OFFER = 0.5;
/** While a card of "My tiles" is pointed at. */
export const DIM_POINTED = DIM_TILE;

const PRICE = /^\/rent\/(-?\d+)\/(-?\d+)(?:\/with\/([^/]+))?(?:\/|$)/u;
const UP = /^\/up\/(-?\d+)\/(-?\d+)$/u;

function tileOf(m: RegExpExecArray | null): Tile | null {
  return m ? { x: Number(m[1]), y: Number(m[2]) } : null;
}

/** The tile of the screen that says a picture is up (`/up/{x}/{y}`). */
export function upTile(route: string | null): Tile | null {
  return route === null ? null : tileOf(UP.exec(route.split('?')[0] ?? ''));
}

const NEW_PICTURE = /^\/content\/new\/tiles\.ad\?(.+)$/u;

/** The tile of the CMS's new-ad form, when the ad is for a tile that is not lit yet. */
export function newPictureTile(route: string): Tile | null {
  const query = new URLSearchParams(NEW_PICTURE.exec(route)?.[1] ?? '');
  const [x, y] = [Number(query.get('x') ?? NaN), Number(query.get('y') ?? NaN)];
  if (query.get('then') !== 'rental.choose_ad' || !Number.isInteger(x) || !Number.isInteger(y))
    return null;
  return { x, y };
}

/** Whether the screen is the price of this very draft, not of another picture or tile. */
export function isPriceOf(route: string | null, draft: Draft | null): boolean {
  const ad = route === null ? undefined : PRICE.exec(route.split('?')[0] ?? '')?.[3];
  return ad !== undefined && ad === draft?.documentId;
}

/**
 * @param upIsDraft The screen that says a picture is up came after the draft's price.
 * @param oneStep A picture is seen in its place while it is being framed.
 */
export function lightFor(
  hang: HangState,
  route: string | null,
  isFree: (tile: Tile) => boolean | null,
  upIsDraft = false,
  oneStep = false,
): Spotlight | null {
  const { step, tile } = hang;
  if (step && tile) {
    switch (step.at) {
      case 'frame':
        return oneStep
          ? { tile, dim: DIM_TILE, draft: true }
          : { tile, dim: DIM_OFFER, offered: true };
      case 'place':
        return { tile, dim: DIM_TILE, draft: true };
      case 'sign_in':
      case 'sending':
        return { tile, dim: DIM_DECISION, draft: true };
      default:
        return { tile, dim: DIM_OFFER, offered: true };
    }
  }
  const up = upTile(route);
  if (up) return { tile: up, dim: 1, draft: upIsDraft, raised: true };
  const price = route === null ? null : tileOf(PRICE.exec(route.split('?')[0] ?? ''));
  if (!price) return null;
  if (isPriceOf(route, hang.draft)) return { tile: price, dim: DIM_DECISION, draft: true };
  return { tile: price, dim: DIM_DECISION, offered: isFree(price) === true, raised: true };
}

const OWN = /^\/(?:tile|rent)\/(-?\d+)\/(-?\d+)$/u;

/** The tile a card of "My tiles" is about, from where it leads. */
export function cardTile(route: string | null): Tile | null {
  return route === null ? null : tileOf(OWN.exec(route.split('?')[0] ?? ''));
}

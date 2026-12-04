import { describe, expect, it } from 'vitest';
import { EMPTY_TILE_COLOUR } from '../grid/renderer';
import { resolvePreview } from './tile-preview';

const props = {
  accent_color: '#E8590C',
  image_url: 'https://cdn.test/i/a/256.webp',
  alt: 'Bakery',
};

describe('tile preview (live)', () => {
  it('shows the props before anything changes', () => {
    expect(resolvePreview(props, {})).toEqual({
      accent: '#E8590C',
      image: 'https://cdn.test/i/a/256.webp',
      label: 'Bakery',
    });
  });

  it('follows the upload: first picture, its accent when there is no colour picker', () => {
    expect(
      resolvePreview(props, { image: 'https://cdn.test/i/b/256.webp', imageAccent: '#2F9E44' }),
    ).toMatchObject({ accent: '#2F9E44', image: 'https://cdn.test/i/b/256.webp' });
    // All pictures removed: accent only (from the prop).
    expect(resolvePreview(props, { image: null, imageAccent: null })).toMatchObject({
      accent: '#E8590C',
      image: null,
    });
  });

  it('the colour picker wins over the picture accent; the title follows the form', () => {
    expect(
      resolvePreview(props, {
        image: 'blob:x',
        imageAccent: '#2F9E44',
        pickerColour: '#1A2B3C',
        title: '  New title ',
      }),
    ).toEqual({ accent: '#1A2B3C', image: 'blob:x', label: 'New title' });
    expect(resolvePreview(props, { typedColour: '#111111', title: '' })).toMatchObject({
      accent: '#111111',
      label: 'Bakery',
    });
    expect(resolvePreview({ ...props, accent_color: 'bad', image_url: null }, {})).toMatchObject({
      accent: EMPTY_TILE_COLOUR,
      image: null,
    });
  });
});

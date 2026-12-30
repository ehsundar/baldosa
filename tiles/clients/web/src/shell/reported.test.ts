import { describe, expect, it } from 'vitest';
import { HIDDEN_MS, REMEMBERED, ReportedPictures, reportedSheet, shownAnyway } from './reported';

function storage(first: string | null = null) {
  let kept = first;
  return {
    getItem: () => kept,
    setItem: (_: string, value: string) => {
      kept = value;
    },
  };
}

describe('ReportedPictures', () => {
  it('hides a reported picture on this device until we have looked', () => {
    let now = 1000;
    const device = storage();
    new ReportedPictures(device, () => now).add('a');
    const later = new ReportedPictures(device, () => now);
    expect(later.has('a')).toBe(true);
    expect(later.has('b')).toBe(false);
    now += HIDDEN_MS;
    expect(later.has('a')).toBe(false);
  });

  it('shows it when they ask, and remembers that', () => {
    const device = storage();
    const reported = new ReportedPictures(device);
    reported.add('a');
    reported.forget('a');
    expect(reported.has('a')).toBe(false);
    expect(new ReportedPictures(device).has('a')).toBe(false);
  });

  it('keeps the newest ones only, and survives a broken or missing storage', () => {
    const reported = new ReportedPictures(null);
    for (let i = 0; i <= REMEMBERED; i++) reported.add(String(i));
    expect(reported.has('0')).toBe(false);
    expect(reported.has(String(REMEMBERED))).toBe(true);
    expect(new ReportedPictures(storage('{nonsense')).has('a')).toBe(false);
    expect(new ReportedPictures(storage('[1, ["a"], ["b", 2]]'), () => 3).has('b')).toBe(true);
  });
});

it('“Show it anyway” names its tile', () => {
  const button = reportedSheet(3, -4, 'a').body?.[1] as { action: { route: string } };
  expect(shownAnyway(button.action.route)).toEqual({ x: 3, y: -4 });
  expect(shownAnyway('/tile/3/-4')).toBeNull();
});

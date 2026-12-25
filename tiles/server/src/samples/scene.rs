//! What the sample wall shows: the posters, their colours, and which goes where.

use crate::seed::SplitMix64;

/// The picture is `SIDE` × `SIDE` tiles (2 × 2 chunks), with the origin in the middle. The size belongs to
/// the drawing below; the world itself may have any shape.
pub const SIDE: i32 = 64;
/// The first column and row.
pub const MIN: i32 = -SIDE / 2;

/// Four flat colours that go together.
pub struct Palette {
    pub bg: &'static str,
    pub light: &'static str,
    pub mid: &'static str,
    pub dark: &'static str,
}

const fn palette(
    bg: &'static str,
    light: &'static str,
    mid: &'static str,
    dark: &'static str,
) -> Palette {
    Palette {
        bg,
        light,
        mid,
        dark,
    }
}

const NAVY: usize = 0;
const DEEP: usize = 1;
const TEAL: usize = 2;
const SAGE: usize = 3;
const SKY: usize = 4;
const ROSE: usize = 5;
const TERRA: usize = 6;
const GOLD: usize = 7;
const CREAM: usize = 8;
const PLUM: usize = 9;

/// In the order of the constants above.
pub const PALETTES: &[Palette] = &[
    palette("#1F3A5F", "#F1E4C8", "#E0B04C", "#8FC1C9"),
    palette("#16302B", "#F1E4C8", "#D98C80", "#E0B04C"),
    palette("#2F7F86", "#F1E4C8", "#E0B04C", "#16302B"),
    palette("#7C9A86", "#F1E4C8", "#16302B", "#C4583A"),
    palette("#8FC1C9", "#FFFFFF", "#C4583A", "#1F3A5F"),
    palette("#D98C80", "#F1E4C8", "#5B3A57", "#1F3A5F"),
    palette("#C4583A", "#F1E4C8", "#E0B04C", "#16302B"),
    palette("#E0B04C", "#FFF6DF", "#C4583A", "#16302B"),
    palette("#F1E4C8", "#C4583A", "#E0B04C", "#1F3A5F"),
    palette("#5B3A57", "#F1E4C8", "#D98C80", "#E0B04C"),
];

/// A little poster: an SVG with `{bg}`, `{light}`, `{mid}` and `{dark}` for its colours.
pub struct Motif {
    pub title: &'static str,
    pub blurb: &'static str,
    pub svg: &'static str,
}

macro_rules! motifs {
    ($($file:literal, $title:literal, $blurb:literal;)*) => {
        &[$(Motif {
            title: $title,
            blurb: $blurb,
            svg: include_str!(concat!("motifs/", $file, ".svg")),
        }),*]
    };
}

/// The first [`PATTERNS`] are floor patterns, the others pictures.
pub const MOTIFS: &[Motif] = motifs![
    "quarters", "Azulejo no. 1", "Four quarter circles, and a whole floor of them.";
    "star", "Eight-point star", "Two squares, one of them turned.";
    "petals", "Four petals", "Lay four together and a flower appears.";
    "rings", "Slow ripples", "Somebody dropped a pebble.";
    "checks", "Kitchen floor", "Best seen in socks.";
    "coffee", "Corner coffee", "Tiny place, big windows. Bring your own mug.";
    "hills", "Sunday hikes", "Easy walks with a good lunch at the end.";
    "boat", "Sail with us", "No experience needed, just a jumper.";
    "plant", "Plant swap", "Too many cuttings, not enough windowsills.";
    "cat", "Lost: one cat", "Answers to nothing, comes for tuna.";
    "bike", "Bike repairs", "Squeaks, punctures and wobbly wheels.";
    "book", "Book club", "One book a month. Finishing it is optional.";
    "bread", "Saturday sourdough", "Forty loaves from ten, until they are gone.";
    "record", "Vinyl nights", "Bring one record, play one side.";
    "chess", "Chess on Thursdays", "Beginners very welcome, clocks are not.";
    "moon", "Night walks", "Slow, quiet, and home before midnight.";
    "house", "Room to let", "Sunny, with a red door and a good neighbour.";
    "fish", "Fish market", "Early is better.";
    "lemon", "Lemons, free", "The tree got carried away again.";
    "wave", "Surf school", "You will fall in. That is the first lesson.";
    "kite", "Kites!", "All we need is a little wind.";
    "camera", "Portraits, cheap", "One good picture of you, at last.";
    "ice", "Two scoops", "Three, if nobody is looking.";
    "light", "The old lighthouse", "A hundred and twelve steps and one view.";
    "guitar", "Garage band", "Looking for a drummer. Always looking for a drummer.";
    "balloon", "Up, up", "The town is smaller than you think.";
    "mush", "Forest finds", "Look, photograph, leave it there.";
    "sun", "Good morning", "That is all. Have a nice day.";
    "letter", "Pen pals wanted", "Real paper, real stamps, slow answers.";
    "bird", "Bird watchers", "Bring binoculars and some patience.";
];
const PATTERNS: usize = 5;

/// One tile of the picture: indexes into [`MOTIFS`] and [`PALETTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub x: i32,
    pub y: i32,
    pub motif: usize,
    pub palette: usize,
}

/// The same drawing every time.
const RNG_SEED: u64 = 7;
/// Tiles left free, for people to take.
const FREE: f64 = 0.09;
const PATTERN_SHARE: f64 = 0.24;
/// A poster does not come back within this many tiles in a row, nor right below itself.
const APART: usize = 5;

/// The sample wall, row by row.
pub fn scene() -> Vec<Tile> {
    let mut rng = SplitMix64::new(RNG_SEED);
    let mut tiles: Vec<Tile> = Vec::new();
    for v in 0..SIDE {
        for u in 0..SIDE {
            let palette = colour(&mut rng, f64::from(u), f64::from(v));
            if rng.unit() < FREE {
                continue;
            }
            let (x, y) = (u + MIN, v + MIN);
            let above = tiles
                .iter()
                .rev()
                .take_while(|t| t.y >= y - 1)
                .find(|t| t.x == x && t.y == y - 1)
                .map(|t| t.motif);
            let motif = loop {
                let m = if rng.unit() < PATTERN_SHARE {
                    rng.below(PATTERNS)
                } else {
                    PATTERNS + rng.below(MOTIFS.len() - PATTERNS)
                };
                let near = tiles.iter().rev().take(APART).any(|t| t.motif == m);
                if !near && above != Some(m) {
                    break m;
                }
            };
            tiles.push(Tile {
                x,
                y,
                motif,
                palette,
            });
        }
    }
    tiles
}

/// The palette of column `u`, row `v`: a sun going down behind hills, over the sea. The outlines repeat
/// after [`SIDE`] columns, because the wall wraps: walking on past an edge, the hills go on.
fn colour(rng: &mut SplitMix64, u: f64, v: f64) -> usize {
    let side = f64::from(SIDE);
    let turn = std::f64::consts::TAU * u / side;
    // A hill of a height and width, `at` a column, measured the short way round.
    let hill = |at: f64, height: f64, width: f64| {
        let d = (u - at).abs();
        let d = d.min(side - d);
        height * (-d * d / width).exp()
    };
    // Right of the middle: the wall opens at the origin, where sun, sky and hills meet.
    let (sun_u, sun_v) = (side / 2.0 + 9.0, 28.0);
    let sun = (u - sun_u).hypot(v - sun_v);

    if v >= 46.0 + 2.0 * (2.0 * turn).sin() {
        let glitter = 3.0 + 5.0 * rng.unit();
        return if (u - sun_u).abs() < glitter {
            GOLD
        } else {
            pick(rng, &[NAVY, TEAL, TEAL, NAVY, SKY])
        };
    }
    if v > 40.0 - hill(24.0, 8.0, 90.0) - hill(60.0, 6.0, 50.0) + (3.0 * turn).sin() {
        return pick(rng, &[DEEP, DEEP, SAGE, DEEP, TEAL]);
    }
    if sun < 8.5 {
        return pick(rng, &[CREAM, CREAM, GOLD]);
    }
    if sun < 12.0 {
        return pick(rng, &[GOLD, GOLD, TERRA]);
    }
    // The bands of the sky run into each other.
    match v + (rng.unit() - 0.5) * 5.0 {
        h if h < 9.0 => NAVY,
        h if h < 16.0 => pick(rng, &[PLUM, PLUM, NAVY]),
        h if h < 23.0 => pick(rng, &[PLUM, ROSE, ROSE]),
        h if h < 31.0 => pick(rng, &[ROSE, TERRA, ROSE]),
        _ => pick(rng, &[TERRA, GOLD, GOLD]),
    }
}

fn pick(rng: &mut SplitMix64, among: &[usize]) -> usize {
    among[rng.below(among.len())]
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_scene_is_square_mostly_full_and_always_the_same() {
        let tiles = scene();
        assert_eq!(tiles, scene());
        let places: HashSet<_> = tiles.iter().map(|t| (t.x, t.y)).collect();
        assert_eq!(places.len(), tiles.len());
        let area = usize::try_from(SIDE * SIDE).unwrap();
        assert!((area * 88 / 100..area * 94 / 100).contains(&tiles.len()));
        let range = MIN..MIN + SIDE;
        assert!(
            tiles
                .iter()
                .all(|t| range.contains(&t.x) && range.contains(&t.y))
        );
    }

    #[test]
    fn neighbours_show_different_posters() {
        let tiles = scene();
        let by_place: std::collections::HashMap<_, _> =
            tiles.iter().map(|t| ((t.x, t.y), t.motif)).collect();
        for t in &tiles {
            for next in [(t.x + 1, t.y), (t.x, t.y + 1)] {
                assert_ne!(by_place.get(&next), Some(&t.motif), "{t:?}");
            }
        }
    }
}

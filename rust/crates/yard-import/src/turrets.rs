//! Finding the turrets of a model by what its file calls its objects.
//!
//! Many models keep each gun turret as an object of its own, and its barrels
//! as further objects, named or painted with a material named for what they
//! are. An object is taken for a piece of a turret when its name has one of
//! [`WORDS`] in it and it is small beside the whole model. Pieces that
//! touch belong to one turret. In a turret, a piece is a barrel when its name
//! says so or when it is long and thin; the rest is the turret's body. A
//! turret with nothing but long thin pieces has its biggest as the body.

use crate::math::wide;
use crate::model::Model;

/// What a turret's pieces are called.
const WORDS: [&str; 6] = ["turret", "gun", "cannon", "barrel", "weapon", "flak"];
/// A piece of a turret is no longer than this share of the model's longest side.
const LARGEST: f64 = 1.0 / 3.0;
/// Pieces whose boxes come within this share of the model's longest side of each other touch.
const TOUCHING: f64 = 0.005;
/// A piece this many times as long as it is wide or high is a barrel.
const LONG: f64 = 2.2;

/// A turret found in a model: the parts (indexes into [`Model::parts`])
/// that are its body, and those that are its barrels.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Turret {
    pub body: Vec<usize>,
    pub barrels: Vec<usize>,
}

/// The turrets of a model, in the order of their first part in the file.
pub fn find_turrets(model: &Model) -> Vec<Turret> {
    let ranges = model.part_ranges();
    let bounds_of = |range: &std::ops::Range<usize>| {
        let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for corner in model.triangles[range.clone()].iter().flat_map(|t| t.corners) {
            let p = wide(corner);
            for i in 0..3 {
                low[i] = low[i].min(p[i]);
                high[i] = high[i].max(p[i]);
            }
        }
        (low[0] <= high[0]).then_some((low, high))
    };
    let Some((low, high)) = bounds_of(&(0..model.triangles.len())) else { return Vec::new() };
    let longest = (0..3).map(|i| high[i] - low[i]).fold(0.0, f64::max);
    if longest <= 0.0 {
        return Vec::new();
    }
    // The pieces: part, box, and whether it is a barrel.
    struct Piece {
        part: usize,
        low: [f64; 3],
        high: [f64; 3],
        barrel: bool,
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for (part, range) in ranges.iter().enumerate() {
        let name = model.parts[part].name.to_lowercase();
        if !WORDS.iter().any(|word| name.contains(word)) {
            continue;
        }
        let Some((low, high)) = bounds_of(range) else { continue };
        let mut sides = [0, 1, 2].map(|i| high[i] - low[i]);
        sides.sort_by(|a, b| b.total_cmp(a));
        if sides[0] > longest * LARGEST {
            continue;
        }
        pieces.push(Piece { part, low, high, barrel: name.contains("barrel") || sides[0] >= LONG * sides[1] });
    }
    // Pieces that touch are one turret.
    let reach = longest * TOUCHING;
    let touch = |a: &Piece, b: &Piece| (0..3).all(|i| a.low[i] <= b.high[i] + reach && b.low[i] <= a.high[i] + reach);
    let mut turret_of: Vec<usize> = (0..pieces.len()).collect();
    loop {
        let mut joined = false;
        for a in 0..pieces.len() {
            for b in a + 1..pieces.len() {
                if turret_of[a] != turret_of[b] && touch(&pieces[a], &pieces[b]) {
                    let (keep, drop) = (turret_of[a].min(turret_of[b]), turret_of[a].max(turret_of[b]));
                    turret_of.iter_mut().filter(|t| **t == drop).for_each(|t| *t = keep);
                    joined = true;
                }
            }
        }
        if !joined {
            break;
        }
    }
    let mut out = Vec::new();
    for first in 0..pieces.len() {
        if turret_of[first] != first {
            continue;
        }
        let mine: Vec<&Piece> = pieces.iter().zip(&turret_of).filter(|(_, t)| **t == first).map(|(p, _)| p).collect();
        let mut turret = Turret::default();
        for piece in &mine {
            if piece.barrel { turret.barrels.push(piece.part) } else { turret.body.push(piece.part) }
        }
        if turret.body.is_empty() {
            // Nothing but long thin pieces: the biggest is the body.
            let volume = |p: &&Piece| (0..3).map(|i| p.high[i] - p.low[i]).product::<f64>();
            let biggest = mine.iter().max_by(|a, b| volume(a).total_cmp(&volume(b))).expect("a turret has a piece").part;
            turret.barrels.retain(|part| *part != biggest);
            turret.body.push(biggest);
        }
        out.push(turret);
    }
    out
}

/// Which group each triangle of the model belongs to, for cutting the
/// turrets apart from the hull: 0 for the hull, `1 + 2 * t` for the body of
/// turret `t` and `2 + 2 * t` for its barrels.
pub fn turret_groups(model: &Model, turrets: &[Turret]) -> Vec<u32> {
    let ranges = model.part_ranges();
    let mut groups = vec![0u32; model.triangles.len()];
    for (t, turret) in turrets.iter().enumerate() {
        for (parts, group) in [(&turret.body, 1 + 2 * t as u32), (&turret.barrels, 2 + 2 * t as u32)] {
            for part in parts {
                groups[ranges[*part].clone()].fill(group);
            }
        }
    }
    groups
}

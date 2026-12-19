//! Prints which way a model's faces look, by area: each face's unit normal
//! with its parts made positive and rounded to a twentieth.
//!
//!     cargo run -p yard-import --release --example normals -- <file>
use std::collections::BTreeMap;
use yard_import::read;

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let model = read(&path, &std::fs::read(&path).expect("readable file")).expect("a model");
    let mut by_way: BTreeMap<[i32; 3], f64> = BTreeMap::new();
    let mut total = 0.0;
    for t in &model.triangles {
        let p = t.corners.map(|c| c.map(f64::from));
        let (a, b) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
        let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let twice = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if twice <= 0.0 {
            continue;
        }
        let way = n.map(|v| (v.abs() / twice * 20.0).round() as i32);
        *by_way.entry(way).or_default() += twice / 2.0;
        total += twice / 2.0;
    }
    let mut ways: Vec<_> = by_way.into_iter().collect();
    ways.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (way, area) in ways.iter().take(30) {
        println!("{:5.1}%  x {:.2}  y {:.2}  z {:.2}", 100.0 * area / total, way[0] as f64 / 20.0, way[1] as f64 / 20.0, way[2] as f64 / 20.0);
    }
}

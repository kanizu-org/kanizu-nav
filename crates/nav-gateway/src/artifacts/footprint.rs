//! Simplifies a venue outline to the few vertices the world map draws.
//!
//! Works on plane coordinates in metres and only ever *selects* vertices, so
//! every published corner is one the venue really has.

/// How far a simplified edge may pass from the outline, to begin with.
const TOLERANCE_M: f64 = 1.0;
/// Each retry allows this much more, until the vertices fit the budget.
const TOLERANCE_STEP: f64 = 1.25;
/// Smaller rings are drafting debris.
const MIN_RING_AREA_M2: f64 = 1.0;
/// `footprint_e7.maxItems` of `world-index.v1`.
const MAX_RINGS: usize = 21;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    /// `[lon, lat]`, degrees × 1e7: what is published.
    pub e7: [i32; 2],
    /// `[east, north]` metres: what is measured.
    pub m: [f64; 2],
}

/// Open rings of `outline` with at most `max_vertices` between them, largest
/// ring first. No ring crosses or touches itself. Empty when nothing in
/// `outline` encloses an area.
pub fn simplify(outline: Vec<Vec<Vertex>>, max_vertices: usize) -> Vec<Vec<[i32; 2]>> {
    let mut rings: Vec<(f64, Vec<Vertex>)> = outline
        .into_iter()
        .map(|mut ring| {
            ring.dedup_by_key(|v| v.e7);
            while ring.len() > 1 && ring.first().map(|v| v.e7) == ring.last().map(|v| v.e7) {
                ring.pop();
            }
            // The hull's area: the two halves of a figure of eight cancel out in its own.
            (area(&hull(&ring)), ring)
        })
        .filter(|(area, _)| *area >= MIN_RING_AREA_M2)
        .collect();
    rings.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Every ring keeps at least three vertices, so this is what makes the loop end.
    rings.truncate(MAX_RINGS.min(max_vertices / 3));

    let mut tolerance = TOLERANCE_M;
    loop {
        let simple: Vec<Vec<Vertex>> = rings.iter().map(|(_, ring)| simplify_ring(ring, tolerance, max_vertices)).collect();
        if simple.iter().map(Vec::len).sum::<usize>() <= max_vertices {
            return simple.into_iter().map(|ring| ring.into_iter().map(|v| v.e7).collect()).collect();
        }
        tolerance *= TOLERANCE_STEP;
    }
}

fn simplify_ring(ring: &[Vertex], tolerance: f64, max_vertices: usize) -> Vec<Vertex> {
    let out = douglas_peucker(ring, tolerance);
    // A ring over the budget is simplified again anyway; do not pay for the quadratic check.
    if out.len() > max_vertices || is_simple(&out) {
        out
    } else {
        // Shortcuts can cross where the outline folds back on itself. Its hull never does.
        douglas_peucker(&hull(ring), tolerance)
    }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn area(ring: &[Vertex]) -> f64 {
    let Some(first) = ring.first() else { return 0.0 };
    // Measured from a vertex: the products stay small.
    ring.windows(2).map(|w| cross(sub(w[0].m, first.m), sub(w[1].m, first.m))).sum::<f64>().abs() / 2.0
}

/// Distance from `p` to the segment `a`–`b`.
fn distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (ab, ap) = (sub(b, a), sub(p, a));
    let length2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if length2 > 0.0 { ((ap[0] * ab[0] + ap[1] * ab[1]) / length2).clamp(0.0, 1.0) } else { 0.0 };
    (ap[0] - t * ab[0]).hypot(ap[1] - t * ab[1])
}

fn farthest(ring: &[Vertex], from: impl Fn([f64; 2]) -> f64) -> usize {
    (0..ring.len()).max_by(|&a, &b| from(ring[a].m).total_cmp(&from(ring[b].m))).unwrap_or(0)
}

/// Douglas–Peucker on a closed ring, started from a wide triangle of its own
/// vertices. The triangle is always kept, so a ring never collapses.
fn douglas_peucker(ring: &[Vertex], tolerance: f64) -> Vec<Vertex> {
    let n = ring.len();
    let to_point = |from: usize| move |p: [f64; 2]| distance(p, ring[from].m, ring[from].m);
    let a = farthest(ring, to_point(0));
    let b = farthest(ring, to_point(a));
    let c = farthest(ring, |p| cross(sub(ring[b].m, ring[a].m), sub(p, ring[a].m)).abs());
    let mut corners = [a, b, c];
    corners.sort_unstable();

    let mut keep = vec![false; n];
    corners.iter().for_each(|&corner| keep[corner] = true);
    // Spans run forwards and may pass the end of the ring.
    let mut spans = vec![(corners[0], corners[1]), (corners[1], corners[2]), (corners[2], corners[0] + n)];
    while let Some((from, to)) = spans.pop() {
        let (start, end) = (ring[from % n].m, ring[to % n].m);
        let worst = (from + 1..to).map(|i| (i, distance(ring[i % n].m, start, end))).max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((split, _)) = worst.filter(|(_, d)| *d > tolerance) {
            keep[split % n] = true;
            spans.extend([(from, split), (split, to)]);
        }
    }
    ring.iter().zip(keep).filter_map(|(v, keep)| keep.then_some(*v)).collect()
}

/// Counter-clockwise convex hull (monotone chain), without collinear vertices.
fn hull(ring: &[Vertex]) -> Vec<Vertex> {
    let mut sorted = ring.to_vec();
    sorted.sort_by(|a, b| a.m[0].total_cmp(&b.m[0]).then(a.m[1].total_cmp(&b.m[1])));
    let chain = |vertices: &mut dyn Iterator<Item = &Vertex>| {
        let mut out: Vec<Vertex> = Vec::new();
        for v in vertices {
            while out.len() >= 2 && cross(sub(out[out.len() - 1].m, out[out.len() - 2].m), sub(v.m, out[out.len() - 2].m)) <= 0.0 {
                out.pop();
            }
            out.push(*v);
        }
        // The other chain starts with this vertex.
        out.pop();
        out
    };
    let mut hull = chain(&mut sorted.iter());
    hull.extend(chain(&mut sorted.iter().rev()));
    hull
}

/// No vertex repeats and no two edges meet except neighbours at their shared corner.
fn is_simple(ring: &[Vertex]) -> bool {
    let n = ring.len();
    let edge = |i: usize| (ring[i].m, ring[(i + 1) % n].m);
    (0..n).all(|i| (i + 1..n).all(|j| ring[i].e7 != ring[j].e7 && (j == i + 1 || (i == 0 && j == n - 1) || !meet(edge(i), edge(j)))))
}

fn meet((a, b): ([f64; 2], [f64; 2]), (c, d): ([f64; 2], [f64; 2])) -> bool {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| cross(sub(q, p), sub(r, p));
    let (c_side, d_side) = (side(a, b, c), side(a, b, d));
    let (a_side, b_side) = (side(c, d, a), side(c, d, b));
    let apart = |x: f64, y: f64| (x > 0.0 && y > 0.0) || (x < 0.0 && y < 0.0);
    if apart(c_side, d_side) || apart(a_side, b_side) {
        return false;
    }
    // Collinear edges pass the side test wherever they are; their extents decide.
    (0..2).all(|axis| a[axis].max(b[axis]) >= c[axis].min(d[axis]) && c[axis].max(d[axis]) >= a[axis].min(b[axis]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(points: impl IntoIterator<Item = [f64; 2]>) -> Vec<Vertex> {
        points.into_iter().map(|m| Vertex { e7: m.map(|v| (v * 100.0).round() as i32), m }).collect()
    }

    fn metres(ring: &[[i32; 2]]) -> Vec<Vertex> {
        self::ring(ring.iter().map(|p| p.map(|v| f64::from(v) / 100.0)))
    }

    #[test]
    fn a_closed_rectangle_with_survey_noise_becomes_its_four_corners() {
        let noisy = ring([[0.0, 0.0], [30.0, 0.4], [60.0, 0.0], [60.0, 20.0], [25.0, 20.3], [0.0, 20.0], [0.0, 0.0]]);
        let out = simplify(vec![noisy], 64);
        assert_eq!(out.len(), 1);
        let mut corners = out[0].clone();
        corners.sort_unstable();
        assert_eq!(corners, [[0, 0], [0, 2000], [6000, 0], [6000, 2000]]);
        // A recess deeper than the tolerance is part of the shape.
        let recess = ring([[0.0, 0.0], [30.0, 3.0], [60.0, 0.0], [60.0, 20.0], [0.0, 20.0]]);
        assert_eq!(simplify(vec![recess], 64)[0].len(), 5);
    }

    #[test]
    fn the_largest_rings_share_the_vertex_budget() {
        let circle = |cx: f64, r: f64| {
            ring((0..500).map(move |i| {
                let t = f64::from(i) / 500.0 * std::f64::consts::TAU;
                [cx + r * t.cos(), r * t.sin()]
            }))
        };
        let outline: Vec<_> =
            (0..40).map(|i| circle(f64::from(i) * 300.0, 10.0 + 3.0 * f64::from(i))).chain([ring([[0.0, 0.0], [0.5, 0.0], [0.0, 0.5]])]).collect();
        for budget in [64, 32, 16] {
            let out = simplify(outline.clone(), budget);
            assert_eq!(out.len(), 21.min(budget / 3));
            assert!(out.iter().map(Vec::len).sum::<usize>() <= budget);
            assert!(out.iter().all(|r| r.len() >= 3 && is_simple(&metres(r))));
            let areas: Vec<f64> = out.iter().map(|r| area(&metres(r))).collect();
            assert!(areas[0] > areas[out.len() - 1], "{areas:?}");
        }
    }

    #[test]
    fn a_dense_folded_outline_never_crosses_itself() {
        // A comb: long thin teeth, where a coarse shortcut would cut across its neighbours.
        let mut points = vec![[0.0, -5.0]];
        for tooth in 0..60 {
            let x = f64::from(tooth) * 4.0;
            let reach = 40.0 + 25.0 * (f64::from(tooth) * 1.7).sin();
            points.extend([[x, 0.0], [x + 1.0, reach], [x + 2.0, reach * 0.9], [x + 3.0, 0.0]]);
        }
        points.push([240.0, -5.0]);
        for budget in [64, 32, 16, 8, 3] {
            let out = simplify(vec![ring(points.clone())], budget);
            assert!((3..=budget).contains(&out[0].len()));
            assert!(is_simple(&metres(&out[0])), "{budget}: {:?}", out[0]);
        }
    }

    #[test]
    fn crossed_or_pinched_outlines_fall_back_to_their_hull() {
        let crossed = ring([[0.0, 0.0], [40.0, 30.0], [40.0, 0.0], [10.0, 30.0]]);
        let pinched = ring([[0.0, 0.0], [20.0, 20.0], [40.0, 0.0], [40.0, 40.0], [20.0, 20.0], [0.0, 40.0]]);
        for outline in [crossed, pinched] {
            assert!(!is_simple(&outline));
            let out = simplify(vec![outline], 64);
            assert_eq!(out[0].len(), 4);
            assert!(is_simple(&metres(&out[0])));
        }
    }

    #[test]
    fn nothing_with_an_area_means_no_footprint() {
        let line = ring([[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]]);
        assert!(simplify(vec![Vec::new(), ring([[1.0, 1.0]]), line], 64).is_empty());
    }
}

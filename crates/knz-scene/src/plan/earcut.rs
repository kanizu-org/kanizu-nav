//! Ear clipping of simple polygons with holes.
//!
//! The algorithm is mapbox/earcut's (ISC licence): holes are bridged into
//! the outer ring at their leftmost vertex, then ears are clipped off a
//! circular doubly linked list, with a z-order curve to find the vertices
//! inside a candidate ear on large rings. When no ear is left it drops
//! duplicate and collinear vertices, then cuts out local self-intersections,
//! then splits the ring along a valid diagonal and starts over on both
//! halves. Whatever the input (wrong winding, duplicates, collinear runs,
//! pinched or degenerate rings) it terminates and never panics; a ring with
//! no area yields no triangles.

use std::cmp::Ordering;

const NIL: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
struct Node {
    /// Index of the vertex in the caller's array.
    i: u32,
    x: f64,
    y: f64,
    prev: u32,
    next: u32,
    z: u32,
    prev_z: u32,
    next_z: u32,
    steiner: bool,
}

struct Earcut<'a> {
    nodes: Vec<Node>,
    triangles: &'a mut Vec<u32>,
    min: [f64; 2],
    inv_size: f64,
}

/// Rings with fewer points than this are clipped without the z-order index.
const HASH_THRESHOLD: usize = 80;

/// Triangulates the polygon whose rings are `points[rings[k]..rings[k + 1]]`
/// (the last ring runs to the end): the first ring is the outline, the
/// others are holes. Pushes vertex indices into `points`, three per
/// triangle, onto `out`.
pub fn triangulate(points: &[[f64; 2]], rings: &[usize], out: &mut Vec<u32>) {
    let Some(&first) = rings.first() else { return };
    // NaN would fail every comparison the clipper leans on to terminate.
    if !points.iter().flatten().all(|v| v.is_finite()) {
        return;
    }
    let ring_end = |k: usize| rings.get(k + 1).copied().unwrap_or(points.len());
    let mut e = Earcut { nodes: Vec::with_capacity(points.len() * 3 / 2), triangles: out, min: [0.0; 2], inv_size: 0.0 };
    let Some(mut outer) = e.linked_list(points, first, ring_end(0), true) else { return };
    if e.nodes[outer as usize].next == e.nodes[outer as usize].prev {
        return;
    }
    if rings.len() > 1 {
        outer = e.eliminate_holes(points, rings, ring_end, outer);
    }
    if points.len() > HASH_THRESHOLD {
        let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in points {
            for k in 0..2 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        let size = (max[0] - min[0]).max(max[1] - min[1]);
        e.min = min;
        e.inv_size = if size > 0.0 { 32_767.0 / size } else { 0.0 };
    }
    e.earcut_linked(outer, 0);
}

/// Twice the signed area of the triangle `p q r`; negative when it turns left in earcut's frame.
fn area(p: &Node, q: &Node, r: &Node) -> f64 {
    (q.y - p.y) * (r.x - q.x) - (q.x - p.x) * (r.y - q.y)
}

fn equals(a: &Node, b: &Node) -> bool {
    a.x == b.x && a.y == b.y
}

#[allow(clippy::too_many_arguments)]
fn point_in_triangle(ax: f64, ay: f64, bx: f64, by: f64, cx: f64, cy: f64, px: f64, py: f64) -> bool {
    (cx - px) * (ay - py) >= (ax - px) * (cy - py) && (ax - px) * (by - py) >= (bx - px) * (ay - py) && (bx - px) * (cy - py) >= (cx - px) * (by - py)
}

fn sign(v: f64) -> i8 {
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// `q` lies on the segment `p r`, given that the three are collinear.
fn on_segment(p: &Node, q: &Node, r: &Node) -> bool {
    q.x <= p.x.max(r.x) && q.x >= p.x.min(r.x) && q.y <= p.y.max(r.y) && q.y >= p.y.min(r.y)
}

fn intersects(p1: &Node, q1: &Node, p2: &Node, q2: &Node) -> bool {
    let (o1, o2, o3, o4) = (sign(area(p1, q1, p2)), sign(area(p1, q1, q2)), sign(area(p2, q2, p1)), sign(area(p2, q2, q1)));
    (o1 != o2 && o3 != o4)
        || (o1 == 0 && on_segment(p1, p2, q1))
        || (o2 == 0 && on_segment(p1, q2, q1))
        || (o3 == 0 && on_segment(p2, p1, q2))
        || (o4 == 0 && on_segment(p2, q1, q2))
}

/// Interleaves the bits of `x` and `y`, each scaled to `0..32767`.
fn z_order(x: f64, y: f64, min: [f64; 2], inv_size: f64) -> u32 {
    let spread = |v: f64| {
        let mut v = (v * inv_size) as u32;
        v = (v | (v << 8)) & 0x00ff_00ff;
        v = (v | (v << 4)) & 0x0f0f_0f0f;
        v = (v | (v << 2)) & 0x3333_3333;
        (v | (v << 1)) & 0x5555_5555
    };
    spread(x - min[0]) | (spread(y - min[1]) << 1)
}

impl Earcut<'_> {
    fn n(&self, i: u32) -> &Node {
        &self.nodes[i as usize]
    }

    fn next(&self, i: u32) -> u32 {
        self.nodes[i as usize].next
    }

    fn prev(&self, i: u32) -> u32 {
        self.nodes[i as usize].prev
    }

    fn area3(&self, p: u32, q: u32, r: u32) -> f64 {
        area(self.n(p), self.n(q), self.n(r))
    }

    fn insert(&mut self, i: u32, x: f64, y: f64, last: Option<u32>) -> u32 {
        let id = self.nodes.len() as u32;
        let mut node = Node { i, x, y, prev: id, next: id, z: 0, prev_z: NIL, next_z: NIL, steiner: false };
        if let Some(last) = last {
            let after = self.next(last);
            node.next = after;
            node.prev = last;
            self.nodes[after as usize].prev = id;
            self.nodes[last as usize].next = id;
        }
        self.nodes.push(node);
        id
    }

    fn remove(&mut self, p: u32) {
        let Node { prev, next, prev_z, next_z, .. } = self.nodes[p as usize];
        self.nodes[next as usize].prev = prev;
        self.nodes[prev as usize].next = next;
        if prev_z != NIL {
            self.nodes[prev_z as usize].next_z = next_z;
        }
        if next_z != NIL {
            self.nodes[next_z as usize].prev_z = prev_z;
        }
    }

    /// The ring `points[start..end]` as a circular list, wound as `clockwise`
    /// asks (in earcut's sense), without its closing duplicate.
    fn linked_list(&mut self, points: &[[f64; 2]], start: usize, end: usize, clockwise: bool) -> Option<u32> {
        let ring = points.get(start..end.min(points.len()))?;
        let mut sum = 0.0;
        for (k, p) in ring.iter().enumerate() {
            let q = ring[(k + ring.len() - 1) % ring.len()];
            sum += (q[0] - p[0]) * (p[1] + q[1]);
        }
        let mut last = None;
        let mut push = |e: &mut Self, k: usize| {
            let p = ring[k];
            last = Some(e.insert((start + k) as u32, p[0], p[1], last));
        };
        if clockwise == (sum > 0.0) {
            (0..ring.len()).for_each(|k| push(self, k));
        } else {
            (0..ring.len()).rev().for_each(|k| push(self, k));
        }
        let mut last = last?;
        if equals(self.n(last), self.n(self.next(last))) {
            let next = self.next(last);
            self.remove(last);
            last = next;
        }
        Some(last)
    }

    /// Drops duplicate and collinear vertices from `start` round to `end`.
    fn filter_points(&mut self, start: u32, end: Option<u32>) -> u32 {
        let mut end = end.unwrap_or(start);
        let mut p = start;
        loop {
            let mut again = false;
            let (prev, next) = (self.prev(p), self.next(p));
            if !self.n(p).steiner && (equals(self.n(p), self.n(next)) || self.area3(prev, p, next) == 0.0) {
                self.remove(p);
                p = prev;
                end = prev;
                if p == self.next(p) {
                    break;
                }
                again = true;
            } else {
                p = next;
            }
            if !again && p == end {
                break;
            }
        }
        end
    }

    fn earcut_linked(&mut self, ear: u32, pass: u8) {
        let mut ear = ear;
        if pass == 0 && self.inv_size > 0.0 {
            self.index_curve(ear);
        }
        let mut stop = ear;
        while self.prev(ear) != self.next(ear) {
            let (prev, next) = (self.prev(ear), self.next(ear));
            let is_ear = if self.inv_size > 0.0 { self.is_ear_hashed(ear) } else { self.is_ear(ear) };
            if is_ear {
                let (a, b, c) = (self.n(prev).i, self.n(ear).i, self.n(next).i);
                self.triangles.extend_from_slice(&[a, b, c]);
                self.remove(ear);
                ear = self.next(next);
                stop = ear;
                continue;
            }
            ear = next;
            if ear == stop {
                match pass {
                    0 => {
                        let start = self.filter_points(ear, None);
                        self.earcut_linked(start, 1);
                    }
                    1 => {
                        let start = self.filter_points(ear, None);
                        let start = self.cure_local_intersections(start);
                        self.earcut_linked(start, 2);
                    }
                    _ => self.split_earcut(ear),
                }
                break;
            }
        }
    }

    /// The bounding box of the triangle `a b c`.
    fn triangle_box(&self, a: u32, b: u32, c: u32) -> [f64; 4] {
        let (a, b, c) = (self.n(a), self.n(b), self.n(c));
        [a.x.min(b.x).min(c.x), a.y.min(b.y).min(c.y), a.x.max(b.x).max(c.x), a.y.max(b.y).max(c.y)]
    }

    /// `p`, a vertex other than the ear's own, lies in the ear and is not a reflex corner of its ring.
    fn blocks(&self, [x0, y0, x1, y1]: [f64; 4], a: u32, b: u32, c: u32, p: u32) -> bool {
        let (na, nb, nc, np) = (self.n(a), self.n(b), self.n(c), self.n(p));
        np.x >= x0
            && np.x <= x1
            && np.y >= y0
            && np.y <= y1
            && point_in_triangle(na.x, na.y, nb.x, nb.y, nc.x, nc.y, np.x, np.y)
            && self.area3(self.prev(p), p, self.next(p)) >= 0.0
    }

    fn is_ear(&self, ear: u32) -> bool {
        let (a, b, c) = (self.prev(ear), ear, self.next(ear));
        // Not a left turn, NaN included.
        if self.area3(a, b, c).partial_cmp(&0.0) != Some(Ordering::Less) {
            return false;
        }
        let bounds = self.triangle_box(a, b, c);
        let mut p = self.next(c);
        while p != a {
            if self.blocks(bounds, a, b, c, p) {
                return false;
            }
            p = self.next(p);
        }
        true
    }

    fn is_ear_hashed(&self, ear: u32) -> bool {
        let (a, b, c) = (self.prev(ear), ear, self.next(ear));
        // Not a left turn, NaN included.
        if self.area3(a, b, c).partial_cmp(&0.0) != Some(Ordering::Less) {
            return false;
        }
        let bounds = self.triangle_box(a, b, c);
        let min_z = z_order(bounds[0], bounds[1], self.min, self.inv_size);
        let max_z = z_order(bounds[2], bounds[3], self.min, self.inv_size);
        let other = |p: u32| p != a && p != c && self.blocks(bounds, a, b, c, p);
        let (mut p, mut n) = (self.n(ear).prev_z, self.n(ear).next_z);
        while p != NIL && self.n(p).z >= min_z && n != NIL && self.n(n).z <= max_z {
            if other(p) {
                return false;
            }
            p = self.n(p).prev_z;
            if other(n) {
                return false;
            }
            n = self.n(n).next_z;
        }
        while p != NIL && self.n(p).z >= min_z {
            if other(p) {
                return false;
            }
            p = self.n(p).prev_z;
        }
        while n != NIL && self.n(n).z <= max_z {
            if other(n) {
                return false;
            }
            n = self.n(n).next_z;
        }
        true
    }

    /// Clips the two triangles of every local self-intersection `a p p.next b`.
    fn cure_local_intersections(&mut self, start: u32) -> u32 {
        let mut start = start;
        let mut p = start;
        loop {
            let a = self.prev(p);
            let b = self.next(self.next(p));
            if !equals(self.n(a), self.n(b))
                && intersects(self.n(a), self.n(p), self.n(self.next(p)), self.n(b))
                && self.locally_inside(a, b)
                && self.locally_inside(b, a)
            {
                let (ia, ip, ib) = (self.n(a).i, self.n(p).i, self.n(b).i);
                self.triangles.extend_from_slice(&[ia, ip, ib]);
                let next = self.next(p);
                self.remove(p);
                self.remove(next);
                p = b;
                start = b;
            }
            p = self.next(p);
            if p == start {
                break;
            }
        }
        self.filter_points(p, None)
    }

    /// Splits the ring along the first valid diagonal and clips both halves.
    fn split_earcut(&mut self, start: u32) {
        let mut a = start;
        loop {
            let mut b = self.next(self.next(a));
            while b != self.prev(a) {
                if self.n(a).i != self.n(b).i && self.is_valid_diagonal(a, b) {
                    let c = self.split_polygon(a, b);
                    let a = self.filter_points(a, Some(self.next(a)));
                    let c = self.filter_points(c, Some(self.next(c)));
                    self.earcut_linked(a, 0);
                    self.earcut_linked(c, 0);
                    return;
                }
                b = self.next(b);
            }
            a = self.next(a);
            if a == start {
                return;
            }
        }
    }

    fn eliminate_holes(&mut self, points: &[[f64; 2]], rings: &[usize], ring_end: impl Fn(usize) -> usize, outer: u32) -> u32 {
        let mut queue = Vec::with_capacity(rings.len() - 1);
        for (k, &start) in rings.iter().enumerate().skip(1) {
            if let Some(list) = self.linked_list(points, start, ring_end(k), false) {
                if list == self.next(list) {
                    self.nodes[list as usize].steiner = true;
                }
                queue.push(self.leftmost(list));
            }
        }
        knz_core::sort::shell_sort_by(&mut queue, |&a, &b| self.n(a).x.total_cmp(&self.n(b).x).then(self.n(a).y.total_cmp(&self.n(b).y)).then(a.cmp(&b)));
        let mut outer = outer;
        for hole in queue {
            outer = self.eliminate_hole(hole, outer);
        }
        outer
    }

    fn eliminate_hole(&mut self, hole: u32, outer: u32) -> u32 {
        let Some(bridge) = self.find_hole_bridge(hole, outer) else { return outer };
        let reverse = self.split_polygon(bridge, hole);
        self.filter_points(reverse, Some(self.next(reverse)));
        self.filter_points(bridge, Some(self.next(bridge)))
    }

    /// The outer vertex the hole's leftmost vertex `hole` can be joined to.
    fn find_hole_bridge(&self, hole: u32, outer: u32) -> Option<u32> {
        let (hx, hy) = (self.n(hole).x, self.n(hole).y);
        let mut qx = f64::NEG_INFINITY;
        let mut m = None;
        let mut p = outer;
        // The nearest segment left of the hole on the horizontal ray through it.
        loop {
            let (np, nn) = (self.n(p), self.n(self.next(p)));
            if hy <= np.y && hy >= nn.y && nn.y != np.y {
                let x = np.x + (hy - np.y) * (nn.x - np.x) / (nn.y - np.y);
                if x <= hx && x > qx {
                    qx = x;
                    m = Some(if np.x < nn.x { p } else { self.next(p) });
                    if x == hx {
                        // The hole touches the outline: join them where they meet.
                        return m;
                    }
                }
            }
            p = self.next(p);
            if p == outer {
                break;
            }
        }
        let mut m = m?;
        // A vertex inside the triangle (hole, intersection, segment end) that
        // sees the hole at the smallest angle is a better bridge.
        let stop = m;
        let (mx, my) = (self.n(m).x, self.n(m).y);
        let mut tan_min = f64::INFINITY;
        p = m;
        loop {
            let np = self.n(p);
            let (ax, cx) = if hy < my { (hx, qx) } else { (qx, hx) };
            if hx >= np.x && np.x >= mx && hx != np.x && point_in_triangle(ax, hy, mx, my, cx, hy, np.x, np.y) {
                let tan = (hy - np.y).abs() / (hx - np.x);
                let nm = self.n(m);
                if self.locally_inside(p, hole) && (tan < tan_min || (tan == tan_min && (np.x > nm.x || (np.x == nm.x && self.sector_contains_sector(m, p))))) {
                    m = p;
                    tan_min = tan;
                }
            }
            p = self.next(p);
            if p == stop {
                break;
            }
        }
        Some(m)
    }

    fn sector_contains_sector(&self, m: u32, p: u32) -> bool {
        self.area3(self.prev(m), m, self.prev(p)) < 0.0 && self.area3(self.next(p), m, self.next(m)) < 0.0
    }

    fn leftmost(&self, start: u32) -> u32 {
        let (mut p, mut best) = (start, start);
        loop {
            let (np, nb) = (self.n(p), self.n(best));
            if np.x < nb.x || (np.x == nb.x && np.y < nb.y) {
                best = p;
            }
            p = self.next(p);
            if p == start {
                return best;
            }
        }
    }

    fn is_valid_diagonal(&self, a: u32, b: u32) -> bool {
        let (na, nb) = (self.n(a), self.n(b));
        self.n(self.next(a)).i != nb.i
            && self.n(self.prev(a)).i != nb.i
            && !self.intersects_polygon(a, b)
            && ((self.locally_inside(a, b)
                && self.locally_inside(b, a)
                && self.middle_inside(a, b)
                && (self.area3(self.prev(a), a, self.prev(b)) != 0.0 || self.area3(a, self.prev(b), b) != 0.0))
                || (equals(na, nb) && self.area3(self.prev(a), a, self.next(a)) > 0.0 && self.area3(self.prev(b), b, self.next(b)) > 0.0))
    }

    fn intersects_polygon(&self, a: u32, b: u32) -> bool {
        let (ia, ib) = (self.n(a).i, self.n(b).i);
        let mut p = a;
        loop {
            let next = self.next(p);
            let (ip, inext) = (self.n(p).i, self.n(next).i);
            if ip != ia && inext != ia && ip != ib && inext != ib && intersects(self.n(p), self.n(next), self.n(a), self.n(b)) {
                return true;
            }
            p = next;
            if p == a {
                return false;
            }
        }
    }

    fn locally_inside(&self, a: u32, b: u32) -> bool {
        let (prev, next) = (self.prev(a), self.next(a));
        if self.area3(prev, a, next) < 0.0 {
            self.area3(a, b, next) >= 0.0 && self.area3(a, prev, b) >= 0.0
        } else {
            self.area3(a, b, prev) < 0.0 || self.area3(a, next, b) < 0.0
        }
    }

    fn middle_inside(&self, a: u32, b: u32) -> bool {
        let (px, py) = ((self.n(a).x + self.n(b).x) / 2.0, (self.n(a).y + self.n(b).y) / 2.0);
        let mut inside = false;
        let mut p = a;
        loop {
            let (np, nn) = (self.n(p), self.n(self.next(p)));
            if (np.y > py) != (nn.y > py) && nn.y != np.y && px < (nn.x - np.x) * (py - np.y) / (nn.y - np.y) + np.x {
                inside = !inside;
            }
            p = self.next(p);
            if p == a {
                return inside;
            }
        }
    }

    /// Joins `a` and `b` by a diagonal, splitting the ring in two. Returns
    /// the copy of `b` on the half that does not hold `a`.
    fn split_polygon(&mut self, a: u32, b: u32) -> u32 {
        let (na, nb) = (*self.n(a), *self.n(b));
        let a2 = self.nodes.len() as u32;
        let b2 = a2 + 1;
        let blank = |n: Node| Node { prev: NIL, next: NIL, z: 0, prev_z: NIL, next_z: NIL, steiner: false, ..n };
        self.nodes.push(blank(na));
        self.nodes.push(blank(nb));
        let (an, bp) = (na.next, nb.prev);
        self.nodes[a as usize].next = b;
        self.nodes[b as usize].prev = a;
        self.nodes[a2 as usize].next = an;
        self.nodes[an as usize].prev = a2;
        self.nodes[b2 as usize].next = a2;
        self.nodes[a2 as usize].prev = b2;
        self.nodes[bp as usize].next = b2;
        self.nodes[b2 as usize].prev = bp;
        b2
    }

    /// Z-orders the ring for [`is_ear_hashed`](Self::is_ear_hashed).
    fn index_curve(&mut self, start: u32) {
        let mut p = start;
        loop {
            let node = &mut self.nodes[p as usize];
            if node.z == 0 {
                node.z = z_order(node.x, node.y, self.min, self.inv_size);
            }
            node.prev_z = node.prev;
            node.next_z = node.next;
            p = node.next;
            if p == start {
                break;
            }
        }
        let last = self.n(p).prev_z;
        self.nodes[last as usize].next_z = NIL;
        self.nodes[p as usize].prev_z = NIL;
        self.sort_linked(p);
    }

    /// Simon Tatham's merge sort of the `next_z` list on `z`.
    fn sort_linked(&mut self, list: u32) {
        let mut list = list;
        let mut in_size = 1usize;
        loop {
            let mut p = list;
            list = NIL;
            let mut tail = NIL;
            let mut merges = 0;
            while p != NIL {
                merges += 1;
                let mut q = p;
                let mut p_size = 0;
                for _ in 0..in_size {
                    p_size += 1;
                    q = self.n(q).next_z;
                    if q == NIL {
                        break;
                    }
                }
                let mut q_size = in_size;
                while p_size > 0 || (q_size > 0 && q != NIL) {
                    let e;
                    if p_size != 0 && (q_size == 0 || q == NIL || self.n(p).z <= self.n(q).z) {
                        e = p;
                        p = self.n(p).next_z;
                        p_size -= 1;
                    } else {
                        e = q;
                        q = self.n(q).next_z;
                        q_size -= 1;
                    }
                    if tail != NIL {
                        self.nodes[tail as usize].next_z = e;
                    } else {
                        list = e;
                    }
                    self.nodes[e as usize].prev_z = tail;
                    tail = e;
                }
                p = q;
            }
            self.nodes[tail as usize].next_z = NIL;
            in_size *= 2;
            if merges <= 1 {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Area covered by the triangles, and that every one turns the same way.
    fn covered(points: &[[f64; 2]], triangles: &[u32]) -> f64 {
        triangles
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| points[t[k] as usize]);
                ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.0
            })
            .sum()
    }

    fn square(x0: f64, y0: f64, side: f64) -> Vec<[f64; 2]> {
        vec![[x0, y0], [x0 + side, y0], [x0 + side, y0 + side], [x0, y0 + side]]
    }

    fn run(rings: &[Vec<[f64; 2]>]) -> (Vec<[f64; 2]>, Vec<u32>) {
        let mut points = Vec::new();
        let mut starts = Vec::new();
        for ring in rings {
            starts.push(points.len());
            points.extend_from_slice(ring);
        }
        let mut out = Vec::new();
        triangulate(&points, &starts, &mut out);
        assert!(out.iter().all(|&i| (i as usize) < points.len()));
        (points, out)
    }

    #[test]
    fn a_square_is_two_triangles_either_way_round() {
        for ring in [square(0.0, 0.0, 2.0), square(0.0, 0.0, 2.0).into_iter().rev().collect()] {
            let (points, triangles) = run(&[ring]);
            assert_eq!(triangles.len(), 6);
            assert!((covered(&points, &triangles) - 4.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_ring_with_a_non_finite_point_yields_nothing() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut ring = square(0.0, 0.0, 2.0);
            ring[2][1] = bad;
            let (_, triangles) = run(&[ring]);
            assert!(triangles.is_empty(), "{bad}");
        }
    }

    #[test]
    fn a_polygon_with_a_hole_leaves_the_hole_open() {
        // A 10 m square with a 4 m hole, closing points repeated as GeoJSON writes them.
        let mut outer = square(0.0, 0.0, 10.0);
        outer.push(outer[0]);
        let mut hole: Vec<[f64; 2]> = square(3.0, 3.0, 4.0).into_iter().rev().collect();
        hole.push(hole[0]);
        let (points, triangles) = run(&[outer, hole]);
        assert!((covered(&points, &triangles) - 84.0).abs() < 1e-9);
        // 8 vertices, one bridge (two more): 8 triangles.
        assert_eq!(triangles.len() / 3, 8);
    }

    #[test]
    fn several_holes_are_bridged_in_turn() {
        let outer = square(0.0, 0.0, 30.0);
        let holes: Vec<Vec<[f64; 2]>> = (0..3).map(|k| square(3.0 + 9.0 * k as f64, 10.0, 5.0)).collect();
        let mut rings = vec![outer];
        rings.extend(holes);
        let (points, triangles) = run(&rings);
        assert!((covered(&points, &triangles) - (900.0 - 75.0)).abs() < 1e-9);
        // At most n + 2h - 2 triangles; the holes' aligned edges make some bridge vertices collinear, and those go.
        assert!(triangles.len() / 3 <= 4 + 3 * 4 + 2 * 3 - 2, "{}", triangles.len() / 3);
    }

    #[test]
    fn a_large_ring_goes_through_the_z_order_index() {
        // A 200-gon (past the hashing threshold) with a square hole.
        let ring: Vec<[f64; 2]> = (0..200).map(|k| (k as f64 / 200.0 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| [c * 50.0, s * 50.0]).collect();
        let (points, triangles) = run(&[ring.clone(), square(-5.0, -5.0, 10.0)]);
        let polygon: f64 = (0..200).map(|k| (ring[k][0] * ring[(k + 1) % 200][1] - ring[(k + 1) % 200][0] * ring[k][1]) / 2.0).sum();
        assert!((covered(&points, &triangles) - (polygon - 100.0)).abs() < 1e-6);
    }

    #[test]
    fn a_pinched_ring_is_cut_at_its_pinch() {
        // Two squares touching at one corner, as one ring through the pinch point.
        let ring = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [4.0, 2.0], [4.0, 4.0], [2.0, 4.0], [2.0, 2.0], [0.0, 2.0]];
        let (points, triangles) = run(&[ring]);
        assert!((covered(&points, &triangles) - 8.0).abs() < 1e-9, "{triangles:?}");
    }

    #[test]
    fn a_hole_touching_the_outline_is_bridged_where_they_meet() {
        let (points, triangles) = run(&[square(0.0, 0.0, 10.0), vec![[0.0, 4.0], [3.0, 3.0], [3.0, 6.0]]]);
        assert!((covered(&points, &triangles) - (100.0 - 4.5)).abs() < 1e-9);
    }

    #[test]
    fn degenerate_rings_yield_nothing_and_never_panic() {
        let cases: Vec<Vec<Vec<[f64; 2]>>> = vec![
            vec![],
            vec![vec![]],
            vec![vec![[1.0, 1.0]]],
            vec![vec![[1.0, 1.0], [2.0, 2.0]]],
            vec![vec![[1.0, 1.0], [1.0, 1.0], [1.0, 1.0], [1.0, 1.0]]],
            // Collinear: no area at all.
            vec![vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0]]],
            // A degenerate hole in a real outline.
            vec![square(0.0, 0.0, 4.0), vec![[1.0, 1.0], [1.0, 1.0]]],
            vec![square(0.0, 0.0, 4.0), vec![[1.0, 1.0], [2.0, 2.0], [3.0, 3.0]]],
        ];
        for rings in cases {
            let (points, triangles) = run(&rings);
            let area = covered(&points, &triangles);
            assert!(area.is_finite());
            if rings.len() == 2 {
                assert!((area - 16.0).abs() < 1e-9, "{rings:?}: {area}");
            } else {
                assert_eq!(area, 0.0, "{rings:?}");
            }
        }
    }

    #[test]
    fn duplicates_and_collinear_runs_are_dropped() {
        let ring = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [2.0, 2.0], [0.0, 2.0], [0.0, 2.0]];
        let (points, triangles) = run(&[ring]);
        assert!((covered(&points, &triangles) - 4.0).abs() < 1e-9);
        assert_eq!(triangles.len() / 3, 2);
    }

    #[test]
    fn a_self_intersecting_bow_tie_terminates() {
        let (points, triangles) = run(&[vec![[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]]]);
        assert!(covered(&points, &triangles).is_finite());
    }
}

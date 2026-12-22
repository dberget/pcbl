// SPDX-License-Identifier: Apache-2.0
//! Solids of boxes and round holes on whole nanometres, as closed STL meshes.
//!
//! All boxes share one uneven grid, so neighbouring triangles always meet at their
//! corners. A hole lies in a square that no other shape may cut into.
use anyhow::{bail, ensure, Result};
use std::collections::HashMap;

pub type P3 = [i64; 3];
/// The lowest and the highest corner.
pub type Box3 = [P3; 2];
pub type Mesh = Vec<[P3; 3]>;

pub enum Op {
    Add(Box3, String),
    Cut(Box3),
    /// A hole along x, y or z, which are 0, 1 and 2. Its middle is on the next two
    /// axes, in the order x, y, z, x. Then its diameter, and from where to where.
    Bore(usize, [i64; 2], i64, [i64; 2]),
}
struct Bore {
    /// Along which axis, and the two across it.
    k: [usize; 3],
    at: [i64; 2],
    d: i64,
    z: [i64; 2],
    /// The columns of the grid that its square covers.
    x: [usize; 2],
    y: [usize; 2],
}
pub struct Solid {
    lines: [Vec<i64>; 3],
    /// 0 is empty, others are one more than the place in `names`.
    cells: Vec<usize>,
    names: Vec<String>,
    bores: Vec<Bore>,
}
/// The cosine of every 11.25 degrees, in billionths.
const COS: [i64; 9] = [
    1_000_000_000,
    980_785_280,
    923_879_533,
    831_469_612,
    707_106_781,
    555_570_233,
    382_683_432,
    195_090_322,
    0,
];
/// So that the flat sides of a hole touch the circle from outside.
const OUTSIDE: i64 = 1_004_838_572;
/// Solid material around a hole that belongs to its square.
const RIM: i64 = 800_000;

fn ring(at: [i64; 2], d: i64) -> Vec<[i64; 2]> {
    let r = |k: usize| {
        let v = i128::from(d) * i128::from(COS[k]) * i128::from(OUTSIDE);
        (v / 2_000_000_000_000_000_000) as i64
    };
    (0..32)
        .map(|i| {
            let (c, s) = (r(i % 8), r(8 - i % 8));
            let (x, y) = match i / 8 {
                0 => (c, s),
                1 => (-s, c),
                2 => (-c, -s),
                _ => (s, -c),
            };
            [at[0] + x, at[1] + y]
        })
        .collect()
}
/// Whether the direction to `a` comes before the one to `b`, counted from the x axis.
fn before(at: [i64; 2], a: [i64; 2], b: [i64; 2]) -> std::cmp::Ordering {
    let v = |p: [i64; 2]| (i128::from(p[0] - at[0]), i128::from(p[1] - at[1]));
    let half = |(x, y): (i128, i128)| y < 0 || y == 0 && x < 0;
    let (a, b) = (v(a), v(b));
    half(a).cmp(&half(b)).then(0.cmp(&(a.0 * b.1 - a.1 * b.0)))
}

impl Bore {
    /// From the axes of the hole to x, y and z.
    fn turn<T: Copy>(&self, [u, v]: [T; 2], w: T) -> [T; 3] {
        let mut p = [w; 3];
        (p[self.k[1]], p[self.k[2]]) = (u, v);
        p
    }
    fn room(&self) -> Box3 {
        let r = self.d / 2 + RIM;
        let [u, v] = self.at;
        [
            self.turn([u - r, v - r], self.z[0]),
            self.turn([u + r, v + r], self.z[1]),
        ]
    }
}
impl Solid {
    /// How many pieces it would fall into.
    pub fn pieces(&self) -> usize {
        let size = [0, 1, 2].map(|k| self.lines[k].len().saturating_sub(1));
        let mut seen: Vec<_> = self.cells.iter().map(|&c| c == 0).collect();
        let mut count = 0;
        for start in 0..seen.len() {
            if seen[start] {
                continue;
            }
            count += 1;
            seen[start] = true;
            let mut next = vec![start];
            while let Some(i) = next.pop() {
                let mut step = 1;
                for n in size {
                    let at = i / step % n;
                    for (go, j) in [(at > 0, i.wrapping_sub(step)), (at + 1 < n, i + step)] {
                        if go && !seen[j] {
                            seen[j] = true;
                            next.push(j)
                        }
                    }
                    step *= n
                }
            }
        }
        count
    }
    pub fn new(ops: Vec<Op>) -> Result<Self> {
        let mut lines: [Vec<i64>; 3] = Default::default();
        let square = |at: [i64; 2], d: i64, k: usize| {
            let r = d / 2 + RIM;
            [at[k] - r, at[k] + r]
        };
        for op in &ops {
            match op {
                Op::Add(b, _) | Op::Cut(b) => {
                    for k in 0..3 {
                        lines[k].extend([b[0][k], b[1][k]])
                    }
                }
                Op::Bore(k, at, d, z) => {
                    lines[(k + 1) % 3].extend(square(*at, *d, 0));
                    lines[(k + 2) % 3].extend(square(*at, *d, 1));
                    lines[*k].extend(z)
                }
            }
        }
        for l in &mut lines {
            l.sort_unstable();
            l.dedup()
        }
        let size = |k: usize| lines[k].len().saturating_sub(1);
        let mut s = Self {
            cells: vec![0; size(0) * size(1) * size(2)],
            lines,
            names: vec![],
            bores: vec![],
        };
        for op in ops {
            match op {
                Op::Add(b, name) => {
                    let known = s.names.iter().position(|n| *n == name);
                    let k = known.unwrap_or_else(|| {
                        s.names.push(name);
                        s.names.len() - 1
                    });
                    s.fill(b, k + 1)
                }
                Op::Cut(b) => s.fill(b, 0),
                Op::Bore(k, at, d, z) => {
                    let k = [k, (k + 1) % 3, (k + 2) % 3];
                    let x = square(at, d, 0).map(|v| s.index(k[1], v));
                    let y = square(at, d, 1).map(|v| s.index(k[2], v));
                    s.bores.push(Bore { k, at, d, z, x, y })
                }
            }
        }
        for b in &s.bores {
            for z in s.index(b.k[0], b.z[0])..s.index(b.k[0], b.z[1]) {
                ensure!(
                    s.layer(b, z as isize) == Some(true),
                    "something cuts into the material around a screw hole"
                )
            }
        }
        for (i, a) in s.bores.iter().enumerate() {
            for b in &s.bores[..i] {
                let (p, q) = (a.room(), b.room());
                ensure!(
                    (0..3).any(|k| p[1][k] <= q[0][k] || q[1][k] <= p[0][k]),
                    "two screw holes are too close to each other"
                )
            }
        }
        Ok(s)
    }
    /// Whether there is a hole around this axis, at least this wide and long.
    pub fn open(&self, k: usize, at: [i64; 2], d: i64, z: [i64; 2]) -> bool {
        self.bores
            .iter()
            .any(|b| b.k[0] == k && b.at == at && b.d >= d && b.z[0] <= z[0] && z[1] <= b.z[1])
    }
    fn index(&self, k: usize, v: i64) -> usize {
        self.lines[k].partition_point(|&l| l < v)
    }
    fn n(&self, k: usize) -> usize {
        self.lines[k].len() - 1
    }
    fn cell(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n(1) + y) * self.n(0) + x
    }
    fn fill(&mut self, b: Box3, v: usize) {
        for z in self.index(2, b[0][2])..self.index(2, b[1][2]) {
            for y in self.index(1, b[0][1])..self.index(1, b[1][1]) {
                for x in self.index(0, b[0][0])..self.index(0, b[1][0]) {
                    let c = self.cell(x, y, z);
                    self.cells[c] = v
                }
            }
        }
    }
    fn full(&self, x: isize, y: isize, z: isize) -> bool {
        let p = [x, y, z];
        (0..3).all(|k| p[k] >= 0 && (p[k] as usize) < self.n(k))
            && self.cells[self.cell(x as usize, y as usize, z as usize)] > 0
    }
    /// Whether the square of a hole is full or empty in this layer, or `None` for some of both.
    fn layer(&self, b: &Bore, z: isize) -> Option<bool> {
        let mut all = (b.y[0]..b.y[1])
            .flat_map(|y| (b.x[0]..b.x[1]).map(move |x| (x, y)))
            .map(|(x, y)| {
                let [x, y, z] = b.turn([x as isize, y as isize], z);
                self.full(x, y, z)
            });
        let first = all.next()?;
        all.all(|v| v == first).then_some(first)
    }
    fn bored(&self, b: &Bore, z: isize) -> bool {
        let k = b.k[0];
        z >= 0
            && (z as usize) < self.n(k)
            && self.lines[k][z as usize] >= b.z[0]
            && self.lines[k][z as usize] < b.z[1]
    }
    /// The name of something solid inside of a box. Touching it does not count.
    pub fn hits(&self, b: Box3) -> Option<&str> {
        let range = |k: usize| {
            let l = &self.lines[k];
            let from = l.partition_point(|&v| v <= b[0][k]).saturating_sub(1);
            from..l.partition_point(|&v| v < b[1][k]).min(self.n(k))
        };
        for z in range(2) {
            for y in range(1) {
                for x in range(0) {
                    let v = self.cells[self.cell(x, y, z)];
                    if v > 0 {
                        return Some(&self.names[v - 1]);
                    }
                }
            }
        }
        None
    }
    /// Cubic nanometres of what has this name.
    pub fn volume(&self, name: &str) -> i128 {
        let mut sum = 0;
        for z in 0..self.n(2) {
            for y in 0..self.n(1) {
                for x in 0..self.n(0) {
                    let v = self.cells[self.cell(x, y, z)];
                    if v > 0 && self.names[v - 1] == name {
                        let d = |k: usize, i: usize| {
                            i128::from(self.lines[k][i + 1] - self.lines[k][i])
                        };
                        sum += d(0, x) * d(1, y) * d(2, z)
                    }
                }
            }
        }
        sum
    }
    /// Triangles around the whole of it, counterclockwise from outside.
    pub fn mesh(&self) -> Result<Mesh> {
        let mut out: Mesh = vec![];
        let near = |k: usize, at: [usize; 3], z: isize| {
            // The faces at both ends of a hole are made with the hole.
            self.bores.iter().any(|b| {
                b.k[0] == k
                    && (b.x[0]..b.x[1]).contains(&at[b.k[1]])
                    && (b.y[0]..b.y[1]).contains(&at[b.k[2]])
                    && (self.bored(b, z - 1) || self.bored(b, z))
            })
        };
        for z in 0..self.n(2) {
            for y in 0..self.n(1) {
                for x in 0..self.n(0) {
                    let at = [x, y, z];
                    let i = at.map(|v| v as isize);
                    if !self.full(i[0], i[1], i[2]) {
                        continue;
                    }
                    for k in 0..3 {
                        for up in [false, true] {
                            let mut o = i;
                            o[k] += if up { 1 } else { -1 };
                            if self.full(o[0], o[1], o[2]) || near(k, at, i[k] + isize::from(up)) {
                                continue;
                            }
                            let (u, v) = ((k + 1) % 3, (k + 2) % 3);
                            let corner = |du: usize, dv: usize| {
                                let mut p = [0; 3];
                                p[k] = self.lines[k][at[k] + usize::from(up)];
                                p[u] = self.lines[u][at[u] + du];
                                p[v] = self.lines[v][at[v] + dv];
                                p
                            };
                            quad(
                                &mut out,
                                [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)],
                                up,
                            )
                        }
                    }
                }
            }
        }
        for b in &self.bores {
            let [k, ku, kv] = b.k;
            let inner = ring(b.at, b.d);
            let mut outer = vec![];
            for &x in &self.lines[ku][b.x[0]..=b.x[1]] {
                outer.push([x, self.lines[kv][b.y[0]]]);
                outer.push([x, self.lines[kv][b.y[1]]])
            }
            for &y in &self.lines[kv][b.y[0]..=b.y[1]] {
                outer.push([self.lines[ku][b.x[0]], y]);
                outer.push([self.lines[ku][b.x[1]], y])
            }
            outer.sort_by(|p, q| before(b.at, *p, *q));
            outer.dedup();
            let (n, m) = (outer.len(), inner.len());
            for z in 0..=self.n(k) as isize {
                let (low, high) = (self.bored(b, z - 1), self.bored(b, z));
                if z < self.n(k) as isize && high {
                    let (a, c) = (self.lines[k][z as usize], self.lines[k][z as usize + 1]);
                    for i in 0..m {
                        let (p, q) = (inner[i], inner[(i + 1) % m]);
                        let v = |p: [i64; 2], z| b.turn(p, z);
                        quad(&mut out, [v(p, a), v(p, c), v(q, c), v(q, a)], true)
                    }
                }
                if low == high {
                    continue;
                }
                let h = self.lines[k][z as usize];
                let v = |p: [i64; 2]| b.turn(p, h);
                let mut face = |t: [P3; 3], up: bool| out.push(turned(t, up));
                match self.layer(b, if low { z } else { z - 1 }) {
                    // The end of a blind hole.
                    Some(true) => {
                        for i in 1..m - 1 {
                            face([v(inner[0]), v(inner[i]), v(inner[i + 1])], high)
                        }
                    }
                    Some(false) => {
                        let (mut i, mut j) = (0, 0);
                        while i < n || j < m {
                            let step = j == m
                                || i < n
                                    && match (i + 1 == n, j + 1 == m) {
                                        (_, true) if i + 1 < n => true,
                                        (true, true) => true,
                                        (true, false) => false,
                                        _ => before(b.at, outer[i + 1], inner[j + 1]).is_le(),
                                    };
                            let (o, r) = (outer[i % n], inner[j % m]);
                            if step {
                                face([v(o), v(outer[(i + 1) % n]), v(r)], low);
                                i += 1
                            } else {
                                face([v(o), v(inner[(j + 1) % m]), v(r)], low);
                                j += 1
                            }
                        }
                    }
                    None => bail!("something cuts into the material around a screw hole"),
                }
            }
        }
        self.check(&out)?;
        Ok(out)
    }
    /// Every edge has to be used as often in one direction as in the other, and the
    /// volume has to be that of the boxes without the holes.
    fn check(&self, mesh: &Mesh) -> Result<()> {
        let mut edges: HashMap<(P3, P3), i32> = HashMap::new();
        let mut six = 0i128;
        for t in mesh {
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                let (key, n) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                *edges.entry(key).or_default() += n
            }
            let [a, b, c] = t.map(|p| p.map(i128::from));
            six += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0])
        }
        ensure!(edges.values().all(|&n| n == 0), "the mesh is not closed");
        let mut want: i128 = self.names.iter().map(|n| self.volume(n)).sum::<i128>() * 6;
        for b in &self.bores {
            let r = ring(b.at, b.d);
            let twice: i128 = (0..r.len())
                .map(|i| {
                    let p = |k: usize, j: usize| i128::from(r[k % r.len()][j] - b.at[j]);
                    p(i, 0) * p(i + 1, 1) - p(i, 1) * p(i + 1, 0)
                })
                .sum();
            want -= 3 * twice * i128::from(b.z[1] - b.z[0])
        }
        ensure!(six == want, "the mesh has the wrong volume");
        Ok(())
    }
}
fn turned(t: [P3; 3], up: bool) -> [P3; 3] {
    if up {
        t
    } else {
        [t[0], t[2], t[1]]
    }
}
fn quad(out: &mut Mesh, [a, b, c, d]: [P3; 4], up: bool) {
    out.push(turned([a, b, c], up));
    out.push(turned([a, c, d], up))
}
/// The mesh as a binary STL file in millimetres.
pub fn stl(mesh: &Mesh) -> Vec<u8> {
    let mut out = vec![0u8; 80];
    out[..13].copy_from_slice(b"Made by pcbl.");
    out.extend((mesh.len() as u32).to_le_bytes());
    for t in mesh {
        // Programs work out the normal from the corners.
        out.extend([0; 12]);
        for v in t.iter().flatten() {
            out.extend(((*v as f64 / 1e6) as f32).to_le_bytes())
        }
        out.extend([0; 2])
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn block(a: P3, b: P3) -> Op {
        Op::Add([a, b], "block".into())
    }
    #[test]
    fn holes_go_any_way() {
        const M: i64 = 1_000_000;
        let ops = |far| {
            vec![
                block([0, 0, 0], [20 * M, 30 * M, 40 * M]),
                Op::Bore(0, [5 * M, 6 * M], 3 * M, [0, 20 * M]),
                Op::Bore(1, [30 * M, 10 * M], 3 * M, [0, 9 * M]),
                Op::Bore(2, [10 * M, far], 3 * M, [20 * M, 40 * M]),
            ]
        };
        // The mesh checks itself.
        let s = Solid::new(ops(20 * M)).unwrap();
        assert!(!s.mesh().unwrap().is_empty() && s.open(1, [30 * M, 10 * M], 3 * M, [0, 9 * M]));
        assert!(Solid::new(ops(5 * M)).is_err())
    }
    #[test]
    fn meshes_are_closed() {
        const M: i64 = 1_000_000;
        // Blind from above and from below, all the way through, and with lines of
        // the grid through the square of the hole.
        for z in [[0, 10 * M], [0, 4 * M], [3 * M, 10 * M], [3 * M, 7 * M]] {
            for extra in [false, true] {
                let mut ops = vec![block([0, 0, 0], [20 * M, 20 * M, 10 * M])];
                if extra {
                    ops.push(Op::Cut([[9 * M, 0, 0], [11 * M, 3 * M, 5 * M]]));
                    ops.push(block([0, 10 * M, 10 * M], [M, 11 * M, 12 * M]))
                }
                ops.push(Op::Bore(2, [10 * M + 1, 10 * M - 7], 2_500_000, z));
                let s = Solid::new(ops).unwrap();
                let mesh = s.mesh().unwrap();
                assert_eq!(stl(&mesh).len(), 84 + 50 * mesh.len());
                // It notices a missing triangle.
                assert!(s.check(&mesh[1..].to_vec()).is_err())
            }
        }
    }
    #[test]
    fn holes_need_material() {
        let ops = vec![
            block([0, 0, 0], [10_000_000; 3]),
            Op::Cut([[5_000_000, 0, 0], [10_000_000; 3]]),
            Op::Bore(2, [5_000_000, 5_000_000], 2_000_000, [0, 10_000_000]),
        ];
        assert!(Solid::new(ops).is_err())
    }
    #[test]
    fn touching_is_not_hitting() {
        let s = Solid::new(vec![block([0; 3], [10; 3])]).unwrap();
        assert_eq!(s.hits([[10, 0, 0], [20, 10, 10]]), None);
        assert_eq!(s.hits([[9, 0, 0], [20, 10, 10]]), Some("block"));
        assert_eq!(s.hits([[2, 2, 2], [3, 3, 3]]), Some("block"));
        assert_eq!(s.hits([[-5, 0, 0], [0, 10, 10]]), None)
    }
}

//! Who stands above whom in a node graph: one search for the skeletons of
//! glTF (`skin.skeleton`), USD (a skeleton's anchor) and Collada
//! (`<skeleton>`), and for the joint whose motion `inspect` measures.
//!
//! A skin may list 65,535 joints and a graph be 100,000 nodes deep, and a
//! file may hold a skin for every node, so nothing here walks a path per joint
//! or per skin.

/// Each node's depth, its 2^k-th ancestors (binary lifting) and its place in
/// a pre-order walk, of a graph given as each node's parent
/// (`Scene::parents`).
///
/// The graph is a forest: every index in range and no cycle, as
/// `Scene::validate` proves. It may have grown since by nodes appended, up to
/// 3 × `MAX_NODES` of them, no deeper than `MAX_NODES`. Entries are u32, since
/// every index still fits one: 17 levels at the extreme, about 20 MB.
pub(super) struct Ancestry {
    depth: Vec<u32>,
    // `up[k][n]`: n's ancestor 2^k levels up, or its root when that is nearer.
    up: Vec<Vec<u32>>,
    // A node's subtree is the `size[n]` places from `place[n]` on.
    place: Vec<u32>,
    size: Vec<u32>,
}

impl Ancestry {
    pub fn new(parents: &[Option<usize>]) -> Ancestry {
        // Depths from the parent table itself: climb from each node to one
        // whose depth is known, or to a root, then set them on the way down.
        let mut depth = vec![u32::MAX; parents.len()];
        let mut climb = Vec::new();
        for start in 0..parents.len() {
            let mut n = start;
            while depth[n] == u32::MAX {
                climb.push(n);
                match parents[n] {
                    Some(p) => n = p,
                    None => break,
                }
            }
            while let Some(n) = climb.pop() {
                depth[n] = parents[n].map_or(0, |p| depth[p] + 1);
            }
        }
        // ⌈log2(max depth + 1)⌉ levels reach any ancestor, and `common` needs
        // level 0 even when every node is a root. A root is its own parent.
        let max = depth.iter().copied().max().unwrap_or(0);
        let levels = (u32::BITS - max.leading_zeros()).max(1) as usize;
        let mut up: Vec<Vec<u32>> = vec![parents.iter().enumerate().map(|(n, p)| p.unwrap_or(n) as u32).collect()];
        for k in 1..levels {
            let below = &up[k - 1];
            let next = below.iter().map(|&a| below[a as usize]).collect();
            up.push(next);
        }
        // Places: deepest first, each node's size into its parent's; then
        // shallowest first, each child after its earlier siblings' subtrees.
        let mut by_depth: Vec<usize> = (0..parents.len()).collect();
        by_depth.sort_by_key(|&n| depth[n]);
        let mut size = vec![1u32; parents.len()];
        for &n in by_depth.iter().rev() {
            if let Some(p) = parents[n] {
                size[p] += size[n];
            }
        }
        let mut place = vec![0u32; parents.len()];
        let mut free = vec![0u32; parents.len()];
        let mut free_root = 0;
        for &n in &by_depth {
            let next = parents[n].map_or(&mut free_root, |p| &mut free[p]);
            place[n] = *next;
            *next += size[n];
            free[n] = place[n] + 1;
        }
        Ancestry { depth, up, place, size }
    }

    /// How far below its root `n` is; 0 for a root.
    pub fn depth(&self, n: usize) -> u32 {
        self.depth[n]
    }

    /// The places in the walk of `n` and everything under it, `n` first.
    pub fn places(&self, n: usize) -> std::ops::Range<u32> {
        self.place[n]..self.place[n] + self.size[n]
    }

    /// Whether `a` is `b`, or above it.
    pub fn contains(&self, a: usize, b: usize) -> bool {
        self.place[a] <= self.place[b] && self.place[b] - self.place[a] < self.size[a]
    }

    /// The nodes of `nodes` that none of the others is above, in the order
    /// given, each once: a skeleton's roots.
    pub fn outermost(&self, nodes: &[usize]) -> Vec<usize> {
        // By place, a node comes after whatever is above it, and before what
        // is in no subtree of it: one sweep keeps the last one outermost.
        let mut sorted: Vec<(u32, usize)> = nodes.iter().enumerate().map(|(at, &n)| (self.place[n], at)).collect();
        sorted.sort_unstable();
        let mut last: Option<usize> = None;
        let mut kept: Vec<usize> = Vec::new();
        for (_, at) in sorted {
            if last.is_none_or(|l| !self.contains(l, nodes[at])) {
                last = Some(nodes[at]);
                kept.push(at);
            }
        }
        kept.sort_unstable();
        kept.into_iter().map(|at| nodes[at]).collect()
    }

    // n's ancestor `by` levels up; `by` is at most n's depth.
    fn lift(&self, mut n: usize, mut by: u32) -> usize {
        let mut k = 0;
        while by > 0 {
            if by & 1 == 1 {
                n = self.up[k][n] as usize;
            }
            by >>= 1;
            k += 1;
        }
        n
    }

    // The deepest node that is a or above it and b or above it; `None` when
    // they sit in different trees.
    fn common(&self, a: usize, b: usize) -> Option<usize> {
        let (da, db) = (self.depth[a], self.depth[b]);
        let (mut a, mut b) = if da > db { (self.lift(a, da - db), b) } else { (a, self.lift(b, db - da)) };
        if a == b {
            return Some(a);
        }
        // Climb both while they stay apart: they end just below their common
        // root, or at the roots of two trees.
        for level in self.up.iter().rev() {
            let (x, y) = (level[a] as usize, level[b] as usize);
            if x != y {
                (a, b) = (x, y);
            }
        }
        let (x, y) = (self.up[0][a], self.up[0][b]);
        (x == y).then_some(x as usize)
    }

    /// The deepest node at or above every one of `joints`: `None` for none,
    /// and when they sit in different trees.
    pub fn closest_common_root(&self, joints: &[usize]) -> Option<usize> {
        let (&first, rest) = joints.split_first()?;
        rest.iter().try_fold(first, |root, &j| self.common(root, j))
    }

    // The `skeleton` a skin is written with: the one its scene holds when that
    // is the closest common root or above it (so above every joint), and the
    // closest common root otherwise.
    pub fn skeleton(&self, held: Option<usize>, joints: &[usize]) -> Option<usize> {
        let root = self.closest_common_root(joints)?;
        let above = |k: usize| self.depth[k] <= self.depth[root] && self.lift(root, self.depth[root] - self.depth[k]) == k;
        Some(held.filter(|&k| above(k)).unwrap_or(root))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The binary-lifting table on a plain parent table, against answers
    /// worked by hand:
    ///
    /// ```text
    /// 0 (no joint)    5
    /// ├─ 1            └─ 6
    /// │  └─ 3
    /// │     └─ 4
    /// └─ 2
    /// ```
    #[test]
    fn closest_common_roots_on_a_small_parent_table() {
        let parents: Vec<Option<usize>> = vec![None, Some(0), Some(0), Some(1), Some(3), None, Some(5)];
        let t = Ancestry::new(&parents);
        let ccr = |joints: &[usize]| t.closest_common_root(joints);
        // Listed deepest first.
        assert_eq!(ccr(&[4, 3, 1]), Some(1));
        assert_eq!(ccr(&[4, 2]), Some(0));
        // Duplicates.
        assert_eq!(ccr(&[3, 3]), Some(3));
        assert_eq!(ccr(&[4, 2, 4, 2]), Some(0));
        // No joints, and one.
        assert_eq!(ccr(&[]), None);
        assert_eq!(ccr(&[4]), Some(4));
        assert_eq!(ccr(&[6]), Some(6));
        // Two separate trees, wherever the list crosses.
        assert_eq!(ccr(&[4, 6]), None);
        assert_eq!(ccr(&[6, 1, 2]), None);
        assert_eq!(ccr(&[1, 2, 6]), None);
        // A common root no list names: node 0, which is no joint.
        assert_eq!(ccr(&[3, 2]), Some(0));
        // A held skeleton stays at or above the closest common root, and is
        // replaced anywhere else.
        assert_eq!(t.skeleton(Some(3), &[4, 3]), Some(3), "the root itself");
        assert_eq!(t.skeleton(Some(1), &[4, 3]), Some(1), "its parent");
        assert_eq!(t.skeleton(Some(0), &[4, 3]), Some(0), "its grandparent");
        assert_eq!(t.skeleton(Some(4), &[4, 3]), Some(3), "a child");
        assert_eq!(t.skeleton(Some(2), &[4, 3]), Some(3), "a sibling branch");
        assert_eq!(t.skeleton(Some(6), &[4, 3]), Some(3), "another tree");
        assert_eq!(t.skeleton(None, &[4, 3]), Some(3), "none held");
        assert_eq!(t.skeleton(Some(0), &[4, 6]), None, "joints in two trees");
    }

    /// The same at the node cap: a chain of `MAX_NODES` nodes, where a set's
    /// closest common root is its shallowest node, and the same nodes as two
    /// chains forking at node 0, where a pair across the fork meets at 0.
    /// Answers only, no timing.
    #[test]
    fn closest_common_roots_on_a_chain_at_the_node_cap() {
        let n = super::super::scene::MAX_NODES;
        let half = n / 2;
        let chain: Vec<Option<usize>> = (0..n).map(|i| i.checked_sub(1)).collect();
        let fork: Vec<Option<usize>> = (0..n).map(|i| if i == half { Some(0) } else { i.checked_sub(1) }).collect();
        let (c, f) = (Ancestry::new(&chain), Ancestry::new(&fork));
        // Which chain of the fork a node is on: 0 for the fork itself.
        let side = |i: usize| {
            if i == 0 {
                0
            } else if i < half {
                1
            } else {
                2
            }
        };
        let across = |i: usize, j: usize| if side(i) == side(j) && side(i) != 0 { i.min(j) } else { 0 };
        for i in (0..n).step_by(97) {
            assert_eq!(c.closest_common_root(&[i]), Some(i));
            assert_eq!(f.closest_common_root(&[i]), Some(i));
            for j in [0, 1, half - 1, half, half + 1, n - 1, (i * 31 + 7) % n] {
                assert_eq!(c.closest_common_root(&[i, j]), Some(i.min(j)), "chain {i} {j}");
                assert_eq!(c.closest_common_root(&[j, i]), Some(i.min(j)), "chain {j} {i}");
                assert_eq!(f.closest_common_root(&[i, j]), Some(across(i, j)), "fork {i} {j}");
                assert_eq!(f.closest_common_root(&[j, i]), Some(across(i, j)), "fork {j} {i}");
            }
        }
        // Every node at once, listed root first and deepest first.
        let all: Vec<usize> = (0..n).collect();
        let deepest_first: Vec<usize> = (0..n).rev().collect();
        assert_eq!(c.closest_common_root(&all), Some(0));
        assert_eq!(c.closest_common_root(&deepest_first), Some(0));
        let second: Vec<usize> = (half..n).rev().collect();
        assert_eq!(f.closest_common_root(&second), Some(half));
        assert_eq!(f.closest_common_root(&deepest_first), Some(0));
    }

    /// The roots of a list of joints, on the table above.
    #[test]
    fn the_outermost_joints_have_none_of_the_others_above_them() {
        let parents: Vec<Option<usize>> = vec![None, Some(0), Some(0), Some(1), Some(3), None, Some(5)];
        let t = Ancestry::new(&parents);
        assert_eq!(t.outermost(&[4, 3, 1]), [1]);
        assert_eq!(t.outermost(&[4, 2, 6]), [4, 2, 6], "in the order given");
        assert_eq!(t.outermost(&[6, 0, 4, 5, 2]), [0, 5]);
        assert_eq!(t.outermost(&[3, 3]), [3], "listed twice, one root");
        assert_eq!(t.outermost(&[]), [0usize; 0]);
        assert!(t.contains(1, 4) && t.contains(4, 4) && !t.contains(4, 1) && !t.contains(1, 2) && !t.contains(0, 6));
        assert_eq!((t.depth(0), t.depth(4), t.depth(6)), (0, 3, 1));
    }
}

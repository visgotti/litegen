//! One vertex for each distinct corner.
//!
//! A file with an index for each attribute (OBJ, FBX, Collada, USD, 3MF) says
//! a corner as several numbers, and a scene's vertex is one combination of
//! them. Every such reader numbers its vertices here, so the scene's vertex
//! ceiling is met as they are made, not once millions too many exist.

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;

use super::budget::{Budget, Cost};
use super::MeshError;

/// The vertices of one primitive, by the corner `K` each stands for, numbered
/// in the order they are first met.
pub(super) struct Corners<K> {
    ids: HashMap<K, u32>,
}

impl<K> Default for Corners<K> {
    fn default() -> Self {
        Corners { ids: HashMap::new() }
    }
}

impl<K: Eq + Hash> Corners<K> {
    /// `corner`'s vertex, and whether this is the first time it is met: then
    /// the caller has its values to add. `at` names the place, for a refusal.
    pub fn vertex(&mut self, corner: K, budget: &Budget, at: impl fmt::Display) -> Result<(u32, bool), MeshError> {
        if let Some(&id) = self.ids.get(&corner) {
            return Ok((id, false));
        }
        budget.charge(Cost::Vertices, 1, at)?;
        // Within u32: a budget holds `scene::MAX_SCENE_VERTICES`.
        let id = self.ids.len() as u32;
        self.ids.insert(corner, id);
        Ok((id, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vertex past the cap is refused before it is made.
    #[test]
    fn a_corner_met_again_is_the_same_vertex_and_costs_nothing() {
        let budget = Budget::default().capped(Cost::Vertices, 2);
        let mut c = Corners::default();
        assert_eq!(c.vertex((0, 5), &budget, "a").unwrap(), (0, true));
        assert_eq!(c.vertex((0, 6), &budget, "a").unwrap(), (1, true));
        assert_eq!(c.vertex((0, 5), &budget, "a").unwrap(), (0, false));
        assert!(c.vertex((1, 5), &budget, "mesh 0").is_err_and(|e| e.to_string().contains("mesh 0")));
        assert_eq!(budget.spent(Cost::Vertices), 2);
    }
}

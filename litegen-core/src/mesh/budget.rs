//! What reading, checking or writing one model may cost.
//!
//! A file's length says little about what it asks for. A few bytes can name a
//! table of millions of entries, draw one skin from every node, or play one
//! curve through ten thousand channels: each number is within its own limit,
//! and only their product is not. So whatever here grows with a NUMBER in the
//! file, rather than with the file, is paid for before it is built or run, in
//! one place: [`Budget::charge`]. New code that loops over a product of two
//! counts, or sizes something from one, charges it here too.
//!
//! `read_scene_with` opens one budget and hands it to the reader. What starts
//! from a scene (a writer, a pass over the textures, `inspect`) opens its own,
//! with the caps of the largest input. A fast algorithm is still the first
//! answer to a slow one; this is the backstop.
//!
//! # The caps
//!
//! Each is absolute, and set from what an honest file needs, with room:
//!
//! | [`Cost`] | cap | chosen from |
//! |---|---|---|
//! | `Vertices`, `Indices`, `Keys`, `MorphValues`, `SkinEntries` | 4M, 12M, 20M, 48M, 1M | the scene's own ceilings (`scene.rs`), whoever builds it: a reader, or a writer that copies a mesh for each node |
//! | `Values` | 48M | numbers and strings decoded from the file: more than 128 MB of them holds |
//! | `Expanded` | 1 GiB | bytes unpacked from fewer, a texture made a PNG among them, and what a writer says again of a path, a name or a skeleton's blend shapes: `MAX_EXPANDED_BYTES` |
//! | `Images` | 128 MiB | encoded images copied out of the file: they came in it, so `MAX_INPUT_BYTES` |
//! | `Properties` | 12M | a colour or texture coordinate for every corner a scene may have |
//! | `Primitives`, `Parts` | 100,000 each | primitives a file's materials split it into, and parts placed by reference: as many as a scene has nodes |
//! | `Elements` | 64M | XML elements streamed: twice what litegen's largest 3MF has (4M vertices, 4M triangles, 24M colours and coordinates) |
//! | `Pixels` | 2^31 | texture pixels decoded: 32 images of the largest size one may have, or 512 of 2048 x 2048 |
//! | `Evaluations` | 200M | curves or nodes evaluated at a time, and what costs as much (an item of a list placed, a fiftieth of a composition arc): a 300-joint rig, 9 curves a joint, sampled at 30 Hz for 40 minutes |
//! | `Visits` | 2^30 | numbers, names and bytes of a path looked at again for each prim, layout or instance that shares them, and the elements or records looked through for one: three for every value a scene at its ceilings holds, and a second or two of reading |
//! | `Memory` | 512 MiB and 32 bytes a byte of input, at most 2 GiB | what is built around the data: a JSON, XML or USD tree, tables, records. The densest honest glTF, all objects of one or two short keys, parses to about 30 bytes a byte; the most, 2 GiB, is about what one conversion was measured to take at the input cap ([`super::MAX_INPUT_BYTES`]) |
//!
//! A test lowers one with [`Budget::capped`], so what a cap refuses is shown
//! with a small file.
//!
//! # Memory
//!
//! The caps are made for a machine with memory to spare: a file at all of them
//! takes several gigabytes. A caller with less says how much a read may take
//! ([`Budget::within`]), and then every charge counts there too, by the bytes
//! that one of each takes at the most ([`Cost::bytes`]), as measured for all
//! the readers on files with thousands of one thing (`examples/mesh_peak.rs`).
//! What is built and grows with the file alone is kept by [`Budget::keep`].
//! `tests/payload_memory.rs` holds the readers to it.

use std::cell::{Cell, OnceCell};
use std::fmt;

use super::{MeshError, MeshFormat};

/// What a node of the scene takes, with what its reader finds it by, in bytes
/// ([`Budget::keep`]).
pub const NODE: usize = 800;

/// Numbers and strings one read may decode ([`Cost::Values`]).
pub const MAX_VALUES: usize = 48_000_000;

/// What is counted. The module docs say how each cap was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cost {
    Vertices,
    Indices,
    /// Key times, summed over the channels that hold them.
    Keys,
    /// Morph-target floats, and the weights keyed for them.
    MorphValues,
    /// A joint, each time a skin lists it.
    SkinEntries,
    Values,
    Expanded,
    Images,
    Properties,
    /// What one file's materials and layouts split it into.
    Primitives,
    /// Placed by reference.
    Parts,
    Elements,
    Pixels,
    Evaluations,
    /// Of what is there already, for one more thing that shares it.
    Visits,
    /// Bytes, as estimated where the thing is built.
    Memory,
}

impl Cost {
    const ALL: [Cost; 16] = [
        Cost::Vertices,
        Cost::Indices,
        Cost::Keys,
        Cost::MorphValues,
        Cost::SkinEntries,
        Cost::Values,
        Cost::Expanded,
        Cost::Images,
        Cost::Properties,
        Cost::Primitives,
        Cost::Parts,
        Cost::Elements,
        Cost::Pixels,
        Cost::Evaluations,
        Cost::Visits,
        Cost::Memory,
    ];

    /// How much of it one budget holds, for an input of `len` bytes.
    fn cap(self, len: usize) -> usize {
        use super::scene;
        match self {
            Cost::Vertices => scene::MAX_SCENE_VERTICES,
            Cost::Indices => scene::MAX_SCENE_INDICES,
            Cost::Keys => scene::MAX_ANIMATION_KEYS,
            Cost::MorphValues => scene::MAX_MORPH_VALUES,
            Cost::SkinEntries => scene::MAX_SKIN_ENTRIES,
            Cost::Values => MAX_VALUES,
            Cost::Expanded => super::MAX_EXPANDED_BYTES,
            Cost::Images => super::MAX_INPUT_BYTES,
            Cost::Properties => scene::MAX_SCENE_INDICES,
            Cost::Primitives | Cost::Parts => scene::MAX_NODES,
            Cost::Elements => 64_000_000,
            Cost::Pixels => 1 << 31,
            Cost::Evaluations => 200_000_000,
            Cost::Visits => 1 << 30,
            Cost::Memory => (512usize << 20).saturating_add(len.saturating_mul(32)).min(2 << 30),
        }
    }

    /// The bytes of memory that one of it takes at the most: what is built of
    /// it, and what is made on the way. Of what is only looked at, or decoded
    /// and let go again, none. The primitives of a glTF index their vertices as
    /// a scene does, so its reader makes no table to find a corner's like; an
    /// FBX has its numbers for each corner, and in twice the width.
    fn bytes(self, from: MeshFormat) -> usize {
        let gltf = matches!(from, MeshFormat::Glb | MeshFormat::Gltf);
        match self {
            Cost::Vertices if gltf => 16,
            Cost::Vertices if from == MeshFormat::Fbx => 300,
            Cost::Indices | Cost::Values if gltf => 8,
            // A position, a normal, a texture coordinate and a colour.
            Cost::Vertices => 48,
            // An index, and a corner's place in the table that finds its like.
            Cost::Indices => 64,
            Cost::Keys | Cost::MorphValues => 8,
            // A joint's number and its inverse bind matrix.
            Cost::SkinEntries => 160,
            // A number as text is read into sixteen bytes, and then four.
            Cost::Values | Cost::Properties => 16,
            Cost::Expanded | Cost::Images | Cost::Memory => 1,
            Cost::Primitives => 1_000,
            Cost::Parts => 1_500,
            Cost::Elements | Cost::Pixels | Cost::Evaluations | Cost::Visits => 0,
        }
    }

    /// What a cap of it counts, as a refusal says it.
    fn unit(self) -> &'static str {
        match self {
            Cost::Vertices => "vertices",
            Cost::Indices => "indices",
            Cost::Keys => "animation keys",
            Cost::MorphValues => "morph target values",
            Cost::SkinEntries => "skin joints",
            Cost::Values => "decoded values",
            Cost::Expanded => "bytes of unpacked data",
            Cost::Images => "bytes of images",
            Cost::Properties => "property entries",
            Cost::Primitives => "primitives",
            Cost::Parts => "parts",
            Cost::Elements => "elements",
            Cost::Pixels => "texture pixels",
            Cost::Evaluations => "evaluations",
            Cost::Visits => "values looked at again",
            Cost::Memory => "bytes of memory",
        }
    }
}

/// What one read or one write has spent of each [`Cost`], and may still.
///
/// Shared by reference: the counters are cells, so a reader with several
/// borrows of itself out can charge through any of them.
#[derive(Debug)]
pub struct Budget {
    caps: [usize; Cost::ALL.len()],
    spent: [Cell<usize>; Cost::ALL.len()],
    /// The bytes all of it may take together, if the caller said, and those it
    /// takes by now.
    memory: Option<usize>,
    held: Cell<usize>,
    from: MeshFormat,
    /// The first refusal nobody was there to hand back ([`Budget::spend`]).
    refused: OnceCell<MeshError>,
}

impl Default for Budget {
    /// For work that starts from a scene, not from a file: the caps of the
    /// largest input.
    fn default() -> Self {
        Budget::for_input(super::MAX_INPUT_BYTES)
    }
}

impl Budget {
    /// For reading a file of `len` bytes.
    pub fn for_input(len: usize) -> Budget {
        Budget { caps: Cost::ALL.map(|c| c.cap(len)), spent: Default::default(), memory: None, held: Cell::new(0), from: MeshFormat::Glb, refused: OnceCell::new() }
    }

    /// This budget for reading a `from`, of which everything together takes at
    /// most `memory` bytes.
    pub fn within(mut self, memory: Option<usize>, from: MeshFormat) -> Budget {
        (self.memory, self.from) = (memory, from);
        self
    }

    /// This budget with `cost` capped at `cap` instead.
    #[cfg(test)]
    pub fn capped(mut self, cost: Cost, cap: usize) -> Budget {
        self.caps[cost as usize] = cap;
        self
    }

    /// One that lives as long as the test does, for a document that borrows
    /// it past the statement that parses it.
    #[cfg(test)]
    pub fn leaked() -> &'static Budget {
        Box::leak(Box::default())
    }

    /// Spend `n` of `cost` on `what`, or refuse, before it is built or run.
    /// `what` is written out only for a refusal, so a `format_args!` costs a
    /// charge nothing.
    pub fn charge(&self, cost: Cost, n: usize, what: impl fmt::Display) -> Result<(), MeshError> {
        self.fits(cost, n, what)?;
        let spent = &self.spent[cost as usize];
        spent.set(spent.get() + n);
        self.held.set(self.held.get().saturating_add(n.saturating_mul(cost.bytes(self.from))));
        Ok(())
    }

    /// Hold `bytes` more of the memory for `what`, which no cap counts: it
    /// grows with the file, not with a number in it.
    pub fn keep(&self, bytes: usize, what: impl fmt::Display) -> Result<(), MeshError> {
        self.room(bytes, what)?;
        self.held.set(self.held.get().saturating_add(bytes));
        Ok(())
    }

    /// [`Budget::keep`]'s refusal without the keeping: for what is let go again
    /// before anything else is built. A refusal is kept, since a reader that
    /// can do without the thing would go on without it, where the caller may
    /// have more memory to give.
    pub fn room(&self, bytes: usize, what: impl fmt::Display) -> Result<(), MeshError> {
        self.settle()?;
        let Some(most) = self.memory else { return Ok(()) };
        let needs = with_a_third(self.held.get().saturating_add(bytes));
        if needs > most {
            let e = MeshError::Memory { what: what.to_string(), needs, most };
            let _ = self.refused.set(e.clone());
            return Err(e);
        }
        Ok(())
    }

    /// [`Budget::charge`]'s refusal without the spending: for a count that
    /// is still growing, or one that will be charged as something else.
    pub fn fits(&self, cost: Cost, n: usize, what: impl fmt::Display) -> Result<(), MeshError> {
        self.settle()?;
        if n > self.caps[cost as usize] - self.spent(cost) {
            return Err(MeshError::Unsupported(format!(
                "{what}: past this converter's limit of {} {} for one model",
                self.caps[cost as usize],
                cost.unit()
            )));
        }
        self.room(n.saturating_mul(cost.bytes(self.from)), what)
    }

    /// [`Budget::charge`] where there is no error to hand back (a question a
    /// closure asks of a stage): whether it fits, and when it does not, the
    /// asker answers with what costs nothing. The refusal is kept: every
    /// charge after it answers with it, and [`Budget::settle`] refuses the
    /// model.
    pub fn spend(&self, cost: Cost, n: usize, what: impl fmt::Display) -> bool {
        match self.charge(cost, n, what) {
            Ok(()) => true,
            Err(e) => {
                let _ = self.refused.set(e);
                false
            }
        }
    }

    /// The refusal [`Budget::spend`] kept, if there is one. Asked before a
    /// result is trusted.
    pub fn settle(&self) -> Result<(), MeshError> {
        self.refused.get().map_or(Ok(()), |e| Err(e.clone()))
    }

    /// Run `f` and give back the memory it was charged: for what is built
    /// and dropped again inside it.
    pub fn scratch<T>(&self, f: impl FnOnce() -> T) -> T {
        let spent = &self.spent[Cost::Memory as usize];
        let before = spent.get();
        let out = f();
        self.held.set(self.held.get().saturating_sub(spent.get() - before));
        spent.set(before);
        out
    }

    /// Spend the memory of `n` things of `each` bytes.
    pub fn hold(&self, n: usize, each: usize, what: impl fmt::Display) -> Result<(), MeshError> {
        self.charge(Cost::Memory, n.saturating_mul(each), what)
    }

    pub fn spent(&self, cost: Cost) -> usize {
        self.spent[cost as usize].get()
    }

    /// How much more of `cost` its cap leaves, whatever the memory: a charge asks
    /// for that, and its refusal says what it lacks.
    pub fn left(&self, cost: Cost) -> usize {
        self.caps[cost as usize] - self.spent(cost)
    }

    /// The bytes of memory that may still be asked for, if the caller set a
    /// bound.
    pub fn free(&self) -> Option<usize> {
        Some((self.memory? / 4 * 3).saturating_sub(self.held.get()))
    }
}

/// What a read takes is counted a third higher: for the nodes, the records and
/// the names that nobody counts, which are few in any file but take a quarter
/// of the whole where there is little else.
fn with_a_third(bytes: usize) -> usize {
    bytes.saturating_add(bytes / 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_charge_fits_up_to_its_cap_and_a_refused_one_spends_nothing() {
        let b = Budget::default().capped(Cost::Vertices, 10);
        b.charge(Cost::Vertices, 7, "a mesh").unwrap();
        assert_eq!((b.spent(Cost::Vertices), b.left(Cost::Vertices)), (7, 3));
        let e = b.charge(Cost::Vertices, 4, format_args!("mesh {}", 2)).unwrap_err();
        assert_eq!(
            e,
            MeshError::Unsupported("mesh 2: past this converter's limit of 10 vertices for one model".into())
        );
        b.charge(Cost::Vertices, 3, "the rest").unwrap();
        assert!(b.charge(Cost::Vertices, 1, "one more").is_err());
        assert!(b.charge(Cost::Vertices, usize::MAX, "a count that would wrap").is_err());
        assert_eq!(b.spent(Cost::Indices), 0, "each cost is its own");
    }

    /// Where nobody can hand a refusal back, the first is kept, and whatever
    /// is charged after it, of any cost, is refused with it.
    #[test]
    fn a_refusal_nobody_hands_back_is_kept() {
        let b = Budget::default().capped(Cost::Visits, 10);
        assert!(b.spend(Cost::Visits, 10, "a list"));
        assert_eq!(b.settle(), Ok(()));
        assert!(!b.spend(Cost::Visits, 1, "the list again"));
        let kept = MeshError::Unsupported("the list again: past this converter's limit of 10 values looked at again for one model".into());
        assert_eq!(b.settle(), Err(kept.clone()));
        assert!(!b.spend(Cost::Keys, 1, "something small"));
        assert_eq!(b.charge(Cost::Vertices, 1, "a vertex"), Err(kept));
    }

    #[test]
    fn memory_held_for_a_while_is_given_back() {
        let b = Budget::default().capped(Cost::Memory, 100);
        b.hold(10, 4, "what stays").unwrap();
        for _ in 0..5 {
            let fits = b.scratch(|| b.hold(6, 10, "what goes").is_ok());
            assert!(fits);
        }
        assert_eq!(b.spent(Cost::Memory), 40);
        assert!(b.scratch(|| b.hold(7, 10, "too much at once")).is_err());
        assert_eq!(b.settle(), Ok(()), "a refusal that was handed back is not kept");
    }

    /// Where the caller says how much there is, everything a read holds counts
    /// there together, whatever cost it is charged as; what it lets go again
    /// doesn't. The first refusal is kept: a reader that could do without the
    /// thing must not go on without it.
    #[test]
    fn everything_held_counts_against_the_memory_there_is() {
        let b = Budget::default().within(Some(4_000), MeshFormat::Obj);
        assert_eq!(b.free(), Some(3_000), "a quarter is for what nobody counts");
        b.keep(1_000, "the text").unwrap();
        b.charge(Cost::Indices, 10, "a face").unwrap();
        assert_eq!((b.free(), b.left(Cost::Visits)), (Some(1_360), 1 << 30));
        assert!(b.scratch(|| b.hold(1, 1_300, "a list")).is_ok());
        assert_eq!((b.free(), b.spent(Cost::Memory)), (Some(1_360), 0));
        b.room(1_360, "a texture").unwrap();
        assert_eq!(b.free(), Some(1_360), "only asked for");
        let e = b.charge(Cost::Images, 1_361, "an image").unwrap_err();
        assert_eq!(e, MeshError::Memory { what: "an image".into(), needs: 4_001, most: 4_000 });
        assert_eq!((b.settle(), b.charge(Cost::Visits, 1, "a name")), (Err(e.clone()), Err(e)));

        let unbounded = Budget::default();
        unbounded.keep(usize::MAX, "whatever it is").unwrap();
        unbounded.charge(Cost::Indices, 10, "a face").unwrap();
        assert_eq!((unbounded.free(), unbounded.settle()), (None, Ok(())));
    }

    #[test]
    fn memory_follows_the_input_up_to_a_fixed_most() {
        let cap = |len| Budget::for_input(len).left(Cost::Memory);
        assert_eq!(cap(0), 512 << 20);
        assert_eq!(cap(1 << 20), 544 << 20);
        assert_eq!(cap(super::super::MAX_INPUT_BYTES), 2 << 30);
        assert_eq!(cap(usize::MAX), 2 << 30);
        assert_eq!(Budget::default().left(Cost::Memory), 2 << 30, "a scene has no length of its own");
    }

    #[test]
    fn every_cost_has_its_own_counter() {
        for (i, c) in Cost::ALL.iter().enumerate() {
            assert_eq!(*c as usize, i, "{c:?} is out of place in ALL");
        }
    }
}

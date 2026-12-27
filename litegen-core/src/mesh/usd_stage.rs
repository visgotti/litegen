//! USD's data model — layers of specs — and composition of a layer stack into
//! the stage the scene reader walks.
//!
//! # Why composition, and why only this much of it
//!
//! A USD file is not a scene; it is a layer of *opinions*, and the scene is what
//! those opinions compose to. Real exporters lean on that: three.js's
//! `USDZExporter` puts every mesh in its own layer and pulls it in with an
//! external reference, Apple's tools bind one material on an ancestor and expect
//! it to apply below, Omniverse and Maya files carry variant sets and payloads,
//! and `usdcat`/`usdzip` happily keep `over`s and `class`es around. A reader that
//! looks at the root layer's literal `def`s returns a model with parts missing,
//! and nothing says so.
//!
//! So both parsers ([`super::usda`], [`super::usdc`]) produce the same
//! [`Layer`], and [`Stage::compose`] composes them the way Pcp does for the arcs
//! that occur in assets: sublayers, internal and external references, payloads,
//! inherits and specializes, and variant sets (with the authored selection), in
//! LIVRPS strength order, with list-op editing (`prepend`/`append`/`delete`/
//! explicit), relationship-target path translation across arcs, and layer time
//! offsets. What it does not do — relocates, value clips, instancing as a
//! separate prototype graph (instances simply compose like any other prim),
//! per-node ancestral arcs beyond what the namespace walk provides — is either
//! absent from interchange assets or composes to the same geometry this way.
//!
//! # Bounds
//!
//! Composition is where a small file can become a large stage: a reference to a
//! prim that references back, a thousand instances of a thousand instances. Every
//! amplifier is capped — layers loaded, arc depth, sources per prim, prims per
//! stage — and cycles are refused by name rather than looped on. What those
//! leave as a product (arcs followed for each prim, the items of a list each
//! prim composes again, the paths of a deep namespace) is charged to the
//! read's budget. Nothing here recurses on depth the file controls without a
//! hard bound, and the prim walk itself uses an explicit stack.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

use super::budget::{Budget, Cost};
use super::package;
use super::MeshError;

/// Layers one stage may load through sublayers, references and payloads. Real
/// assets use a handful; the bound stops a reference fan-out from turning one
/// small package into thousands of parses.
pub const MAX_LAYERS: usize = 64;
/// How deep arcs may nest (a reference inside a referenced layer inside ...).
const MAX_ARC_DEPTH: usize = 16;
/// Opinions one prim may compose from. Each costs a lookup on every property
/// query, and no real asset stacks more than a few dozen.
const MAX_SOURCES: usize = 256;
/// Composed prims per stage — materials and shaders included, so above the
/// scene's own node ceiling.
pub const MAX_PRIMS: usize = 4 * super::scene::MAX_NODES;
/// Items one list may carry: a list op's, a prim's variant selections.
/// Nothing legitimate lists thousands of references or relationship targets.
pub const MAX_LIST_OP_ITEMS: usize = 16_384;
/// What following one composition arc costs, in evaluations: a key and a path
/// map built, and a look into each layer of a stack. At this price a stage may
/// follow ten for every prim it may have.
const ARC: usize = 50;
/// Longest path string kept. A path is a chain of names; one this long is a
/// hostile chain, not a scene.
pub const MAX_PATH_LEN: usize = 8192;
/// Variants of the default prim's `Animation` set the reader takes for clips
/// ([`Stage::animation_variants`]). Each is one more composition of the whole
/// stage, so a hostile set of thousands would be thousands of them; a real
/// character has a few dozen clips at most.
pub const MAX_ANIMATION_VARIANTS: usize = 64;
/// Characters a warning keeps, then "…" (Ruling A45): far past any these
/// files write, whose quoted paths [`short`] bounds, so only a name the file
/// spells at length (a shader output, a variant) is cut.
pub const MAX_WARNING_CHARS: usize = 1000;
/// The variant set Apple's clip layout uses, on the default prim.
pub const ANIMATION_SET: &str = "Animation";

fn malformed(detail: impl Into<String>) -> MeshError {
    MeshError::Malformed(format!("usd: {}", detail.into()))
}

fn unsupported(detail: impl Into<String>) -> MeshError {
    MeshError::Unsupported(format!("usd: {}", detail.into()))
}

// ─── values ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Specifier {
    #[default]
    Def,
    Over,
    Class,
}

/// A USD value as both parsers produce it.
///
/// Arrays of tuples are stored flat (a `point3f[]` of n points is `3n` floats)
/// because that is how the scene wants them and because a `Vec` per element
/// would multiply the memory of a large mesh several times over. Quaternions
/// are always `[x, y, z, w]` here, whatever the source order (USDA text writes
/// `(w, x, y, z)`, the crate stores `x, y, z, w`); matrices are 16 values,
/// row-major, exactly as USD writes them.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    /// `string`.
    Str(String),
    /// `token`.
    Token(String),
    Asset(String),
    Path(String),
    /// Vectors, quaternions, matrices.
    Tuple(Vec<f64>),
    Ints(Vec<i64>),
    /// Arrays of `half`/`float`-based elements, flattened.
    Floats(Vec<f32>),
    /// Arrays of `double`-based elements, flattened.
    Doubles(Vec<f64>),
    /// `string[]`.
    Strs(Vec<String>),
    /// `token[]`.
    Tokens(Vec<String>),
    Assets(Vec<String>),
    Dict(Vec<(String, Value)>),
    /// An untyped list (metadata values whose type the grammar does not name).
    List(Vec<Value>),
    /// `None`: an opinion that there is no value.
    Block,
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Int(i) => Some(*i as f64),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => Some(*f as i64),
            Value::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            Value::Int(i) => Some(*i != 0),
            Value::Float(f) => Some(*f != 0.0),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) | Value::Token(s) | Value::Asset(s) | Value::Path(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_tuple(&self) -> Option<&[f64]> {
        match self {
            Value::Tuple(t) => Some(t),
            _ => None,
        }
    }

    /// Numeric array contents as `f32`, whatever the element precision.
    pub fn floats(&self) -> Option<std::borrow::Cow<'_, [f32]>> {
        match self {
            Value::Floats(v) => Some(std::borrow::Cow::Borrowed(v)),
            Value::Doubles(v) => Some(std::borrow::Cow::Owned(v.iter().map(|d| *d as f32).collect())),
            Value::Ints(v) => Some(std::borrow::Cow::Owned(v.iter().map(|d| *d as f32).collect())),
            _ => None,
        }
    }

    /// Numeric array contents as `f64`.
    pub fn doubles(&self) -> Option<std::borrow::Cow<'_, [f64]>> {
        match self {
            Value::Doubles(v) => Some(std::borrow::Cow::Borrowed(v)),
            Value::Floats(v) => Some(std::borrow::Cow::Owned(v.iter().map(|d| *d as f64).collect())),
            Value::Ints(v) => Some(std::borrow::Cow::Owned(v.iter().map(|d| *d as f64).collect())),
            _ => None,
        }
    }

    pub fn ints(&self) -> Option<&[i64]> {
        match self {
            Value::Ints(v) => Some(v),
            _ => None,
        }
    }

    pub fn strs(&self) -> Option<&[String]> {
        match self {
            Value::Strs(v) | Value::Tokens(v) | Value::Assets(v) => Some(v),
            _ => None,
        }
    }

    pub fn dict(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Dict(d) => Some(d),
            _ => None,
        }
    }
}

/// A `ListOp`: how one layer edits a list that weaker layers also author.
#[derive(Debug, Clone, PartialEq)]
pub struct ListOp<T> {
    /// An explicit list replaces everything weaker.
    pub explicit: Option<Vec<T>>,
    pub add: Vec<T>,
    pub prepend: Vec<T>,
    pub append: Vec<T>,
    pub delete: Vec<T>,
}

impl<T> Default for ListOp<T> {
    fn default() -> Self {
        ListOp { explicit: None, add: Vec::new(), prepend: Vec::new(), append: Vec::new(), delete: Vec::new() }
    }
}

/// An item of a [`ListOp`], and what makes two of them the same one.
pub trait ListItem {
    type Key<'k>: Eq + Hash
    where
        Self: 'k;
    fn key(&self) -> Self::Key<'_>;
}

impl ListItem for String {
    type Key<'k> = &'k str;
    fn key(&self) -> &str {
        self
    }
}

impl ListItem for Reference {
    type Key<'k> = (&'k str, &'k str, [u64; 2]);
    fn key(&self) -> Self::Key<'_> {
        // As numbers compare: 0 and -0 are one offset.
        (&self.asset, &self.prim, [self.offset + 0.0, self.scale + 0.0].map(f64::to_bits))
    }
}

impl<T> ListOp<T> {
    pub fn explicit(items: Vec<T>) -> ListOp<T> {
        ListOp { explicit: Some(items), ..Default::default() }
    }

    fn lists(&self) -> impl Iterator<Item = &T> {
        self.explicit.iter().flatten().chain(&self.add).chain(&self.prepend).chain(&self.append).chain(&self.delete)
    }

    /// The same op with each item put through `f`, less those it drops.
    fn mapped<U>(&self, f: impl Fn(&T) -> Option<U>) -> ListOp<U> {
        let each = |items: &Vec<T>| items.iter().filter_map(&f).collect();
        ListOp { explicit: self.explicit.as_ref().map(each), add: each(&self.add), prepend: each(&self.prepend), append: each(&self.append), delete: each(&self.delete) }
    }
}

impl<T: ListItem> ListOp<T> {
    /// Apply this (stronger) opinion over the list weaker layers composed to,
    /// with Sdf's order of operations: delete, add, prepend, append. An item
    /// is listed once.
    pub fn apply<'a>(&'a self, weaker: &[&'a T]) -> Vec<&'a T> {
        let mut listed = HashSet::new();
        if let Some(e) = &self.explicit {
            return e.iter().filter(|x| listed.insert(x.key())).collect();
        }
        let deleted: HashSet<_> = self.delete.iter().map(T::key).collect();
        // What `append` moves to the end, each taken from here as it is put
        // there.
        let mut last: HashSet<_> = self.append.iter().map(T::key).collect();
        let kept = weaker.iter().copied().filter(|x| !deleted.contains(&x.key()));
        let mut out: Vec<&T> =
            self.prepend.iter().chain(kept).chain(&self.add).filter(|x| !last.contains(&x.key()) && listed.insert(x.key())).collect();
        out.extend(self.append.iter().filter(|x| last.remove(&x.key())));
        out
    }
}

/// A reference or payload arc.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    /// Empty for an internal reference (a prim in the same layer stack).
    pub asset: String,
    /// Empty to mean the target layer's `defaultPrim`.
    pub prim: String,
    pub offset: f64,
    pub scale: f64,
}

/// An attribute's variability: whether its value may change over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Variability {
    #[default]
    Varying,
    Uniform,
    Config,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AttrSpec {
    pub type_name: String,
    /// `uniform`, `config` or (the default) varying, as the statement
    /// declares it. A later statement for the same attribute that names none
    /// leaves it as it was.
    pub variability: Variability,
    pub default: Option<Value>,
    pub samples: Option<Vec<(f64, Value)>>,
    pub connections: Option<ListOp<String>>,
    /// The `interpolation` metadata, kept apart from [`AttrSpec::metadata`].
    pub interpolation: Option<String>,
    /// The `elementSize` metadata, kept apart from [`AttrSpec::metadata`].
    pub element_size: Option<i64>,
    /// Every other metadata key (`documentation`, `customData`,
    /// `displayName`, ...) in the order the layer gives them, under the Sdf
    /// field's name: the text format's `doc` is `documentation`. `interpolation`
    /// and `elementSize` are not repeated here, so a writer re-emits each once.
    pub metadata: Vec<(String, Value)>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelSpec {
    pub targets: Option<ListOp<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Prop {
    Attr(AttrSpec),
    Rel(RelSpec),
}

/// A spec's properties in authored order, each found by its name.
#[derive(Debug, Clone, Default)]
pub struct Props {
    list: Vec<(String, Prop)>,
    /// Each name's place in the list, from [`Props::SCANNED`] of them on. A
    /// prim has a dozen, which a scan finds as fast; a file may give one a
    /// hundred thousand, and every prim that composes it asks for fifty.
    place: HashMap<String, usize>,
    /// How long all their names are together.
    name_bytes: usize,
}

impl Props {
    const SCANNED: usize = 16;

    fn at(&self, name: &str) -> Option<usize> {
        if self.list.len() < Props::SCANNED {
            return self.list.iter().position(|(n, _)| n == name);
        }
        self.place.get(name).copied()
    }

    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.at(name).map(|i| &self.list[i].1)
    }

    /// Property `name`, added as `fresh()` when there is none.
    pub fn entry(&mut self, name: &str, fresh: impl FnOnce() -> Prop) -> &mut Prop {
        let i = match self.at(name) {
            Some(i) => i,
            None => {
                self.name_bytes += name.len();
                self.list.push((name.to_string(), fresh()));
                self.index(self.list.len() - 1);
                self.list.len() - 1
            }
        };
        &mut self.list[i].1
    }

    /// What going through all the names costs, in values.
    fn names_cost(&self) -> usize {
        self.list.len() + self.name_bytes / 8
    }

    /// Note the place of the property last added, or of all of them once
    /// there are enough.
    fn index(&mut self, last: usize) {
        match self.list.len() {
            n if n < Props::SCANNED => {}
            Props::SCANNED => self.place = self.list.iter().enumerate().map(|(i, (n, _))| (n.clone(), i)).collect(),
            _ => {
                self.place.insert(self.list[last].0.clone(), last);
            }
        }
    }

    /// Put them in the order `names` lists them, the others after.
    pub fn sort_as(&mut self, names: &[String]) {
        let mut rank: HashMap<&str, usize> = HashMap::with_capacity(names.len());
        for (i, n) in names.iter().enumerate() {
            rank.entry(n).or_insert(i);
        }
        self.list.sort_by_key(|(n, _)| rank.get(n.as_str()).copied().unwrap_or(usize::MAX));
        for (i, (n, _)) in self.list.iter().enumerate() {
            if let Some(at) = self.place.get_mut(n) {
                *at = i;
            }
        }
    }

    #[cfg(test)]
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Prop> {
        self.list.iter_mut().map(|(_, p)| p)
    }
}

#[cfg(test)]
impl From<Vec<(String, Prop)>> for Props {
    fn from(list: Vec<(String, Prop)>) -> Props {
        let mut props = Props::default();
        for (name, prop) in list {
            props.entry(&name, || prop);
        }
        props
    }
}

impl std::ops::Deref for Props {
    type Target = [(String, Prop)];
    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl PartialEq for Props {
    fn eq(&self, other: &Props) -> bool {
        self.list == other.list
    }
}

impl<'a> IntoIterator for &'a Props {
    type Item = &'a (String, Prop);
    type IntoIter = std::slice::Iter<'a, (String, Prop)>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PrimSpec {
    pub specifier: Specifier,
    pub type_name: String,
    /// Child prim names, in authored order.
    pub children: Vec<String>,
    pub props: Props,
    pub api_schemas: Option<ListOp<String>>,
    pub references: Option<ListOp<Reference>>,
    pub payloads: Option<ListOp<Reference>>,
    pub inherits: Option<ListOp<String>>,
    pub specializes: Option<ListOp<String>>,
    pub variant_set_names: Option<ListOp<String>>,
    pub variant_selection: Vec<(String, String)>,
    /// Variant sets authored on this spec: set name and its variants. The
    /// content of variant `v` of set `s` is the spec at `path{s=v}`.
    pub variant_sets: Vec<(String, Vec<String>)>,
    pub active: Option<bool>,
    pub kind: Option<String>,
    pub custom_data: Option<Vec<(String, Value)>>,
}

impl PrimSpec {
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.get(name)
    }

    pub fn attr(&self, name: &str) -> Option<&AttrSpec> {
        match self.prop(name) {
            Some(Prop::Attr(a)) => Some(a),
            _ => None,
        }
    }
}

/// One parsed layer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layer {
    /// The layer's path inside the package: relative asset paths it authors
    /// resolve against this.
    pub id: String,
    /// Layer metadata (`defaultPrim`, `upAxis`, `metersPerUnit`, ...).
    pub meta: Vec<(String, Value)>,
    /// Sublayer asset paths with their time offset and scale.
    pub sublayers: Vec<(String, f64, f64)>,
    pub root_children: Vec<String>,
    /// Prim specs by path, including variant content (`/A{set=v}`,
    /// `/A{set=v}B`). Shared: every prim composed from one holds it, so that
    /// asking a prim for an attribute looks up no path.
    pub specs: HashMap<String, Rc<PrimSpec>>,
    /// What parsing the layer skipped, for the stage's warnings.
    pub warnings: Vec<String>,
}

impl Layer {
    pub fn meta(&self, key: &str) -> Option<&Value> {
        self.meta.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn meta_f64(&self, key: &str) -> Option<f64> {
        self.meta(key).and_then(Value::as_f64)
    }

    pub fn meta_str(&self, key: &str) -> Option<&str> {
        self.meta(key).and_then(Value::as_str)
    }
}

// ─── paths ──────────────────────────────────────────────────────────────────

/// The path of child `name` under `parent`, in SdfPath syntax: a variant
/// selection binds without a separator (`/A{v=x}B`).
pub fn child_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else if parent.ends_with('}') || name.starts_with('{') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

/// `/A/B.prop` → (`/A/B`, `prop`).
pub fn split_property(path: &str) -> Option<(&str, &str)> {
    // The property separator is the last '.' after the last '/' or '}'.
    let tail_start = path.rfind(['/', '}']).map_or(0, |i| i + 1);
    let dot = path[tail_start..].find('.')? + tail_start;
    Some((&path[..dot], &path[dot + 1..]))
}

/// Resolve a path written relative to `anchor` (a prim path): `../M`,
/// `./Shader.outputs:rgb`, `Child`. Absolute paths pass through. `None` when
/// it climbs above the root.
pub fn absolutize(anchor: &str, path: &str) -> Option<String> {
    if path.starts_with('/') {
        return Some(path.to_string());
    }
    // The root is the empty text here, so that every step up ends at a '/'.
    let mut base = anchor.trim_end_matches('/');
    let mut rest = path;
    loop {
        if let Some(r) = rest.strip_prefix("../") {
            base = &base[..base.rfind('/')?];
            rest = r;
        } else if rest == ".." {
            base = &base[..base.rfind('/')?];
            rest = "";
        } else if let Some(r) = rest.strip_prefix("./") {
            rest = r;
        } else if rest == "." {
            rest = "";
        } else {
            break;
        }
    }
    let base = if base.is_empty() { "/" } else { base };
    if rest.is_empty() {
        return Some(base.to_string());
    }
    if let Some(prop) = rest.strip_prefix('.') {
        return Some(format!("{base}.{prop}"));
    }
    Some(child_path(base, rest))
}

/// Translation of paths from a source layer's namespace to the stage's.
#[derive(Debug, Clone, PartialEq)]
pub struct PathMap {
    /// `(source prefix, stage prefix)`, applied by longest matching prefix.
    /// Shared with the maps of the arcs under this one.
    rules: Vec<(Rc<str>, Rc<str>)>,
}

impl PathMap {
    pub fn identity() -> PathMap {
        PathMap { rules: vec![("/".into(), "/".into())] }
    }

    fn prefix_matches(prefix: &str, path: &str) -> bool {
        if prefix == "/" {
            return path.starts_with('/');
        }
        path == prefix
            || (path.len() > prefix.len()
                && path.starts_with(prefix)
                && matches!(path.as_bytes()[prefix.len()], b'/' | b'.' | b'{'))
    }

    pub fn apply(&self, path: &str) -> Option<String> {
        let (src, dst) = self
            .rules
            .iter()
            .filter(|(s, _)| PathMap::prefix_matches(s, path))
            .max_by_key(|(s, _)| s.len())?;
        let rest = &path[src.len()..];
        Some(if &**src == "/" {
            if &**dst == "/" {
                path.to_string()
            } else {
                format!("{dst}{path}")
            }
        } else if &**dst == "/" {
            if rest.is_empty() {
                "/".to_string()
            } else {
                // A property of the mapped root (no '/') is meaningless at the
                // pseudo-root.
                format!("/{}", rest.strip_prefix('/')?)
            }
        } else {
            format!("{dst}{rest}")
        })
    }

    /// The most a path grows by.
    fn longest(&self) -> usize {
        self.rules.iter().map(|(_, dst)| dst.len()).max().unwrap_or(0)
    }

    /// The map for an arc that brings `target` (in the source's namespace) to
    /// `site` (a stage path). `inherit_outer` keeps the source's own rules for
    /// paths outside the target — right for internal arcs, whose layer stack is
    /// the source's; an external layer's other prims have no stage location.
    fn for_arc(target: &Rc<str>, site: &Rc<str>, outer: Option<&PathMap>) -> PathMap {
        let mut rules = vec![(target.clone(), site.clone())];
        if let Some(o) = outer {
            rules.extend(o.rules.iter().cloned());
        }
        PathMap { rules }
    }
}

// ─── composition ────────────────────────────────────────────────────────────

/// One opinion a composed prim draws on: a spec in a layer, how its paths map
/// to the stage, and how its times map.
#[derive(Debug, Clone)]
pub struct Source {
    /// Which layer stack the spec's arcs resolve in.
    stack: usize,
    pub layer: usize,
    pub path: Rc<str>,
    /// The layer's spec at that path.
    pub spec: Rc<PrimSpec>,
    map: Rc<PathMap>,
    /// stage time = offset + scale * layer time.
    pub offset: f64,
    pub scale: f64,
    /// The mapping of the arc this opinion came through, before its layer's
    /// own place in its stack: what an internal arc composes under. Pcp gives
    /// an internal arc its authored offset alone, and the target's layers then
    /// apply their own (usd/pcp/primIndex.cpp#L2251-L2257, OpenUSD v26.11.1).
    node_offset: f64,
    node_scale: f64,
}

/// One prim's composition in progress: the arcs being followed, to cut
/// cycles, and every site (layer stack, path) an arc has already brought into
/// the prim. A site met again is a weaker occurrence of opinions the prim
/// already has, and is skipped: following every path through arcs that
/// rejoin (a lattice of references) was exponential, a 4 KB file six arcs
/// wide taking six times longer per level (2026-10-12 review #17).
#[derive(Default)]
struct Walk {
    chain: Vec<(usize, Rc<str>)>,
    composed: HashSet<(usize, Rc<str>)>,
}

/// The variant selected of each set: the strongest opinion's. Shared down the
/// arcs that add none.
type Selection = Rc<HashMap<String, String>>;

/// A layer's time codes per second: its own, else its framesPerSecond, else
/// 24, as `SdfLayer::GetTimeCodesPerSecond` falls back
/// (usd/sdf/layer.cpp#L1842-L1860, OpenUSD v26.11.1).
pub fn layer_tcps(l: &Layer) -> f64 {
    let rate = |key: &str| l.meta_f64(key).filter(|v| v.is_finite() && *v > 0.0);
    rate("timeCodesPerSecond").or_else(|| rate("framesPerSecond")).unwrap_or(24.0)
}

#[derive(Debug, Clone)]
struct StackLayer {
    layer: usize,
    offset: f64,
    scale: f64,
}

/// What composition asks of every layer an arc reaches, found once: a layer's
/// metadata may be as long as the layer.
#[derive(Debug, Clone)]
struct LayerFacts {
    /// Its time codes a second ([`layer_tcps`]).
    rate: f64,
    default_prim: Option<Rc<str>>,
}

impl LayerFacts {
    fn of(l: &Layer) -> LayerFacts {
        LayerFacts { rate: layer_tcps(l), default_prim: l.meta_str("defaultPrim").map(Rc::from) }
    }
}

#[derive(Debug, Clone)]
pub struct Prim {
    pub path: Rc<str>,
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub sources: Vec<Source>,
    pub specifier: Specifier,
    pub active: bool,
}

impl Prim {
    /// The type its strongest opinion that names one gives it; "" for none.
    pub fn type_name(&self) -> &str {
        self.sources.iter().map(|s| s.spec.type_name.as_str()).find(|t| !t.is_empty()).unwrap_or_default()
    }

    /// Defined (some opinion says `def`), concrete (not a class) and active:
    /// what a renderer draws.
    pub fn is_drawable(&self) -> bool {
        self.specifier == Specifier::Def && self.active
    }
}

/// A composed attribute, its values the layers' own.
#[derive(Debug, Clone, Default)]
pub struct Attr<'a> {
    pub type_name: &'a str,
    pub default: Option<&'a Value>,
    /// Time samples in stage time, sorted.
    pub samples: Vec<(f64, &'a Value)>,
    pub interpolation: Option<&'a str>,
    pub element_size: Option<i64>,
    /// Connection targets, in stage paths.
    pub connections: Vec<String>,
    /// The layer whose opinion supplied the value, for asset resolution.
    pub layer: usize,
}

impl<'a> Attr<'a> {
    /// The value a viewer shows at the start of the timeline: the earliest
    /// sample when samples decide the value, otherwise the default.
    ///
    /// The strongest opinion with any value decides, and within it samples
    /// beat a default (usd/usd/stage.cpp#L8996-L9069 and #L9383-L9400,
    /// OpenUSD v26.11.1); [`Stage::attr`] keeps samples only from that
    /// opinion. A viewer shows a numeric time: usdrecord renders the stage's
    /// start time code (usdImaging/usdAppUtils/framesArgs.py#L249-L252), and
    /// samples hold their first value before it (usd/sdf/data.cpp#L338-L365).
    /// The default is what `UsdTimeCode::Default()` reads, which nothing here
    /// draws, except as [`timeless`](Self::timeless) for animation the scene
    /// carries.
    pub fn rest(&self) -> Option<&'a Value> {
        let v = match self.samples.first() {
            Some((_, v)) => v,
            None => self.default?,
        };
        (!matches!(v, Value::Block)).then_some(v)
    }

    /// The value with no animation playing, for an attribute whose animation
    /// the scene carries as a channel (transform ops, joint animation, blend
    /// shape weights): its default, which is what `UsdTimeCode::Default()`
    /// reads (usd/usd/stage.cpp#L7266-L7285), when its samples animate it;
    /// otherwise [`rest`](Self::rest). litegen writes a scene's rest pose that
    /// way, as the default beside the samples. A single sample animates
    /// nothing, carries no channel, and holds at every time, so it wins.
    pub fn timeless(&self) -> Option<&'a Value> {
        match self.default {
            Some(d) if self.animated() && !matches!(d, Value::Block) => Some(d),
            _ => self.rest(),
        }
    }

    pub fn animated(&self) -> bool {
        self.samples.len() > 1
    }
}

/// Fetches a file of the package by its normalised path.
pub type Fetch<'a> = dyn FnMut(&str) -> Option<Vec<u8>> + 'a;

/// Parses one layer's bytes. Supplied by `usd.rs`, which knows both formats.
pub type ParseLayer = fn(&[u8], &str, &Budget) -> Result<Layer, MeshError>;

/// The default prim's variant set `Animation`, when the file follows Apple's
/// clip layout: variants that switch `skel:animationSource`, one clip each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimationVariants {
    /// The default prim's path.
    pub prim: String,
    /// The variants, in the order the set lists them.
    pub variants: Vec<String>,
    /// The authored selection, one of `variants`.
    pub selected: String,
}

pub struct Stage<'b> {
    /// Shared with the stages [`Stage::recompose_selecting`] makes, so a
    /// recomposition re-parses and copies nothing.
    pub layers: Rc<Vec<Layer>>,
    /// Of each layer.
    facts: Rc<Vec<LayerFacts>>,
    pub prims: Vec<Prim>,
    pub roots: Vec<usize>,
    pub by_path: HashMap<Rc<str>, usize>,
    pub warnings: Vec<String>,
    /// The read's budget, for composing and for every question asked after.
    budget: &'b Budget,
    stacks: Vec<Vec<StackLayer>>,
    /// Layer stacks by the package path of their root layer, `None` for one
    /// that was not supplied.
    loaded: HashMap<String, Option<usize>>,
    /// Package paths being loaded, to refuse sublayer cycles.
    loading: Vec<String>,
    parse: ParseLayer,
    /// Variant selections that beat every authored one: (prim path, set,
    /// variant). Seeds the prim's own composition, as a stronger site's would.
    overrides: Vec<(String, String, String)>,
}

impl<'b> Stage<'b> {
    /// Compose `root` (and everything it pulls in through `fetch`) into a stage.
    pub fn compose(mut root: Layer, fetch: &mut Fetch<'_>, parse: ParseLayer, budget: &'b Budget) -> Result<Stage<'b>, MeshError> {
        let root_id = root.id.clone();
        let warnings = std::mem::take(&mut root.warnings);
        let mut stage = Stage {
            facts: Rc::new(vec![LayerFacts::of(&root)]),
            layers: Rc::new(vec![root]),
            prims: Vec::new(),
            roots: Vec::new(),
            by_path: HashMap::new(),
            warnings,
            budget,
            stacks: Vec::new(),
            loaded: HashMap::new(),
            loading: Vec::new(),
            parse,
            overrides: Vec::new(),
        };
        let root_stack = stage.build_stack(0, fetch, parse)?;
        stage.loaded.insert(root_id, Some(root_stack));
        stage.walk(root_stack, fetch, parse)?;
        Ok(stage)
    }

    /// This stage composed again with variant `variant` of set `set` selected
    /// on the prim at `prim`, over whatever the layers author (a stronger
    /// site's selection, as Pcp composes one). The layers are the ones already
    /// loaded: nothing is fetched or parsed, and a layer the first composition
    /// could not fetch is missing again (its warning is in this stage's).
    pub fn recompose_selecting(&self, prim: &str, set: &str, variant: &str) -> Result<Stage<'b>, MeshError> {
        let mut overrides = self.overrides.clone();
        overrides.push((prim.to_string(), set.to_string(), variant.to_string()));
        let mut stage = Stage {
            layers: Rc::clone(&self.layers),
            facts: Rc::clone(&self.facts),
            prims: Vec::new(),
            roots: Vec::new(),
            by_path: HashMap::new(),
            warnings: Vec::new(),
            budget: self.budget,
            stacks: Vec::new(),
            loaded: HashMap::new(),
            loading: Vec::new(),
            parse: self.parse,
            overrides,
        };
        let mut nothing = |_: &str| -> Option<Vec<u8>> { None };
        let parse = stage.parse;
        let root_id = stage.layers[0].id.clone();
        let root_stack = stage.build_stack(0, &mut nothing, parse)?;
        stage.loaded.insert(root_id, Some(root_stack));
        stage.walk(root_stack, &mut nothing, parse)?;
        Ok(stage)
    }

    /// The default prim's variant set `Animation`, when it follows Apple's
    /// clip layout (a variant that authors `skel:animationSource`) and
    /// selects one of its variants; `None` for any other file, which reads as
    /// a single animation. A set of more than [`MAX_ANIMATION_VARIANTS`] is
    /// refused, naming the cap.
    pub fn animation_variants(&self) -> Result<Option<AnimationVariants>, MeshError> {
        let Some(name) = self.meta("defaultPrim").and_then(Value::as_str) else { return Ok(None) };
        let Some(p) = self.find(&format!("/{name}")) else { return Ok(None) };
        let prim = &self.prims[p];
        let mut variants: Vec<String> = Vec::new();
        let mut listed: HashSet<&str> = HashSet::new();
        let mut selected: Option<&str> = None;
        let mut switching: HashSet<&str> = HashSet::new();
        for s in &prim.sources {
            let spec = &s.spec;
            if selected.is_none() {
                selected = spec.variant_selection.iter().find(|(k, _)| k == ANIMATION_SET).map(|(_, v)| v.as_str());
            }
            let mut defines = false;
            for (set, vs) in &spec.variant_sets {
                if set == ANIMATION_SET {
                    defines = true;
                    for v in vs {
                        if listed.insert(v.as_str()) {
                            variants.push(v.clone());
                        }
                    }
                }
            }
            if defines {
                // The variants' own content: this path with `{Animation=v}`,
                // and everything below it. One pass over the layer's specs.
                let prefix = format!("{}{{{ANIMATION_SET}=", s.path);
                let specs = &self.layers[s.layer].specs;
                self.budget.charge(Cost::Evaluations, specs.len(), "usd: the clips' variants")?;
                for (path, spec) in specs {
                    if let Some(rest) = path.strip_prefix(prefix.as_str()) {
                        if spec.prop("skel:animationSource").is_some() {
                            if let Some((v, _)) = rest.split_once('}') {
                                switching.insert(v);
                            }
                        }
                    }
                }
            }
        }
        if !variants.iter().any(|v| switching.contains(v.as_str())) {
            return Ok(None);
        }
        if variants.len() > MAX_ANIMATION_VARIANTS {
            return Err(unsupported(format!(
                "the default prim's variant set {ANIMATION_SET} has {} variants; at most {MAX_ANIMATION_VARIANTS} are read",
                variants.len()
            )));
        }
        let Some(selected) = selected.filter(|v| listed.contains(v)) else { return Ok(None) };
        Ok(Some(AnimationVariants { prim: prim.path.to_string(), selected: selected.to_string(), variants }))
    }

    fn warn(&mut self, w: String) {
        let w = super::names::clip(&w, MAX_WARNING_CHARS).into_owned();
        // Thousands of identical complaints help nobody and cost memory.
        if self.warnings.len() < 200 && !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    /// Load (or reuse) the layer at package path `path` and return its index.
    fn load_layer(&mut self, path: &str, fetch: &mut Fetch<'_>, parse: ParseLayer) -> Result<Option<usize>, MeshError> {
        if let Some(i) = self.layers.iter().position(|l| l.id == path) {
            return Ok(Some(i));
        }
        if self.layers.len() >= MAX_LAYERS {
            return Err(unsupported(format!("the asset pulls in more than {MAX_LAYERS} layers")));
        }
        let Some(bytes) = fetch(path) else { return Ok(None) };
        let mut layer = parse(&bytes, path, self.budget)?;
        for w in std::mem::take(&mut layer.warnings) {
            self.warn(w);
        }
        Rc::make_mut(&mut self.facts).push(LayerFacts::of(&layer));
        Rc::make_mut(&mut self.layers).push(layer);
        Ok(Some(self.layers.len() - 1))
    }

    /// The layer stack rooted at layer `root`: it, then each sublayer and its
    /// own sublayers, strongest first.
    fn build_stack(&mut self, root: usize, fetch: &mut Fetch<'_>, parse: ParseLayer) -> Result<usize, MeshError> {
        let mut entries = vec![StackLayer { layer: root, offset: 0.0, scale: 1.0 }];
        // Explicit stack of (layer index, offset, scale, depth) still to expand.
        let mut todo: Vec<(usize, f64, f64, usize)> = vec![(root, 0.0, 1.0, 0)];
        let mut visiting: Vec<String> = vec![self.layers[root].id.clone()];
        while let Some((li, off, sc, depth)) = todo.pop() {
            let subs = self.layers[li].sublayers.clone();
            let base = self.layers[li].id.clone();
            let mut found = Vec::new();
            for (asset, o, s) in subs {
                let Some(path) = package::resolve_relative(&base, &asset) else {
                    self.warn(format!("sublayer {:?} points outside the package; skipped", short(&asset)));
                    continue;
                };
                if visiting.contains(&path) || self.loading.contains(&path) {
                    self.warn(format!("sublayer {path:?} is part of a cycle; skipped"));
                    continue;
                }
                if depth >= MAX_ARC_DEPTH {
                    return Err(unsupported("sublayers nest too deeply"));
                }
                match self.load_layer(&path, fetch, parse)? {
                    None => self.warn(format!("sublayer {path:?} was not supplied; its opinions are missing")),
                    Some(sub) => {
                        visiting.push(path);
                        // A sublayer's time codes are scaled by the listing
                        // layer's rate over its own, under the listing layer's
                        // mapping (usd/pcp/layerStack.cpp#L1878-L1892).
                        let k = self.facts[li].rate / self.facts[sub].rate;
                        found.push((sub, off + sc * o, sc * s * k, depth + 1));
                    }
                }
            }
            // Sublayers are listed strongest first; each one's own sublayers
            // come right after it, before its weaker siblings.
            for (sub, o, s, d) in found.iter().rev() {
                todo.push((*sub, *o, *s, *d));
            }
            if let Some(pos) = entries.iter().position(|e| e.layer == li) {
                for (at, (sub, o, s, _)) in (pos + 1..).zip(&found) {
                    entries.insert(at, StackLayer { layer: *sub, offset: *o, scale: *s });
                }
            }
        }
        if entries.len() > MAX_LAYERS {
            return Err(unsupported("the layer stack is too deep"));
        }
        self.stacks.push(entries);
        Ok(self.stacks.len() - 1)
    }

    /// The layer stack for the external layer at `path`, loading it once.
    fn stack_for(&mut self, path: &str, fetch: &mut Fetch<'_>, parse: ParseLayer) -> Result<Option<usize>, MeshError> {
        if let Some(&s) = self.loaded.get(path) {
            return Ok(s);
        }
        if self.loading.iter().any(|p| p == path) {
            return Ok(None);
        }
        self.loading.push(path.to_string());
        let r = match self.load_layer(path, fetch, parse)? {
            None => None,
            Some(li) => Some(self.build_stack(li, fetch, parse)?),
        };
        self.loading.retain(|p| p != path);
        self.loaded.insert(path.to_string(), r);
        Ok(r)
    }

    /// Sources for `path` in every layer of stack `stack`.
    fn stack_sources(&self, stack: usize, path: &Rc<str>, map: &Rc<PathMap>, offset: f64, scale: f64) -> Vec<Source> {
        let mut out = Vec::new();
        for e in &self.stacks[stack] {
            if let Some(spec) = self.layers[e.layer].specs.get(&**path) {
                out.push(Source {
                    stack,
                    layer: e.layer,
                    path: path.clone(),
                    spec: spec.clone(),
                    map: map.clone(),
                    offset: offset + scale * e.offset,
                    scale: scale * e.scale,
                    node_offset: offset,
                    node_scale: scale,
                });
            }
        }
        out
    }

    /// The prim-index walk: every prim of the stage, parents first.
    fn walk(&mut self, root_stack: usize, fetch: &mut Fetch<'_>, parse: ParseLayer) -> Result<(), MeshError> {
        let budget = self.budget;
        let identity = Rc::new(PathMap::identity());
        // (parent prim, name), the first to come last.
        let mut todo: Vec<(Option<usize>, String)> = {
            let layers = self.stacks[root_stack].iter().map(|e| &self.layers[e.layer].root_children);
            distinct(layers.flatten()).into_iter().rev().map(|n| (None, n.clone())).collect()
        };
        while let Some((parent, name)) = todo.pop() {
            // The ones waiting are prims to come: a prim of many children,
            // whose first child is another such, would pile them up unseen.
            if self.prims.len() + todo.len() >= MAX_PRIMS {
                return Err(unsupported(format!("the stage composes to more than {MAX_PRIMS} prims")));
            }
            let path: Rc<str> = match parent {
                Some(p) => child_path(&self.prims[p].path, &name),
                None => child_path("/", &name),
            }
            .into();
            if path.len() > MAX_PATH_LEN {
                return Err(malformed("a prim path is longer than any real hierarchy"));
            }
            // The opinions the parent's own bring: each one's spec for a child
            // of this name.
            let base: Vec<Source> = match parent {
                None => self.stack_sources(root_stack, &path, &identity, 0.0, 1.0),
                Some(p) => {
                    let sources = &self.prims[p].sources;
                    let paths = sources.iter().map(|s| s.path.len() + name.len()).sum();
                    budget.charge(Cost::Visits, paths, "usd: the paths of the prims")?;
                    sources
                        .iter()
                        .filter_map(|s| {
                            let path: Rc<str> = child_path(&s.path, &name).into();
                            let spec = self.layers[s.layer].specs.get(&*path)?.clone();
                            Some(Source { path, spec, ..s.clone() })
                        })
                        .collect()
                }
            };
            let mut walk = Walk::default();
            // A selection made for this prim (`recompose_selecting`) is a
            // stronger site's: it beats what the prim's own layers author.
            let seed: Selection = Rc::new(self.overrides.iter().filter(|(p, _, _)| **p == *path).map(|(_, s, v)| (s.clone(), v.clone())).collect());
            let sources = self.expand(base, &path, 0, &seed, &mut walk, fetch, parse)?;
            let held = path.len() + sources.len() * std::mem::size_of::<Source>() + sources.iter().map(|s| s.path.len()).sum::<usize>();
            budget.hold(1, std::mem::size_of::<Prim>() + 64 + held, "usd: the prims of the stage")?;
            let index = self.prims.len();
            let mut specifier = Specifier::Over;
            let mut active = true;
            let mut active_set = false;
            for s in &sources {
                let spec = &s.spec;
                // The strongest def-or-class decides; overs only add opinions.
                if specifier == Specifier::Over && spec.specifier != Specifier::Over {
                    specifier = spec.specifier;
                }
                if !active_set {
                    if let Some(a) = spec.active {
                        active = a;
                        active_set = true;
                    }
                }
            }
            if let Some(p) = parent {
                // A class's subtree is abstract, and so is anything under an
                // undefined prim: neither is drawn.
                if self.prims[p].specifier != Specifier::Def {
                    specifier = self.prims[p].specifier;
                }
                if !self.prims[p].active {
                    active = false;
                }
            }
            let listed = sources.iter().map(|s| s.spec.children.len()).sum();
            budget.charge(Cost::Evaluations, listed, "usd: the children of the prims")?;
            let children = distinct(sources.iter().flat_map(|s| &s.spec.children));
            if self.prims.len() + todo.len() + children.len() >= MAX_PRIMS {
                return Err(unsupported(format!("the stage composes to more than {MAX_PRIMS} prims")));
            }
            // A name is held from here on: it waits, and is the prim's then.
            let names = children.iter().map(|c| std::mem::size_of::<(Option<usize>, String)>() + c.len()).sum();
            budget.hold(1, names, "usd: the prims of the stage")?;
            todo.extend(children.into_iter().rev().map(|c| (Some(index), c.clone())));
            self.prims.push(Prim { path: path.clone(), name, parent, children: Vec::new(), sources, specifier, active });
            self.by_path.insert(path, index);
            match parent {
                Some(p) => self.prims[p].children.push(index),
                None => self.roots.push(index),
            }
        }
        Ok(())
    }

    /// Placing `items` items of a list, `bytes` long together, once more.
    fn list_cost(&self, items: usize, bytes: usize) -> Result<(), MeshError> {
        let what = "usd: the lists the prims compose";
        self.budget.spend(Cost::Evaluations, items, what);
        self.budget.spend(Cost::Visits, bytes, what);
        self.budget.settle()
    }

    /// The full, ordered opinion list of a prim whose namespace opinions are
    /// `base`: the arcs those opinions author, expanded in LIVRPS order.
    #[allow(clippy::too_many_arguments)]
    fn expand(
        &mut self,
        base: Vec<Source>,
        site: &Rc<str>,
        depth: usize,
        outer_selection: &Selection,
        walk: &mut Walk,
        fetch: &mut Fetch<'_>,
        parse: ParseLayer,
    ) -> Result<Vec<Source>, MeshError> {
        if base.is_empty() {
            return Ok(base);
        }
        if depth > MAX_ARC_DEPTH {
            self.warn(format!("composition arcs at {} nest deeper than {MAX_ARC_DEPTH}; the rest were skipped", short(site)));
            return Ok(base);
        }
        // Variant selections: stronger sites first, then this prim's opinions.
        let mut selection: Selection = Rc::clone(outer_selection);
        for chosen in base.iter().map(|s| &s.spec.variant_selection).filter(|chosen| !chosen.is_empty()) {
            self.list_cost(selection.len() + chosen.len(), chosen.iter().map(|(set, v)| set.len() + v.len()).sum())?;
            for (set, v) in chosen {
                if !selection.contains_key(set) {
                    Rc::make_mut(&mut selection).insert(set.clone(), v.clone());
                }
            }
        }

        // Arcs resolve in the layer stack of the opinion that authored them, so
        // list ops are composed per stack, strongest stack first.
        let mut stacks: Vec<usize> = Vec::new();
        for s in &base {
            if !stacks.contains(&s.stack) {
                stacks.push(s.stack);
            }
        }
        let groups: Vec<Vec<Source>> = stacks.iter().map(|st| base.iter().filter(|s| s.stack == *st).cloned().collect()).collect();
        type Lists<T> = fn(&PrimSpec) -> Option<&ListOp<T>>;
        let class_paths = |this: &Stage<'_>, group: &[Source], get: Lists<String>| -> Result<Vec<Rc<str>>, MeshError> {
            let mut list: Vec<&String> = Vec::new();
            for op in group.iter().rev().filter_map(|s| get(&s.spec)) {
                this.list_cost(op.lists().count() + list.len(), op.lists().map(String::len).sum())?;
                list = op.apply(&list);
            }
            Ok(list.into_iter().map(|p| Rc::from(p.as_str())).collect())
        };
        let refs_of = |this: &Stage<'_>, group: &[Source], get: Lists<Reference>| -> Result<Vec<(Reference, Source)>, MeshError> {
            // Each reference remembers the opinion that authored it: its asset
            // path is relative to that layer.
            let mut list: Vec<&Reference> = Vec::new();
            let mut owner: HashMap<<Reference as ListItem>::Key<'_>, &Source> = HashMap::new();
            for s in group.iter().rev() {
                let Some(op) = get(&s.spec) else { continue };
                this.list_cost(op.lists().count() + list.len(), op.lists().map(|r| r.asset.len() + r.prim.len()).sum())?;
                list = op.apply(&list);
                for r in &list {
                    owner.entry(r.key()).or_insert(s);
                }
            }
            // One at no time at all has no place in the stage's.
            Ok(list.into_iter().filter(|r| !r.offset.is_nan() && !r.scale.is_nan()).map(|r| (r.clone(), owner[&r.key()].clone())).collect())
        };

        // The arcs are followed strongest first (LIVRPS: inherits, variants,
        // references, payloads, specializes), so a site met again later is a
        // weaker occurrence, which `Walk::composed` skips.
        let mut out = base.clone();
        let push = |this: &mut Stage<'_>, out: &mut Vec<Source>, sources: Vec<Source>| -> bool {
            for s in sources {
                if out.len() >= MAX_SOURCES {
                    this.warn(format!("{} composes from more than {MAX_SOURCES} opinions; the weakest were ignored", short(site)));
                    return false;
                }
                out.push(s);
            }
            true
        };
        for group in &groups {
            let first = &group[0];
            for target in class_paths(self, group, |p| p.inherits.as_ref())? {
                let t = self.internal_arc(first, (first.node_offset, first.node_scale), &target, site, depth, &selection, walk, fetch, parse)?;
                if !push(self, &mut out, t) {
                    return Ok(out);
                }
            }
        }

        // Variants: for each set any opinion names, the selected variant's
        // content from every opinion that defines it.
        let mut set_names: Vec<&String> = Vec::new();
        // Of each opinion, the variants it defines, by set.
        let mut defined: Vec<HashSet<(&str, &str)>> = Vec::with_capacity(base.len());
        for s in &base {
            if let Some(op) = &s.spec.variant_set_names {
                self.list_cost(op.lists().count(), op.lists().map(String::len).sum())?;
                set_names.extend(op.apply(&[]));
            }
            let sets = &s.spec.variant_sets;
            let bytes = sets.iter().map(|(n, vs)| n.len() + vs.iter().map(String::len).sum::<usize>()).sum();
            self.list_cost(sets.iter().map(|(_, vs)| 1 + vs.len()).sum(), bytes)?;
            set_names.extend(s.spec.variant_sets.iter().map(|(n, _)| n));
            defined.push(s.spec.variant_sets.iter().flat_map(|(n, vs)| vs.iter().map(move |v| (n.as_str(), v.as_str()))).collect());
        }
        for set in distinct(set_names) {
            let Some(sel) = selection.get(set) else {
                self.warn(format!(
                    "variant set {:?} on {} has no selection, so none of its variants applies",
                    short(set),
                    short(site)
                ));
                continue;
            };
            if sel.is_empty() {
                continue;
            }
            let mut vbase = Vec::new();
            for (s, variants) in base.iter().zip(&defined) {
                if variants.contains(&(set.as_str(), sel.as_str())) {
                    let vpath: Rc<str> = format!("{}{{{}={}}}", s.path, set, sel).into();
                    self.list_cost(1, vpath.len())?;
                    if let Some(spec) = self.layers[s.layer].specs.get(&*vpath) {
                        vbase.push(Source { path: vpath, spec: spec.clone(), ..s.clone() });
                    }
                }
            }
            if vbase.is_empty() {
                self.warn(format!("variant {}={} selected on {} does not exist; nothing applied", short(set), short(sel), short(site)));
                continue;
            }
            let expanded = self.expand(vbase, site, depth + 1, &selection, walk, fetch, parse)?;
            if !push(self, &mut out, expanded) {
                return Ok(out);
            }
        }

        for (what, get) in [("reference", (|p: &PrimSpec| p.references.as_ref()) as Lists<Reference>), ("payload", |p: &PrimSpec| p.payloads.as_ref())] {
            for group in &groups {
                for (r, owner) in refs_of(self, group, get)? {
                    let t = self.reference_arc(&owner, &r, site, depth, &selection, walk, fetch, parse, what)?;
                    if !push(self, &mut out, t) {
                        return Ok(out);
                    }
                }
            }
        }
        for group in &groups {
            let first = &group[0];
            for target in class_paths(self, group, |p| p.specializes.as_ref())? {
                let t = self.internal_arc(first, (first.node_offset, first.node_scale), &target, site, depth, &selection, walk, fetch, parse)?;
                if !push(self, &mut out, t) {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    /// An inherits or specializes arc, or an internal reference: a prim of the
    /// same layer stack.
    ///
    /// `time` is the arc's mapping: the owner's node mapping, with an internal
    /// reference's authored offset composed in. The target's layers apply
    /// their own place in the stack on top (`stack_sources`).
    #[allow(clippy::too_many_arguments)]
    fn internal_arc(
        &mut self,
        owner: &Source,
        time: (f64, f64),
        target: &Rc<str>,
        site: &Rc<str>,
        depth: usize,
        selection: &Selection,
        walk: &mut Walk,
        fetch: &mut Fetch<'_>,
        parse: ParseLayer,
    ) -> Result<Vec<Source>, MeshError> {
        self.arc_cost(owner.stack, target)?;
        let key = (owner.stack, target.clone());
        if walk.chain.contains(&key) {
            self.warn(format!("a composition cycle through {} was cut at {}", short(target), short(site)));
            return Ok(Vec::new());
        }
        if !walk.composed.insert(key.clone()) {
            return Ok(Vec::new());
        }
        // It keeps a rule for each arc it is under: a chain of many has as many
        // for each.
        self.budget.hold(owner.map.rules.len() + 1, std::mem::size_of::<(Rc<str>, Rc<str>)>(), "usd: the arcs the prims compose through")?;
        let map = Rc::new(PathMap::for_arc(target, site, Some(&owner.map)));
        let base = self.stack_sources(owner.stack, target, &map, time.0, time.1);
        walk.chain.push(key);
        let r = self.expand(base, site, depth + 1, selection, walk, fetch, parse);
        walk.chain.pop();
        r
    }

    /// Following one arc to `target` in the layers of `stack`.
    fn arc_cost(&self, stack: usize, target: &str) -> Result<(), MeshError> {
        let layers = self.stacks[stack].len();
        self.budget.charge(Cost::Evaluations, ARC + layers, "usd: the arcs the prims compose through")?;
        self.budget.charge(Cost::Visits, layers * target.len(), "usd: the arcs the prims compose through")
    }

    #[allow(clippy::too_many_arguments)]
    fn reference_arc(
        &mut self,
        owner: &Source,
        r: &Reference,
        site: &Rc<str>,
        depth: usize,
        selection: &Selection,
        walk: &mut Walk,
        fetch: &mut Fetch<'_>,
        parse: ParseLayer,
        what: &str,
    ) -> Result<Vec<Source>, MeshError> {
        if r.asset.is_empty() {
            // The node mapping with the authored offset: no rate factor, and
            // not the authoring layer's own offset (primIndex.cpp#L2251-L2257).
            let time = (owner.node_offset + owner.node_scale * r.offset, owner.node_scale * r.scale);
            let target: Rc<str> = if r.prim.is_empty() {
                // An internal reference to "the default prim" of one's own stack.
                let Some(dp) = &self.facts[self.stacks[owner.stack][0].layer].default_prim else {
                    self.warn(format!("internal {what} on {} names no prim and the layer has no defaultPrim", short(site)));
                    return Ok(Vec::new());
                };
                child_path("/", dp).into()
            } else {
                r.prim.as_str().into()
            };
            return self.internal_arc(owner, time, &target, site, depth, selection, walk, fetch, parse);
        }
        self.budget.charge(Cost::Evaluations, ARC, "usd: the arcs the prims compose through")?;
        let Some(path) = resolve_asset_path(&self.layers[owner.layer].id, &r.asset) else {
            self.warn(format!("{what} {:?} on {} points outside the package; skipped", short(&r.asset), short(site)));
            return Ok(Vec::new());
        };
        if path.ends_with(".usdz") {
            self.warn(format!("{what} {path:?} on {} is a nested package, which is not read; skipped", short(site)));
            return Ok(Vec::new());
        }
        let Some(stack) = self.stack_for(&path, fetch, parse)? else {
            self.warn(format!("{what} {path:?} on {} was not supplied; its content is missing", short(site)));
            return Ok(Vec::new());
        };
        let root_layer = self.stacks[stack][0].layer;
        let target: Rc<str> = if r.prim.is_empty() {
            match &self.facts[root_layer].default_prim {
                Some(dp) => child_path("/", dp).into(),
                None => {
                    self.warn(format!("{what} {path:?} names no prim and that layer has no defaultPrim; skipped"));
                    return Ok(Vec::new());
                }
            }
        } else {
            r.prim.as_str().into()
        };
        self.arc_cost(stack, &target)?;
        let key = (stack, target.clone());
        if walk.chain.contains(&key) {
            self.warn(format!("a composition cycle through {path:?} was cut at {}", short(site)));
            return Ok(Vec::new());
        }
        if !walk.composed.insert(key.clone()) {
            return Ok(Vec::new());
        }
        // The referenced layer's time codes are scaled by the rate of the
        // layer that authors the arc over its own, under that layer's mapping
        // (`owner`): usd/pcp/primIndex.cpp#L2381-L2395, srcLayer per
        // usd/pcp/composeSite.cpp#L128-L132. The stage root's rate was used,
        // which played a reference authored in a 48 tcps layer, to another,
        // twice as fast under a 24 tcps root.
        let ratio = self.facts[owner.layer].rate / self.facts[root_layer].rate;
        let map = Rc::new(PathMap::for_arc(&target, site, None));
        let offset = owner.offset + owner.scale * r.offset;
        let scale = owner.scale * r.scale * ratio;
        let base = self.stack_sources(stack, &target, &map, offset, scale);
        if base.is_empty() {
            self.warn(format!("{what} target {} in {path:?} does not exist; skipped", short(&target)));
            return Ok(Vec::new());
        }
        walk.chain.push(key);
        let out = self.expand(base, site, depth + 1, selection, walk, fetch, parse);
        walk.chain.pop();
        out
    }

    // ── queries ─────────────────────────────────────────────────────────────
    //
    // Asked from closures and in chains, where a refusal has nowhere to go:
    // one is kept by the budget (`Budget::spend`), and the reader settles it
    // before it trusts what it read.

    pub fn find(&self, path: &str) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    /// The opinions prim `p` composes from, strongest first, to ask each for
    /// `name`.
    pub fn opinions(&self, p: usize, name: &str) -> &[Source] {
        let sources = self.prims.get(p).map_or(&[][..], |prim| &prim.sources);
        // A name found among a spec's properties costs what a few values do,
        // and one longer than a tool gives the words it is hashed by.
        if self.budget.spend(Cost::Visits, (4 + name.len() / 64 * 8) * (1 + sources.len()), "usd: the attributes of the prims") {
            sources
        } else {
            &[]
        }
    }

    /// The composed attribute `name` of prim `p`.
    pub fn attr(&self, p: usize, name: &str) -> Option<Attr<'_>> {
        let mut out = Attr::default();
        let mut found = false;
        let mut value_decided = false;
        let mut conns: Vec<(&ListOp<String>, &Source)> = Vec::new();
        for s in self.opinions(p, name) {
            let Some(a) = s.spec.attr(name) else { continue };
            found = true;
            if out.type_name.is_empty() {
                out.type_name = &a.type_name;
            }
            if out.interpolation.is_none() {
                out.interpolation = a.interpolation.as_deref();
            }
            if out.element_size.is_none() {
                out.element_size = a.element_size;
            }
            if out.default.is_none() {
                if let Some(d) = &a.default {
                    out.default = Some(d);
                    if !value_decided {
                        out.layer = s.layer;
                    }
                }
            }
            if !value_decided {
                if let Some(samples) = &a.samples {
                    if !self.budget.spend(Cost::Visits, samples.len(), "usd: the time samples of the prims") {
                        return None;
                    }
                    out.samples = samples.iter().map(|(t, v)| (s.offset + s.scale * t, v)).collect();
                    out.layer = s.layer;
                    value_decided = true;
                } else if a.default.is_some() {
                    // The strongest opinion is a default: weaker samples are
                    // overridden.
                    value_decided = true;
                }
            }
            if let Some(c) = &a.connections {
                conns.push((c, s));
            }
        }
        if !found {
            return None;
        }
        out.samples.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        out.samples.dedup_by(|a, b| a.0 == b.0);
        out.connections = self.compose_targets(&conns);
        Some(out)
    }

    /// The composed targets of relationship `name` on prim `p`, as stage paths.
    pub fn rel(&self, p: usize, name: &str) -> Vec<String> {
        let mut ops: Vec<(&ListOp<String>, &Source)> = Vec::new();
        for s in self.opinions(p, name) {
            if let Some(Prop::Rel(RelSpec { targets: Some(t) })) = s.spec.prop(name) {
                ops.push((t, s));
            }
        }
        self.compose_targets(&ops)
    }

    /// Path list ops composed weakest-first, each target translated through
    /// the map of the opinion that authored it. Targets that have no place in
    /// the stage (outside an external reference's target) are dropped, as Pcp
    /// drops them.
    fn compose_targets(&self, ops: &[(&ListOp<String>, &Source)]) -> Vec<String> {
        let items: usize = ops.iter().map(|(op, _)| op.lists().count()).sum();
        let bytes = ops.iter().map(|(op, s)| op.lists().map(|p| p.len() + s.map.longest() + s.map.rules.len()).sum::<usize>()).sum();
        // The strongest op places every item of the weaker ones again.
        if self.list_cost(items * ops.len(), bytes).is_err() {
            return Vec::new();
        }
        let mapped: Vec<ListOp<String>> = ops.iter().map(|(op, s)| op.mapped(|p| s.map.apply(p))).collect();
        let mut list: Vec<&String> = Vec::new();
        for op in mapped.iter().rev() {
            list = op.apply(&list);
        }
        list.into_iter().cloned().collect()
    }

    /// Property names of prim `p` across every opinion, strongest first.
    pub fn prop_names(&self, p: usize) -> Vec<&str> {
        let sources = self.opinions(p, "");
        if !self.budget.spend(Cost::Visits, sources.iter().map(|s| s.spec.props.names_cost()).sum(), "usd: the attributes of the prims") {
            return Vec::new();
        }
        distinct(sources.iter().flat_map(|s| &s.spec.props).map(|(n, _)| n)).into_iter().map(String::as_str).collect()
    }

    /// Entry `key` of the strongest `customData` of prim `p` that has one.
    pub fn custom(&self, p: usize, key: &str) -> Option<&Value> {
        self.opinions(p, key).iter().find_map(|s| {
            let data = s.spec.custom_data.as_ref()?;
            let pay = |entries: usize| self.budget.spend(Cost::Visits, entries, "usd: the custom data of the prims").then_some(());
            pay(data.len())?;
            let value = data.iter().find(|(k, _)| k == key).map(|(_, v)| v)?;
            // Whoever asks for a dictionary looks through it.
            pay(value.dict().map_or(0, |d| d.len()))?;
            Some(value)
        })
    }

    /// The package path of an asset authored in layer `layer`.
    pub fn resolve_asset(&self, layer: usize, asset: &str) -> Option<String> {
        let base = &self.layers.get(layer)?.id;
        resolve_asset_path(base, asset)
    }

    /// Layer metadata of the root layer.
    pub fn meta(&self, key: &str) -> Option<&Value> {
        self.layers[0].meta(key)
    }
}

/// Each of `names` once, where it is first met.
fn distinct<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<&'a String> {
    let mut met = HashSet::new();
    names.into_iter().filter(|n| met.insert(n.as_str())).collect()
}

/// Resolve an asset path authored in the layer at `base` to a package path.
///
/// USD's anchored (`./x`, `../x`) and search-path (`x`) forms both resolve
/// relative to the authoring layer here — the package is the only search path a
/// converter has. Absolute paths, URLs and anything that climbs out of the
/// package are refused, which is the same boundary `package::normalize_relative`
/// draws for every other container.
pub fn resolve_asset_path(base: &str, asset: &str) -> Option<String> {
    let a = asset.trim();
    if a.is_empty() || a.contains("<UDIM>") {
        return None;
    }
    package::resolve_relative(base, a)
}

/// A bounded quote of something from the file, for messages.
pub fn short(s: &str) -> std::borrow::Cow<'_, str> {
    super::names::clip(s, 120)
}

/// What a string kept from a layer costs beside its text: its place in a list,
/// and its own allocation.
pub const TEXT: usize = std::mem::size_of::<String>() + 16;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_ops_follow_sdf_order() {
        let weak = ["a", "b", "c"].map(str::to_string);
        let op = ListOp {
            prepend: vec!["c".to_string(), "x".to_string()],
            append: vec!["a".to_string()],
            delete: vec!["b".to_string()],
            ..Default::default()
        };
        let weak: Vec<&String> = weak.iter().collect();
        assert_eq!(op.apply(&weak), ["c", "x", "a"]);
        assert_eq!(ListOp::explicit(vec!["z".to_string(), "z".to_string()]).apply(&weak), ["z"]);
    }

    #[test]
    fn paths_compose_in_sdf_syntax() {
        assert_eq!(child_path("/", "A"), "/A");
        assert_eq!(child_path("/A", "B"), "/A/B");
        assert_eq!(child_path("/A{v=x}", "B"), "/A{v=x}B");
        assert_eq!(split_property("/A/B.inputs:file"), Some(("/A/B", "inputs:file")));
        assert_eq!(split_property("/A{v=x}B.size"), Some(("/A{v=x}B", "size")));
        assert_eq!(absolutize("/A/B", "../M").as_deref(), Some("/A/M"));
        assert_eq!(absolutize("/A/B", "Sh.outputs:rgb").as_deref(), Some("/A/B/Sh.outputs:rgb"));
        assert_eq!(absolutize("/A", "../../x"), None);
    }

    #[test]
    fn path_maps_translate_by_longest_prefix() {
        let m = PathMap::for_arc(&"/Geometry".into(), &"/Root/Box".into(), None);
        assert_eq!(m.apply("/Geometry/Mesh").as_deref(), Some("/Root/Box/Mesh"));
        assert_eq!(m.apply("/Geometry.size").as_deref(), Some("/Root/Box.size"));
        assert_eq!(m.apply("/Other"), None, "an external layer's other prims have no stage location");
        let inner = PathMap::for_arc(&"/Proto".into(), &"/Inst".into(), Some(&PathMap::identity()));
        assert_eq!(inner.apply("/Materials/M").as_deref(), Some("/Materials/M"));
        assert_eq!(inner.apply("/Proto/Child").as_deref(), Some("/Inst/Child"));
        assert_eq!(inner.apply("/ProtoX").as_deref(), Some("/ProtoX"), "a prefix must end at a path boundary");
    }

    /// `text` parsed and composed within `budget`, with nothing beside it.
    fn stage<'b>(text: &str, budget: &'b Budget) -> Result<Stage<'b>, MeshError> {
        let root = super::super::usda::parse(text.as_bytes(), "t.usda", budget)?;
        Stage::compose(root, &mut |_| None, super::super::usda::parse, budget)
    }

    /// Sdf's order of operations, spelled out on lists: delete, add, prepend,
    /// append (`SdfListOp::ApplyOperations`), each item listed once.
    fn applied_one_by_one<'a>(op: &'a ListOp<String>, weaker: &[&'a String]) -> Vec<&'a String> {
        let mut out: Vec<&String> = weaker.iter().copied().filter(|x| !op.delete.contains(x)).collect();
        for a in &op.add {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        let first = |items: &'a [String]| items.iter().enumerate().filter(|(i, x)| !items[..*i].contains(x)).map(|(_, x)| x).collect::<Vec<_>>();
        let front = first(&op.prepend);
        out.retain(|x| !front.contains(x));
        out.splice(0..0, front);
        let back = first(&op.append);
        out.retain(|x| !back.contains(x));
        out.extend(back);
        out
    }

    /// A list op is applied through sets, a step an item, and gives
    /// what applying it one item at a time gives, whatever its lists share.
    #[test]
    fn a_list_op_puts_every_item_where_sdf_does() {
        // Every list of up to two of three names.
        let names = ["a", "b", "c"].map(str::to_string);
        let mut lists: Vec<Vec<String>> = vec![Vec::new()];
        for x in &names {
            lists.push(vec![x.clone()]);
            lists.extend(names.iter().map(|y| vec![x.clone(), y.clone()]));
        }
        let weaker: Vec<&String> = names.iter().collect();
        for delete in &lists {
            for add in &lists {
                for prepend in &lists {
                    for append in &lists {
                        let op = ListOp { explicit: None, add: add.clone(), prepend: prepend.clone(), append: append.clone(), delete: delete.clone() };
                        assert_eq!(op.apply(&weaker[..2]), applied_one_by_one(&op, &weaker[..2]), "{op:?}");
                    }
                }
            }
        }
    }

    /// A prim's properties are found by name, stay in authored order and can
    /// be put in another, whether there are few of them (scanned) or many
    /// (indexed).
    #[test]
    fn properties_are_found_by_name_however_many_there_are() {
        for count in [3, Props::SCANNED - 1, Props::SCANNED, 200] {
            let names: Vec<String> = (0..count).map(|i| format!("p{i}")).collect();
            let mut props = Props::default();
            for n in &names {
                props.entry(n, || Prop::Rel(RelSpec::default()));
            }
            let mut sorted = names.clone();
            sorted.reverse();
            for order in [&names, &sorted] {
                props.sort_as(order);
                assert!(props.iter().map(|(n, _)| n).eq(order), "{count}");
                for n in &names {
                    // Asked for again, it is the one that is there.
                    assert!(matches!(props.entry(n, || panic!("{n} is there")), Prop::Rel(_)));
                    assert_eq!(props.at(n), order.iter().position(|o| o == n), "{count}: {n}");
                }
                assert!(props.get("p").is_none() && props.get("p200").is_none());
            }
        }
    }

    /// What a prim composes through is paid for by every prim that
    /// does, before it is followed: a list by its items, an arc by itself. One
    /// prim with a long list and ten thousand that reference it took half an
    /// hour.
    #[test]
    fn every_prim_that_composes_a_list_is_charged_its_items() {
        let listed: Vec<String> = (0..100).map(|i| format!("</_none{i}>")).collect();
        let text = |prims: usize| {
            let refs: String = (0..prims).map(|i| format!("def \"p{i}\" (references = </A>) {{}}\n")).collect();
            format!("#usda 1.0\nover \"A\" (inherits = [{}]) {{}}\n{refs}", listed.join(", "))
        };
        let spent = |prims: usize| {
            let budget = Budget::default();
            assert_eq!(stage(&text(prims), &budget).unwrap().prims.len(), prims + 1);
            budget.spent(Cost::Evaluations)
        };
        let each = (spent(20) - spent(10)) / 10;
        assert!(each >= 100 + 101 * ARC, "a prim that composes 100 inherits through a reference was charged {each}");
        let e = stage(&text(20), &Budget::default().capped(Cost::Evaluations, 10 * each)).map(|s| s.prims.len()).unwrap_err();
        assert!(matches!(&e, MeshError::Unsupported(m) if m.contains("evaluations")), "{e:?}");
    }

    /// Prims that share a spec share its type's name, however long
    /// it is: one text, not one for each.
    #[test]
    fn prims_of_one_spec_share_its_types_name() {
        let refs: String = (0..3).map(|i| format!("def \"p{i}\" (references = </A>) {{}}\n")).collect();
        let budget = Budget::default();
        let stage = stage(&format!("#usda 1.0\nclass Sometype \"A\" {{}}\n{refs}"), &budget).unwrap();
        let names: Vec<(&str, *const u8)> = stage.prims.iter().map(|p| (p.type_name(), p.type_name().as_ptr())).collect();
        assert_eq!(names.len(), 4);
        assert!(names.iter().all(|n| *n == names[0]) && names[0].0 == "Sometype", "{names:?}");
    }

    /// A message quotes a bounded part of what a layer names, and
    /// the names a prim's variants go by are paid for by each prim that looks
    /// through them.
    #[test]
    fn a_variant_sets_name_is_quoted_short_and_paid_for_by_each_prim() {
        let set = "s".repeat(50_000);
        let text = |prims: usize| {
            let refs: String = (0..prims).map(|i| format!("def \"p{i}\" (references = </A>) {{}}\n")).collect();
            format!("#usda 1.0\nover \"A\" {{\n variantSet \"{set}\" = {{ \"v\" {{}} }}\n}}\n{refs}")
        };
        let budget = Budget::default();
        let r = stage(&text(3), &budget).unwrap();
        assert_eq!(r.warnings.iter().filter(|w| w.contains("has no selection")).count(), 4, "one a prim");
        let longest = r.warnings.iter().map(String::len).max().unwrap();
        assert!(longest < 500, "a message of {longest} bytes");
        let visits = |prims: usize| {
            let budget = Budget::default();
            stage(&text(prims), &budget).unwrap();
            budget.spent(Cost::Visits)
        };
        let each = (visits(20) - visits(10)) / 10;
        assert!(each >= set.len(), "a prim that composes a variant set is charged {each}, and its name is {} long", set.len());
    }

    /// To look for a property by name costs the name's length, and
    /// to list them the length of all their names, for every prim that does.
    #[test]
    fn a_question_is_paid_for_by_the_length_of_the_names_it_goes_through() {
        let text = |name: &str| format!("#usda 1.0\ndef \"A\" {{\n float {name} = 1\n}}\n");
        let cost = |name: &str, ask: &dyn Fn(&Stage)| {
            let budget = Budget::default();
            let stage = stage(&text(name), &budget).unwrap();
            let before = budget.spent(Cost::Visits);
            ask(&stage);
            budget.spent(Cost::Visits) - before
        };
        let long = "n".repeat(80_000);
        let lists = |s: &Stage| assert_eq!(s.prop_names(0).len(), 1);
        assert!(cost(&long, &lists) >= cost("n", &lists) + long.len() / 8, "{}", cost(&long, &lists));
        let looks = |name: &str| cost(name, &|s: &Stage| assert!(s.attr(0, name).is_some()));
        assert!(looks(&long) >= looks("n") + long.len() / 8, "{}", looks(&long));
        assert_eq!(looks("points"), looks("x"), "a name of a tool's own costs what any does");
    }

    /// A layer that is not there is asked for once, not by each prim that
    /// references it.
    #[test]
    fn a_missing_layer_is_asked_for_once() {
        let budget = Budget::default();
        let refs: String = (0..5).map(|i| format!("def \"p{i}\" (references = @gone.usda@) {{}}\n")).collect();
        let root = super::super::usda::parse(format!("#usda 1.0\n{refs}").as_bytes(), "t.usda", &budget).unwrap();
        let mut asked = Vec::new();
        let mut fetch = |path: &str| {
            asked.push(path.to_string());
            None
        };
        let stage = Stage::compose(root, &mut fetch, super::super::usda::parse, &budget).unwrap();
        assert_eq!(stage.warnings.iter().filter(|w| w.contains("was not supplied")).count(), 5, "{:?}", stage.warnings);
        assert_eq!(asked, ["gone.usda"]);
    }

    /// Whoever asks for a dictionary of a prim's custom data looks through it,
    /// and prims may share one of any length: each asking is paid for.
    #[test]
    fn a_dictionary_is_paid_for_each_time_it_is_asked_for() {
        let entries: String = (0..1_000).map(|i| format!("int e{i} = 1\n")).collect();
        let budget = Budget::default();
        let s = stage(&format!("#usda 1.0\ndef \"A\" (customData = {{ dictionary litegen = {{ {entries} }} }}) {{}}\n"), &budget).unwrap();
        let before = budget.spent(Cost::Visits);
        assert!((0..3).all(|_| s.custom(0, "litegen").is_some()));
        assert!(budget.spent(Cost::Visits) - before >= 3 * 1_000, "{}", budget.spent(Cost::Visits) - before);
    }

    /// The prims still to compose count as the ones composed do. Here each
    /// first child has the thousand children its parent has, so they wait a
    /// thousand a level, under a path that has room for thousands of levels.
    #[test]
    fn children_still_to_come_count_as_prims() {
        let children: String = (1..1000).map(|i| format!("def \"c{i}\" {{}}\n")).collect();
        let text = format!("#usda 1.0\ndef \"A\" {{\ndef \"c0\" (references = </A>) {{}}\n{children}}}\n");
        let e = stage(&text, &Budget::default()).map(|s| s.prims.len()).unwrap_err();
        assert!(matches!(&e, MeshError::Unsupported(m) if m.contains("more than 400000 prims")), "{e:?}");
    }

    /// They are charged where they wait, too: a level's children stay while the
    /// first one's are gone through, and theirs. Here ten a level wait, until a
    /// path would be too long.
    #[test]
    fn the_names_of_children_still_to_come_are_charged() {
        let spent = |letters: usize| {
            let children: String = (0..10).map(|i| format!("def \"{}{i}\" {{}}\n", "n".repeat(letters))).collect();
            let budget = Budget::default();
            let e = stage(&format!("#usda 1.0\ndef \"A\" {{\ndef \"c\" (references = </A>) {{}}\n{children}}}\n"), &budget).map(|_| ()).unwrap_err();
            assert!(matches!(&e, MeshError::Malformed(m) if m.contains("longer than any real hierarchy")), "{e:?}");
            budget.spent(Cost::Memory)
        };
        let (few, many) = (spent(1), spent(101));
        let levels = MAX_PATH_LEN / 2 - 1;
        assert!(many - few >= levels * 10 * 100, "{few}, then {many}, {levels} levels down");
    }

    /// An arc under others keeps their rules beside its own, so one far down a
    /// chain is charged for as many as it is far.
    #[test]
    fn an_arc_is_charged_for_the_rules_of_the_arcs_it_is_under() {
        let beside_the_prims = |links: usize| {
            let chain: String = (0..links).map(|i| format!("def \"P{i}\" {{\ndef \"c\" (references = </P{}>) {{}}\n}}\n", i + 1)).collect();
            let budget = Budget::default();
            let s = stage(&format!("#usda 1.0\n{chain}def \"P{links}\" {{}}\n"), &budget).unwrap();
            let sources = || s.prims.iter().flat_map(|p| &p.sources);
            let maps: std::collections::HashMap<_, _> = sources().map(|x| (Rc::as_ptr(&x.map), x.map.rules.len())).collect();
            let prims: usize = s.prims.iter().map(|p| std::mem::size_of::<Prim>() + 64 + p.path.len() + p.name.len()).sum();
            let opinions: usize = sources().map(|x| std::mem::size_of::<Source>() + x.path.len()).sum();
            (budget.spent(Cost::Memory) - prims - opinions, maps.values().sum::<usize>())
        };
        let ((few, few_rules), (many, many_rules)) = (beside_the_prims(10), beside_the_prims(40));
        assert!(many_rules > 10_000, "{many_rules}");
        let taken = (many_rules - few_rules) * std::mem::size_of::<(Rc<str>, Rc<str>)>();
        assert!(many - few >= taken, "{} for rules of {taken} bytes", many - few);
    }

    /// A relative path is resolved against the end of its anchor alone, so a
    /// long anchor costs its targets nothing but its own length.
    #[test]
    fn a_relative_path_climbs_from_the_end_of_its_anchor() {
        for (anchor, path, want) in [
            ("/A/B", "./C", Some("/A/B/C")),
            ("/A/B", ".", Some("/A/B")),
            ("/A/B", "..", Some("/A")),
            ("/A/B", "../..", Some("/")),
            ("/A/B", "../../C", Some("/C")),
            ("/A/B", "../../..", None),
            ("/A", ".size", Some("/A.size")),
            ("/", "C", Some("/C")),
            ("/", "../C", None),
            ("/A{v=x}B", "C", Some("/A{v=x}B/C")),
        ] {
            assert_eq!(absolutize(anchor, path).as_deref(), want, "{path} at {anchor}");
        }
    }
}

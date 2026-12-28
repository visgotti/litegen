//! How the memory litegen may use is shared out (`docs/gateway-settings.md`,
//! "Memory"). What the operator leaves unset is made to fit the machine: a
//! quarter of it is for what requests hold, half for the work that takes much
//! for a moment, and the decode of a compressed mesh, the most a small file can
//! ask for, takes two fifths at most.

use super::{AppConfig, DracoConfig};
use crate::util::machine::Memory;

/// The unit of the settings that say `_mb`.
const MB: u64 = 1_000_000;

/// How many times a picture in a request's body is held while its vendor's
/// request is written: in the body, once more as the request's own, and twice
/// for what the vendor is sent (`util::room::Room::copy`).
const TIMES_HELD: u64 = 4;

/// The least `backpressure.memory_mb` may be: a whole body in every pool takes
/// 96, and nobody's machine is so small that the difference matters.
pub(super) const MIN_MEMORY_MB: u64 = 100;
/// The most it may be, a terabyte.
pub(super) const MAX_MEMORY_MB: u64 = 1_000_000;

/// The memory of each of the pools requests are held in, in bytes. Together
/// they have `backpressure.memory_mb`, shared out by what one request may
/// bring to each; without it, room for what `backpressure.max_in_flight` of
/// them bring. A pool that isn't in use has none, and each of the others holds
/// one whole body at least, or none could ever be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestMemory {
    /// The API's request bodies, the files they name, and the copies that
    /// their vendors are sent of pictures.
    pub api: u64,
    /// The answers that can be asked for again, such as long lists, and that
    /// their callers have yet to read. (`api::unread` lets the others have more.)
    pub answers: u64,
    /// MCP's messages, and the files MCP reads itself.
    pub mcp: u64,
    /// The bodies hooks are shown, with what the API holds for a request
    /// without hooks.
    pub hooks: u64,
}

impl RequestMemory {
    pub fn of(config: &AppConfig) -> Self {
        let (body, request) = (Self::of_one_body(config), Self::of_one_request(config));
        let share = |pool: fn(&Self) -> u64| match config.backpressure.memory_mb {
            Some(mb) => {
                let share = u128::from(mb) * u128::from(MB) * u128::from(pool(&request)) / u128::from(request.in_all());
                u64::try_from(share).unwrap_or(u64::MAX).max(pool(&body))
            }
            None => pool(&request).saturating_mul(config.backpressure.max_in_flight.max(1) as u64),
        };
        Self { api: share(|m| m.api), answers: share(|m| m.answers), mcp: share(|m| m.mcp), hooks: share(|m| m.hooks) }
    }

    /// What one request may bring to each pool: its body, and the copies of a
    /// picture in it. An agent's picture goes on to its vendor through the API,
    /// which holds those.
    fn of_one_request(config: &AppConfig) -> Self {
        let body = Self::of_one_body(config);
        Self { api: TIMES_HELD * body.api, hooks: TIMES_HELD * body.hooks, ..body }
    }

    /// One whole body for each pool that is in use.
    fn of_one_body(config: &AppConfig) -> Self {
        let body = crate::api::middleware::body::MAX_GENERATION_BODY as u64;
        Self {
            api: body,
            // The largest are images inline, as the largest bodies are.
            answers: body,
            mcp: if config.mcp.enabled { crate::mcp::MAX_BODY_BYTES as u64 } else { 0 },
            hooks: if config.hooks.is_empty() { 0 } else { crate::hooks::MAX_BODY_BYTES as u64 },
        }
    }

    /// All of them together.
    pub fn in_all(&self) -> u64 {
        [self.answers, self.mcp, self.hooks].into_iter().fold(self.api, u64::saturating_add)
    }
}

/// What a start says of its memory, once: how much there is, and what litegen
/// made of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fitted {
    memory: Option<Memory>,
    requests: u64,
    /// What heavy work may take together (`util::heavy`), where that is known.
    pub heavy_work: Option<u64>,
    /// What a Draco primitive may decode to, in MB, if any is decoded.
    decoded_mb: Option<u64>,
}

impl AppConfig {
    /// Fit what the operator left unset to a machine that lets this process
    /// have so much `memory`. Nothing is ever more than it would be with
    /// memory to spare, or where it isn't known how much there is.
    pub fn fit_to(&mut self, memory: Option<Memory>) -> Fitted {
        if let Some(memory) = memory {
            let quarter = memory.bytes / 4;
            if self.backpressure.memory_mb.is_none() && quarter < RequestMemory::of(self).in_all() {
                self.backpressure.memory_mb = Some(quarter / MB);
            }
            self.mesh.draco.fit_to(memory);
        }
        let draco = self.mesh.draco.options();
        Fitted {
            memory,
            requests: RequestMemory::of(self).in_all(),
            heavy_work: memory.map(|memory| memory.bytes / 2),
            decoded_mb: draco.enabled.then_some(draco.max_decoded_bytes as u64 / MB),
        }
    }
}

impl DracoConfig {
    /// Hold a decode to two fifths of the `memory`, unless the operator said
    /// how much a primitive may decode to.
    fn fit_to(&mut self, memory: Memory) {
        let default = self.options();
        let one_mb = crate::mesh::DracoOptions { max_decoded_bytes: MB as usize, ..default }.most_memory() as u64;
        let fits = memory.bytes / 5 * 2 / one_mb;
        if self.max_decoded_mb.is_none() && fits < default.max_decoded_bytes as u64 / MB {
            self.max_decoded_mb = Some(fits.max(1) as u32);
        }
    }
}

impl std::fmt::Display for Fitted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mb = |bytes: u64| bytes.saturating_add(MB / 2) / MB;
        match self.memory {
            Some(memory) => write!(f, "memory: litegen may use {} MB, {}", mb(memory.bytes), memory.held_by)?,
            None => f.write_str("memory: litegen can't tell how much it may use, so its limits are those of a large machine")?,
        }
        write!(f, ". Requests may hold {} MB of it together (backpressure.memory_mb)", mb(self.requests))?;
        if let Some(bytes) = self.heavy_work {
            write!(f, ", and work on pictures and 3D files {} MB", mb(bytes))?;
        }
        match self.decoded_mb {
            Some(mb) => write!(f, ". A Draco-compressed primitive may decode to {mb} MB (mesh.draco.max_decoded_mb)"),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::machine::HeldBy;

    const MIB: u64 = 1024 * 1024;

    fn machine(bytes: u64) -> Option<Memory> {
        Some(Memory { bytes, held_by: HeldBy::Machine })
    }

    /// A config with MCP on or off, and with hooks or none.
    fn config(mcp: bool, hooks: bool) -> AppConfig {
        let mut config = AppConfig::default();
        config.mcp.enabled = mcp;
        if hooks {
            config.hooks = vec![serde_json::from_value(serde_json::json!({ "path": "a.py" })).unwrap()];
        }
        config
    }

    /// Without a word on memory the pools hold what so many requests may
    /// bring, whatever else is on.
    #[test]
    fn unset_the_pools_hold_what_the_requests_that_may_run_bring() {
        let mut config = config(true, true);
        assert_eq!(RequestMemory::of(&config), RequestMemory { api: 6400 * MIB, answers: 1600 * MIB, mcp: 1024 * MIB, hooks: 6400 * MIB });
        config.backpressure.max_in_flight = 1;
        assert_eq!(RequestMemory::of(&config), RequestMemory { api: 100 * MIB, answers: 25 * MIB, mcp: 16 * MIB, hooks: 100 * MIB });
    }

    /// A given amount is shared among the pools in use, in the proportions
    /// they have without one.
    #[test]
    fn a_given_amount_is_shared_out_in_the_same_proportions() {
        for (mcp, hooks, in_use) in [(true, true, [100.0, 25.0, 16.0, 100.0]), (true, false, [100.0, 25.0, 16.0, 0.0]), (false, false, [100.0, 25.0, 0.0, 0.0])]
        {
            let mut config = config(mcp, hooks);
            config.backpressure.memory_mb = Some(1000);
            let RequestMemory { api, answers, mcp, hooks } = RequestMemory::of(&config);
            let parts: f64 = in_use.iter().sum();
            for (pool, part) in [api, answers, mcp, hooks].into_iter().zip(in_use) {
                let share = 1000.0 * MB as f64 * part / parts;
                assert!((pool as f64 - share).abs() < 2.0, "{pool} for {share} of 1000 MB");
            }
            assert!(RequestMemory::of(&config).in_all() <= 1000 * MB);
        }
        // Taken as it is, however many requests may run.
        let mut large = config(false, false);
        (large.backpressure.max_in_flight, large.backpressure.memory_mb) = (1, Some(MAX_MEMORY_MB));
        let left_over = MAX_MEMORY_MB * MB - RequestMemory::of(&large).in_all();
        assert!(left_over < 4, "each part is a whole number of bytes: {left_over}");
    }

    /// However little there is, each pool holds one whole body: with less, no
    /// large one could ever be read.
    #[test]
    fn every_pool_holds_one_whole_body() {
        let mut config = config(true, true);
        config.backpressure.memory_mb = Some(1);
        let least = RequestMemory { api: 25 * MIB, answers: 25 * MIB, mcp: 16 * MIB, hooks: 25 * MIB };
        assert_eq!(RequestMemory::of(&config), least);
        assert!(least.in_all() <= MIN_MEMORY_MB * MB, "the least an operator may set holds them all: {}", least.in_all());
    }

    /// Unset, a quarter of the memory is for requests, and never more than
    /// they have on a machine with plenty.
    #[test]
    fn unset_it_is_a_quarter_of_the_memory_and_never_more_than_with_plenty() {
        let given = |memory: Option<Memory>, set: Option<u64>| {
            let mut config = config(true, false);
            config.backpressure.memory_mb = set;
            config.fit_to(memory);
            config.backpressure.memory_mb
        };
        assert_eq!(given(machine(2_000 * MB), None), Some(500));
        assert_eq!(given(machine(8_000 * MB), None), Some(2_000));
        assert_eq!(given(machine(32_000 * MB), None), Some(8_000));
        assert_eq!(given(machine(38_000 * MB), None), None, "64 requests bring 9462 MB, and a quarter is more");
        assert_eq!(given(None, None), None, "nobody knows how much there is");
        for memory in [machine(500 * MB), machine(64_000 * MB), None] {
            assert_eq!(given(memory, Some(700)), Some(700), "what the operator says stands");
        }
        // As many requests as may run bring less: that is enough for them.
        let mut few = config(true, false);
        few.backpressure.max_in_flight = 3;
        few.fit_to(machine(2_000 * MB));
        assert_eq!((few.backpressure.memory_mb, RequestMemory::of(&few).in_all()), (None, 3 * 141 * MIB));
        // How many may run is the operator's, whatever the memory.
        let mut small = AppConfig::default();
        small.fit_to(machine(500 * MB));
        assert_eq!(small.backpressure.max_in_flight, 64);
    }

    /// What a Draco primitive may decode to follows the memory where the
    /// operator doesn't say, and is what it always was from 8 GB up: a decode
    /// then takes two fifths of the memory at most.
    #[test]
    fn a_draco_decode_fits_the_machine() {
        let decoded_mb = |memory: Option<Memory>, set: serde_json::Value| {
            let mut config = AppConfig { mesh: crate::config::MeshConfig { draco: serde_json::from_value(set).unwrap() }, ..Default::default() };
            config.fit_to(memory);
            config.mesh.draco.max_decoded_mb
        };
        let unset = || serde_json::json!({});
        // As clouds sell them: a little less than the name says is there.
        for (memory, fits) in [(490 * MB, 1), (1_010 * MB, 3), (2_062 * MB, 6), (4_100 * MB, 12)] {
            assert_eq!(decoded_mb(machine(memory), unset()), Some(fits), "at {} MB", memory / MB);
        }
        for memory in [machine(8_000 * MB), machine(64_000 * MB), None] {
            assert_eq!(decoded_mb(memory, unset()), None, "{memory:?}");
        }
        assert_eq!(decoded_mb(machine(2_062 * MB), serde_json::json!({ "max_decoded_mb": 48 })), Some(48), "what the operator says stands");
        // With fewer faces a point let through, more may be decoded.
        assert_eq!(decoded_mb(machine(2_062 * MB), serde_json::json!({ "max_faces_per_point": 3 })), Some(9));
        assert_eq!(decoded_mb(machine(100 * MB), serde_json::json!({ "max_faces_per_point": 64 })), Some(1), "never nothing");
        let mut config = AppConfig::default();
        config.fit_to(machine(2_062 * MB));
        let takes = config.mesh.draco.options().most_memory() as f64 / (2_062 * MB) as f64;
        assert!((0.3..=0.4).contains(&takes), "{takes} of the memory");
        // Vendors' own files are far from it: this one is read on the smallest.
        config = AppConfig::default();
        config.fit_to(machine(490 * MB));
        let read = crate::mesh::ReadOptions { draco: config.mesh.draco.options(), ..Default::default() };
        let vendors = include_bytes!("../providers/model3d/mock_data/skinned.draco.glb");
        assert!(crate::mesh::read_scene_with(vendors, crate::mesh::MeshFormat::Glb, &crate::mesh::NoSidecars, read).is_ok());
    }

    /// Half of the memory is for the work that takes much of it for a moment;
    /// where nobody knows how much there is, only the cores say.
    #[test]
    fn heavy_work_has_half_the_memory() {
        let heavy = |memory| AppConfig::default().fit_to(memory).heavy_work;
        assert_eq!(heavy(machine(2_000 * MB)), Some(1_000 * MB));
        assert_eq!(heavy(machine(64_000 * MB)), Some(32_000 * MB));
        assert_eq!(heavy(None), None);
    }

    /// The start says what was chosen, and from what.
    #[test]
    fn a_start_says_what_it_chose_and_from_what() {
        let said = |memory: Option<Memory>| AppConfig::default().fit_to(memory).to_string();
        let container = Some(Memory { bytes: 2_147_483_648, held_by: HeldBy::ControlGroup });
        assert_eq!(
            said(container),
            "memory: litegen may use 2147 MB, the limit of its container or control group. Requests may hold 536 MB of it together (backpressure.memory_mb), \
             and work on pictures and 3D files 1074 MB. \
             A Draco-compressed primitive may decode to 6 MB (mesh.draco.max_decoded_mb)"
        );
        assert!(said(machine(64_000 * MB)).contains("64000 MB, what the machine has. Requests may hold 9462 MB"), "{}", said(machine(64_000 * MB)));
        let unknown = said(None);
        assert!(unknown.contains("can't tell") && unknown.contains("9462 MB"), "{unknown}");
    }
}

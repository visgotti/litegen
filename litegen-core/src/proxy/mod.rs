pub mod aws_sts;
pub mod cache;
pub mod circuit_breaker;
pub mod delivery_lease;
pub mod image_edit;
pub mod key_rests;
pub mod materializer;
#[cfg(test)]
mod materializer_tests;
pub mod model3d_convert;
pub mod model3d_deliver;
pub mod model3d_source;
pub mod poller;
pub mod preserve;
pub mod ref_publish;
pub mod registry;
pub mod retention;
pub mod router;
pub mod segmentation;
pub mod storage;
pub mod tenant_files;
pub mod video_probe;
pub mod webhook;
// Every adapter honors the operator's provider config: a test across the
// catalog, the registry and the validator, so the server's (engine boundary D8).
#[cfg(test)]
mod config_conformance;

pub use cache::GenerationCache;
pub use poller::spawn_poller;
pub use registry::ProviderRegistry;
pub use router::ProxyRouter;
pub use storage::ImageStorage;

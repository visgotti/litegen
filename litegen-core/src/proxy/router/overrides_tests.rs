use super::*;
use crate::config::{AppConfig, CacheGlobalConfig};
use crate::proxy::storage::LocalStore;

fn router() -> ProxyRouter {
    ProxyRouter::new(
        Arc::new(ProviderRegistry::new()),
        Arc::new(GenerationCache::new(&CacheGlobalConfig::default())),
        Arc::new(AppConfig::default()),
        Arc::new(LocalStore),
    )
}

/// Every signing and verifying path reads `router.link_signer`, so the
/// signer `with_link_signer` installs is the one they use.
#[test]
fn with_link_signer_replaces_the_signer() {
    let key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [5u8; 32]);
    let signer = Arc::new(crate::access::signing::LinkSigner::from_secrets_key(Some(&key)));
    let r = router().with_link_signer(signer.clone());
    assert!(Arc::ptr_eq(&r.link_signer, &signer));
    assert_eq!(r.link_signer.sign("k", 1), signer.sign("k", 1));
    assert!(r.link_signer.persistent());
}

fn with_retries(n: u32) -> RuntimeOverrides {
    RuntimeOverrides {
        model_routes: None,
        gateway: crate::management::types::GatewaySettings { retry_max_retries: Some(n), ..Default::default() },
    }
}

/// A settings refresh read the database before a save landed: its stale
/// read must not undo the save (`docs/gateway-settings.md`).
#[test]
fn a_refresh_that_raced_a_save_does_not_undo_it() {
    let r = router();
    let read_at = r.overrides_version();
    r.set_overrides(with_retries(4)); // the save, landing mid-refresh
    assert!(!r.set_overrides_unless_changed(read_at, with_retries(0)), "the stale read is dropped");
    assert_eq!(r.settings().retries.max_retries, 4);
    let now = r.overrides_version();
    assert!(r.set_overrides_unless_changed(now, with_retries(1)), "an up-to-date read applies");
    assert_eq!(r.settings().retries.max_retries, 1);
}

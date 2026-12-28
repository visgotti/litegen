//! The vendor keys that an organization has saved (Providers on the dashboard), and whose matter they are.
//!
//! The organization that a single-tenant gateway runs on is its operator's. The keys it saved are as much theirs to see to as the
//! gateway's own (from the environment, `litegen.yaml` or Gateway, Providers), in front of which they stand: the operator is told
//! when a vendor refuses one ([`alerts`](super::alerts)), the health report asks about them, and a start names what of the
//! gateway's they hide ([`saved_over`](super::saved_over)). Any other organization's are its own matter, and so are all of them on
//! a hosted gateway: nobody else is told of them, and no log names one.

use crate::api::middleware::{AppState, DEFAULT_ORG_ID};
use crate::config::Mode;
use crate::providers::ProviderCredentials;

/// What an organization saved for one provider, opened, or why it can't be.
pub struct StoredKeys {
    pub provider: String,
    pub credentials: Result<ProviderCredentials, Unopened>,
}

/// Why a saved key can't be opened.
#[derive(Debug)]
pub struct Unopened {
    /// For whoever asks for something on it.
    pub said: &'static str,
    /// For the log.
    pub cause: String,
}

/// Whether what `org_id` saved is its operator's to see to.
pub fn are_the_operators(mode: Mode, org_id: Option<&str>) -> bool {
    mode == Mode::SingleTenant && org_id == Some(DEFAULT_ORG_ID)
}

/// All that are ([`are_the_operators`]), by their providers' names.
pub async fn of_the_operator(state: &AppState) -> Result<Vec<StoredKeys>, sqlx::Error> {
    if state.mode == Mode::Hosted {
        return Ok(Vec::new());
    }
    let mut kept = state.db.every_org_provider_credential().await?;
    kept.retain(|kept| are_the_operators(state.mode, Some(&kept.org_id)));
    Ok(kept.into_iter().map(|kept| StoredKeys { credentials: open(state.secrets_key, &kept.ciphertext, &kept.nonce), provider: kept.provider }).collect())
}

/// Open what an organization saved for a provider.
pub fn open(secrets_key: Option<[u8; 32]>, ciphertext: &str, nonce: &str) -> Result<ProviderCredentials, Unopened> {
    let unopened = |said: &'static str, cause: &dyn std::fmt::Display| Unopened { said, cause: cause.to_string() };
    let Some(secrets_key) = secrets_key else {
        let said = "the key stored for this provider can't be opened any more: litegen was started without the secrets key that it takes. Whoever runs it has to set that again";
        return Err(unopened(said, &"LITEGEN__SECRETS_KEY isn't set"));
    };
    let text = crate::auth::secrets::decrypt(&secrets_key, ciphertext, nonce)
        .map_err(|e| unopened("the key stored for this provider can't be opened any more: store it again", &e))?;
    let credentials: serde_json::Value =
        serde_json::from_slice(&text).map_err(|e| unopened("the key stored for this provider can't be read: store it again", &e))?;
    Ok(ProviderCredentials::from_json(&credentials))
}

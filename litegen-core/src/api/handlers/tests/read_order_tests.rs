//! What a route waits for with a whole row in its hands: nothing. A row may be
//! megabytes, and many wait for the database at once.

use super::super::*;
use super::tenant_scoping_tests::build_state;
use crate::api::middleware::UserContext;
use crate::auth::permissions::Permission;
use crate::config::Mode;
use crate::db::prelude::*;
use crate::db::sqlite::SqliteDatabase;
use crate::types::*;
use std::sync::Mutex;
use uuid::Uuid;

/// A store with one generation, that keeps what it was asked.
struct Asked {
    row: Generation,
    asked: Mutex<Vec<&'static str>>,
}

impl Asked {
    fn note(&self, what: &'static str) {
        self.asked.lock().unwrap().push(what);
    }
}

#[async_trait::async_trait]
impl GenerationStore for Asked {
    async fn insert_generation(
        &self,
        _: &str,
        _: Option<&Uuid>,
        _: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: f64,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn update_generation_status(
        &self,
        _: &str,
        _: &str,
        _: i32,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn update_generation_metadata(&self, _: &str, _: &serde_json::Value) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn get_generation(&self, _: &str) -> Result<Option<Generation>, sqlx::Error> {
        self.note("the whole row");
        Ok(Some(self.row.clone()))
    }

    async fn generation_owner(&self, _: &str) -> Result<Option<FileOwner>, sqlx::Error> {
        self.note("whose it is");
        Ok(Some(FileOwner::of(&self.row)))
    }

    async fn list_active_generations(&self, _: u32) -> Result<Vec<Generation>, sqlx::Error> {
        Ok(Vec::new())
    }

    async fn generation_made_by(&self, _: &str, _: &str) -> Result<bool, sqlx::Error> {
        self.note("who made it");
        Ok(true)
    }
}

#[async_trait::async_trait]
impl RequestLogStore for Asked {
    async fn log(&self, _: &crate::db::LoggedRequest<'_>) -> Result<(), sqlx::Error> {
        Ok(())
    }

    async fn update_request_log_status(&self, _: &str, _: &str, _: Option<&str>) -> Result<(), sqlx::Error> {
        Ok(())
    }
}

#[async_trait::async_trait]
impl ApiKeyStore for Asked {
    async fn get_api_key(&self, _: &Uuid) -> Result<Option<ApiKey>, sqlx::Error> {
        Ok(None)
    }

    async fn update_api_key(&self, _: &Uuid, _: &UpdateApiKeyRequest, _: crate::db::KeyWriter<'_>) -> Result<Option<ApiKey>, crate::db::KeyRefusal> {
        Ok(None)
    }

    async fn lookup_api_key_by_hash(&self, _: &str) -> Result<Option<ApiKey>, sqlx::Error> {
        Ok(None)
    }

    async fn atomic_charge_tokens(&self, _: &Uuid, _: f64) -> Result<f64, sqlx::Error> {
        Ok(0.0)
    }

    async fn list_api_keys(&self) -> Result<Vec<ApiKey>, sqlx::Error> {
        Ok(Vec::new())
    }

    async fn revoke_api_key(&self, _: &Uuid) -> Result<bool, sqlx::Error> {
        Ok(false)
    }
}

#[async_trait::async_trait]
impl FileStore for Asked {
    async fn get_app_file_access(&self, _: &str) -> Result<Option<AppFileAccessRow>, sqlx::Error> {
        self.note("how its files are handed out");
        Ok(None)
    }
}

impl IdempotencyStore for Asked {}
impl StatsStore for Asked {}
impl AuditStore for Asked {}
impl WebhookStore for Asked {}
impl AccountStore for Asked {}
impl OrgStore for Asked {}
impl crate::db::DatabaseStore for Asked {}

/// Who may see a generation, and how its files go out, is asked before all of
/// it is read: from then on nothing is waited for but the answer.
#[tokio::test]
async fn a_generation_is_read_whole_once_and_last() {
    let row: Generation = serde_json::from_value(serde_json::json!({
        "id": "g", "key_id": null, "model": "mock/v", "provider": "mock", "media_type": "video", "status": "completed", "progress": 100,
        "provider_job_id": null, "result_url": "https://files.example/a.mp4", "error_message": null, "cost_usd": 0.0,
        "created_at": chrono::Utc::now(), "completed_at": null, "metadata": { "request": { "prompt": "a fox" } }, "org_id": "o", "app_id": "a",
    }))
    .unwrap();
    let store = Arc::new(Asked { row, asked: Mutex::default() });
    let empty = Arc::new(SqliteDatabase::connect("sqlite::memory:").await.unwrap());
    let mut state = build_state(empty, Mode::SingleTenant, None).await;
    Arc::get_mut(&mut state).expect("nobody else has it yet").db = store.clone();
    let caller = KeyContext {
        key_id: None,
        scopes: Vec::new(),
        rpm_limit: None,
        quota_remaining: None,
        webhook_url: None,
        user: Some(UserContext { user_id: "ann".into(), email: "ann@example.com".into(), role: Role::Viewer }),
        permissions: vec![Permission::GenerationReadOwn],
        session_id: Some("s".into()),
        org_id: Some("o".into()),
        app_id: Some("a".into()),
        oauth_grant_id: None,
        owner: None,
    };
    let answer = get_generation(State(state), OptionalKeyContext(Some(caller)), ApiPath("g".to_string())).await.into_response();
    assert_eq!(answer.status(), StatusCode::OK);
    let asked = store.asked.lock().unwrap();
    assert_eq!(*asked, ["whose it is", "who made it", "how its files are handed out", "the whole row"]);
}

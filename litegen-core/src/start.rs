//! What a start needs, and what it says to whoever began it: each refusal names
//! what is wrong, the setting it hangs on, and what to do.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::Connection as _;
use tokio::time::Instant;

use crate::api::middleware::AppState;
use crate::capabilities::CapabilityRegistry;
use crate::config::{AppConfig, Mode};
use crate::proxy::storage::{own_store, ImageStorage, ImageStoreError};

/// The models this binary was built with, each file by its name. A build for
/// development has none: every change of a model would compile the crate again.
#[cfg(catalog_built_in)]
const BUILT_IN: Option<&[(&str, &str)]> = Some(include!(concat!(env!("OUT_DIR"), "/catalog.rs")));
#[cfg(not(catalog_built_in))]
const BUILT_IN: Option<&[(&str, &str)]> = None;

/// The catalog of models, and where it is from: the folder `LITEGEN_MODELS_DIR`
/// names, else `models` where litegen was started, else what it was built with.
pub fn catalog() -> Result<(CapabilityRegistry, String), String> {
    let named = std::env::var("LITEGEN_MODELS_DIR").ok();
    catalog_of(named.as_deref().map(str::trim).filter(|dir| !dir.is_empty()), Path::new("models"), BUILT_IN)
}

fn catalog_of(named: Option<&str>, here: &Path, built_in: Option<&[(&str, &str)]>) -> Result<(CapabilityRegistry, String), String> {
    let folder = named.map_or_else(|| here.to_path_buf(), PathBuf::from);
    let at = std::path::absolute(&folder).unwrap_or_else(|_| folder.clone()).display().to_string();
    if !folder.is_dir() {
        return match (named, built_in) {
            (Some(named), _) => Err(format!("LITEGEN_MODELS_DIR names {named}, and there is no folder {at}")),
            (None, Some(files)) => {
                let models = CapabilityRegistry::from_yaml_strs(files).map_err(|e| format!("the models litegen was built with can't be read: {e}"))?;
                Ok((models, "those it was built with".to_string()))
            }
            (None, None) => Err(format!(
                "there is no folder {at}, where litegen looks for its models. Start it in the repository's root, or name the folder in LITEGEN_MODELS_DIR"
            )),
        };
    }
    let models = CapabilityRegistry::from_dir(&folder).map_err(|e| format!("the models in {at} can't be read: {e}"))?;
    if models.is_empty() {
        return Err(format!("{at} holds no models: litegen looks there for the .yaml files of its catalog (LITEGEN_MODELS_DIR)"));
    }
    Ok((models, format!("those in {at}")))
}

/// Where what litegen makes is kept: the disk, or the bucket that `image_storage` names. A bucket that can't be set up ends the start.
pub fn store(config: &AppConfig) -> Result<Arc<dyn ImageStorage>, String> {
    let bucket = config.image_storage.s3.as_ref().filter(|_| config.image_storage.backend == "s3");
    if let Some(bucket) = bucket.filter(|bucket| bucket.access_key_id.is_none()) {
        // A role is asked over the network, which may take a while.
        tracing::info!(
            "the bucket {} has no key set, so litegen looks for one in AWS_ACCESS_KEY_ID, in the default profile and with the roles it may have",
            bucket.bucket_name
        );
    }
    let name = bucket.map_or("", |bucket| &bucket.bucket_name);
    own_store(&config.image_storage, &config.server.public_base_url()).map_err(|e| match e {
        ImageStoreError::NoKey(roles) => format!(
            "refusing to start. Files are to go to the bucket {name} (image_storage.backend is s3), and there is no key for it{}. Set \
             LITEGEN_S3_ACCESS_KEY_ID and LITEGEN_S3_SECRET_ACCESS_KEY, or run litegen where it finds one by itself: in AWS_ACCESS_KEY_ID \
             and AWS_SECRET_ACCESS_KEY, in the default profile of ~/.aws/credentials, by web identity, or from the role of the container \
             or the instance. To keep the files on this server's own disk, set LITEGEN__IMAGE_STORAGE__BACKEND=local, and \
             LITEGEN__STORAGE_ACCESS__RETENTION_DAYS=0 unless each may be deleted after 7 days, those that are there already too.",
            if roles.is_empty() { String::new() } else { format!(" ({roles})") }
        ),
        e => format!("refusing to start. The bucket {name}, where files are to go, can't be set up: {e}."),
    })
}

/// How long a start waits for its Postgres, which may be starting too, how long for the answer to each try, and how long
/// between two.
const WAIT_FOR_POSTGRES: Duration = Duration::from_secs(30);
const TRY_POSTGRES: Duration = Duration::from_secs(5);
const TRY_AGAIN: Duration = Duration::from_secs(1);

/// Wait until the Postgres at `url`, which the setting `named_by` gives, takes a connection. The pool would wait as long, and
/// say at the end that it did, never for whom or why. A URL that names no Postgres is not this one's to judge.
pub async fn reach_postgres(url: &str, named_by: &str) -> Result<(), String> {
    if !crate::db::names_postgres(url) {
        return Ok(());
    }
    let Ok(options) = url.parse::<PgConnectOptions>() else { return Ok(()) };
    let which = format!("Postgres at {} ({named_by})", place_of(&options));
    let (began, mut said) = (Instant::now(), String::new());
    loop {
        let why = match tokio::time::timeout(TRY_POSTGRES, PgConnection::connect_with(&options)).await {
            Ok(Ok(connection)) => {
                let _ = connection.close().await;
                return Ok(());
            }
            Ok(Err(e)) => {
                // Of a connection that failed, what the system says of it.
                let why = if let sqlx::Error::Io(io) = &e { io.to_string() } else { e.to_string() };
                // It answered, and no time changes its mind: a wrong password (class 28), or no such database.
                if e.as_database_error().and_then(|e| e.code()).is_some_and(|code| code.starts_with("28") || code == "3D000") {
                    return Err(format!("{which} turns litegen away: {why}"));
                }
                why
            }
            Err(_) => format!("it takes no connection within {} s", TRY_POSTGRES.as_secs()),
        };
        let left = WAIT_FOR_POSTGRES.saturating_sub(began.elapsed());
        if left.is_zero() {
            return Err(format!("litegen can't reach {which}: {why}. It tried for {} s", WAIT_FOR_POSTGRES.as_secs()));
        }
        if why != said {
            tracing::warn!("{which} doesn't answer: {why}. litegen tries again for {} s", left.as_secs().max(1));
            said = why;
        }
        tokio::time::sleep(TRY_AGAIN).await;
    }
}

/// Where that is, as an operator writes it: host, port and name, or the socket. Never what else the URL holds.
fn place_of(options: &PgConnectOptions) -> String {
    let name = options.get_database().map(|name| format!("/{name}")).unwrap_or_default();
    match options.get_socket() {
        Some(socket) => format!("{}{name}", socket.display()),
        None => format!("{}:{}{name}", options.get_host(), options.get_port()),
    }
}

/// The port to serve on.
pub async fn listen(config: &AppConfig) -> Result<tokio::net::TcpListener, String> {
    let at = format!("{}:{}", config.server.host, config.server.port);
    tokio::net::TcpListener::bind(&at).await.map_err(|e| {
        let advice = match e.kind() {
            std::io::ErrorKind::AddrInUse => {
                "Another program has that port, or another litegen: stop it, or set LITEGEN__SERVER__PORT (server.port) to a free one"
            }
            std::io::ErrorKind::PermissionDenied => "A port below 1024 takes special rights: set LITEGEN__SERVER__PORT (server.port) to a higher one",
            _ => "Set LITEGEN__SERVER__HOST (server.host) to an address of this computer, or to 0.0.0.0 for all of them",
        };
        format!("litegen can't listen on {at}: {e}. {advice}")
    })
}

/// The end of a start: where litegen is to be found, and what it can't do yet, each with how that is changed. `dashboard`
/// says whether it serves one.
pub async fn last_words(state: &AppState, dashboard: bool) -> Vec<String> {
    let config = &state.router.config;
    let (version, address) = (crate::version::both(), config.server.public_base_url());
    let mut said = vec![if dashboard {
        format!("LiteGen {version} is ready: the dashboard and the API are at {address}")
    } else {
        format!("LiteGen {version} is ready: the API is at {address}. It serves no dashboard (docs/configuration.md, LITEGEN_DASHBOARD_DIR)")
    }];
    // The operator of a hosted one knows what it is for: people sign up, and may bring keys of their own.
    if config.mode == Mode::Hosted {
        return said;
    }
    let signs_up = state.allow_password || !state.oauth.enabled_providers().is_empty();
    if signs_up && state.db.count_users().await.is_ok_and(|accounts| accounts == 0) {
        let on = if dashboard { format!("at {address}/signup") } else { "on the dashboard".to_string() };
        let whose = if config.owner_email().is_some() { ", and has to have the address LITEGEN__OWNER_EMAIL names" } else { "" };
        said.push(format!("No account yet: sign up {on}. The first is the Owner's{whose}"));
    }
    let of_its_own = !state.router.registry.configured_provider_names().await.is_empty();
    if !of_its_own && state.db.every_org_provider_credential().await.is_ok_and(|kept| kept.is_empty()) {
        let or_save = if dashboard { ", or save one on the dashboard under Providers" } else { "" };
        said.push(format!(
            "No vendor has a key yet, so nothing can be made: set OPENAI_API_KEY, or another vendor's variable, and start again{or_save}. \
             To try litegen without a vendor, start it with LITEGEN__PROVIDERS__MOCK__API_KEY= (empty)"
        ));
    }
    if state.secrets_key.is_none() {
        said.push(config.no_secrets_key("Saving a vendor key on the dashboard"));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_model(id: &str) -> String {
        format!("models:\n  - {{ id: {id}, provider: mock, media_type: image, display_name: One, pricing: {{ base_cost_usd: 0 }}, capabilities: {{ text_to_image: true }}, prompt: {{ required: true }} }}\n")
    }

    /// A folder somebody names is what they get, or an error that names it. One where litegen stands comes next, and then
    /// what a release has within itself, so that the one file is enough.
    #[test]
    fn a_catalog_is_the_one_named_or_the_one_here_or_the_one_built_in() {
        let dir = tempfile::tempdir().unwrap();
        let [here, nowhere, empty] = ["models", "nowhere", "empty"].map(|name| dir.path().join(name));
        for folder in [&here, &empty] {
            std::fs::create_dir(folder).unwrap();
        }
        std::fs::write(here.join("mock.yaml"), a_model("mock/here")).unwrap();
        let within = a_model("mock/within");
        let within: &[(&str, &str)] = &[("mock.yaml", &within)];
        let found = |named: Option<&Path>, here: &Path, built_in| catalog_of(named.map(|n| n.to_str().unwrap()), here, built_in);
        for (named, stands, id) in [(None, &here, "mock/here"), (None, &nowhere, "mock/within"), (Some(&*here), &nowhere, "mock/here")] {
            let (models, from) = found(named, stands, Some(within)).unwrap();
            assert!(models.get(id).is_some(), "{named:?} in {stands:?}: {from}");
        }
        for (named, built_in, says) in [
            (Some(&*nowhere), Some(within), "LITEGEN_MODELS_DIR names"),
            (Some(&*empty), None, "holds no models"),
            (None, None, "name the folder in LITEGEN_MODELS_DIR"),
        ] {
            let why = found(named, &nowhere, built_in).err().unwrap();
            assert!(why.contains(says) && why.contains(&named.unwrap_or(&nowhere).display().to_string()), "{why}");
        }
    }

    /// Nothing of a URL but where it leads.
    #[test]
    fn a_databases_place_is_said_without_its_password() {
        for (url, place) in [
            ("postgres://litegen:hunter2@db.example.com/things?application_name=x", "db.example.com:5432/things"),
            ("postgres://litegen@10.0.0.7:6432/things", "10.0.0.7:6432/things"),
        ] {
            assert_eq!(place_of(&url.parse().unwrap()), place);
        }
    }

    /// Nobody listens at the address, all the while. (The clock runs ahead whenever litegen only waits.)
    #[tokio::test(start_paused = true)]
    async fn a_start_gives_a_postgres_that_never_answers_up_and_says_which_and_why() {
        assert_eq!(reach_postgres("sqlite://x.db", "LITEGEN_DATABASE_URL").await, Ok(()));
        let why = reach_postgres("postgres://litegen:hunter2@127.0.0.1:1/things", "LITEGEN_DATABASE_HOST").await.unwrap_err();
        assert!(why.contains("127.0.0.1:1/things (LITEGEN_DATABASE_HOST)") && why.to_lowercase().contains("refused") && !why.contains("hunter2"), "{why}");
    }
}

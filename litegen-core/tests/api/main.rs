//! The suites that drive the server through its router, as one program. As programs of their own each links all of
//! litegen: 160 MB, and seconds, for every one of them.
//!
//! A suite is a file beside this one and a line in the list below. `cargo test --test api` runs them all, and
//! `cargo test --test api lists_api::` one.
//!
//! They run side by side in one process. A suite that needs a process for itself, because it stops the server, counts
//! what the whole process does or sets what a process has once, stays a program of its own in `tests/` and says why.

#[path = "../harness/mod.rs"]
mod harness;
#[path = "../mcp_support/mod.rs"]
mod mcp_support;
#[path = "../harness/people.rs"]
mod people;

mod access_api;
mod account_email_api;
mod animate_api;
mod app_storage_roles;
mod assets_api;
mod background_removal_api;
mod budgets_api;
mod catalog_truth_api;
mod convert_api;
mod delivery_api;
mod expand_api;
mod gateway_settings_api;
mod hooks_api;
mod idempotency_api;
mod image_edit_api;
mod image_edit_vendors_api;
mod image_format_api;
mod job_ends_api;
mod job_rows;
mod keep_nothing_api;
mod kept_files_api;
mod key_pools_api;
mod key_scopes_api;
mod key_settings_api;
mod keyframes_api;
mod known_gaps_api;
mod late_images_api;
mod layout_mask_prompt_api;
mod lists_api;
mod logs_api;
mod mcp_api;
mod mcp_oauth_api;
mod member_removal_api;
mod memory_api;
mod model3d_api;
mod model3d_chain;
mod model3d_operations_api;
mod model_routes_api;
mod models_list_api;
mod multiview_api;
mod org_caps_api;
mod org_suspension_api;
mod output_access_api;
mod output_access_s3;
mod owner_transfer_api;
mod ownership_api;
mod pixel_art_api;
mod placement_api;
mod preserve_swap_api;
mod pricing_api;
mod provider_keys_import_api;
mod refs_api;
mod request_fields_api;
mod request_log_writes;
mod reservations_api;
mod retention_api;
mod rig_api;
mod route_inventory_api;
mod scaling_replicas;
mod secrets_key_api;
mod segmentation_api;
mod send_again_api;
mod sent_back_api;
mod source_model_api;
mod stored_key_check_api;
mod sums_api;
mod tenant_delete_api;
mod thumbnails_api;
mod turned_away_api;
mod uploads_api;
mod vendor_accounts_api;
mod vendor_errors_api;
mod vendor_key_api;
mod video_controls_api;
mod video_operations_api;
mod whose_api;

/// A file that isn't in the list is compiled by nobody, and its tests never run.
#[test]
fn every_suite_beside_this_file_is_in_the_list() {
    let list = include_str!("main.rs");
    for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/api")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        let Some(suite) = name.strip_suffix(".rs").filter(|suite| *suite != "main") else { continue };
        assert!(list.contains(&format!("\nmod {suite};\n")), "tests/api/{name} belongs to no program: add `mod {suite};` to main.rs");
    }
}

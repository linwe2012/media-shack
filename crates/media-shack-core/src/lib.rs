pub mod analysis;
pub mod app_service;
pub mod cache;
pub mod cache_crypto;
pub mod catalog;
pub mod cleanup;
pub mod db;
pub mod duplicates;
pub mod hls_ops;
pub mod integrity;
pub mod intelligence;
pub mod metadata_interop;
pub mod models;
pub mod mpv_decoder;
pub mod organize;
pub mod planner;
pub mod platform;
pub mod playground;
pub mod preview;
pub mod queue_ops;
pub mod queue_rescan;
pub mod recovery;
pub mod repair;
pub mod resources;
pub mod runner;
pub mod scanner;
pub mod scheduler;
pub mod tasks;
pub mod tools;
pub mod ui_test_window;
pub mod updater;
pub mod verify;
pub mod video_ops;

pub use app_service::AppService;
pub use queue_rescan::{
    capture_file_identity_with_hash_cache, reconcile_queue_rescan_identities,
    reconcile_queue_rescan_identities_with_status, QueueRescanIdentityReport,
    RescanIdentityProgress,
};

use media_shack_core::{app_service::AppService, catalog::CatalogFilter};
use std::{
    fs,
    path::Path,
    thread,
    time::{Duration, Instant},
};

const ORIGINAL: &[u8] = include_bytes!("../src/ui_test_window/blue.mp4");
const OTHER: &[u8] = include_bytes!("../src/ui_test_window/gold.mp4");

fn path(path: &Path) -> &str {
    path.to_str().expect("UTF-8 fixture path")
}

fn scan(service: &AppService, root: &Path) -> String {
    let root = service.catalog_add_root(path(root), None).unwrap();
    let task = service.catalog_scan_root(&root.id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = service.task_manager.get_task(&task.id).unwrap().unwrap();
        match status.state.as_str() {
            "completed" => break,
            "queued" | "running" if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(20))
            }
            _ => panic!("Library scan did not complete: {status:?}"),
        }
    }
    let page = service.catalog_query(&CatalogFilter::default()).unwrap();
    assert_eq!(page.items.len(), 1);
    page.items[0].file_key.clone()
}

fn assert_absent(path: &Path) {
    assert_eq!(
        fs::symlink_metadata(path).unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
        "{} must not exist",
        path.display()
    );
}

#[test]
fn reviewed_move_keeps_an_unexpected_destination_and_can_undo_after_reopen() {
    let temp = tempfile::tempdir().unwrap();
    // Canonicalize before path equality on macOS (/var vs /private/var).
    let root = temp.path().canonicalize().unwrap();
    let profile = root.join("profile");
    let library = root.join("library");
    let destination = root.join("dest");
    fs::create_dir(&library).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = library.join("clip.mp4");
    let target = destination.join("clip.mp4");
    fs::write(&source, ORIGINAL).unwrap();
    let service = AppService::new_for_test(profile.clone()).unwrap();
    let key = scan(&service, &library);
    let review = || {
        let plan = service
            .organize_preview_move_copy(std::slice::from_ref(&key), path(&destination), None, false)
            .unwrap();
        assert_eq!(plan.valid_count, 1);
        plan.plan_id.expect("reviewed Move plan")
    };

    // Another program wrote a playable file after the user reviewed the move.
    let first_review = review();
    fs::write(&target, OTHER).unwrap();
    let blocked = service
        .organize_execute_batch(&first_review, "Move")
        .unwrap();
    assert_eq!(blocked.succeeded, 0, "{blocked:?}");
    assert_eq!(fs::read(&source).unwrap(), ORIGINAL);
    assert_eq!(fs::read(&target).unwrap(), OTHER);

    fs::remove_file(&target).unwrap();
    let moved = service.organize_execute_batch(&review(), "Move").unwrap();
    assert_eq!(moved.succeeded, 1, "{moved:?}");
    assert_absent(&source);
    assert_eq!(fs::read(&target).unwrap(), ORIGINAL);
    drop(service);

    // On a freshly opened profile, Undo must work from persisted history, not an in-memory plan.
    let service = AppService::new_for_test(profile).unwrap();
    let history = service.organize_list_history().unwrap();
    assert!(history.iter().any(|entry| entry.id == moved.operation_id));
    assert_catalog_path(&service, &target);
    fs::write(&source, OTHER).unwrap();
    let refusal = service.organize_undo(&moved.operation_id).unwrap_err();
    assert!(refusal.contains("occupied"), "{refusal}");
    assert_eq!(fs::read(&source).unwrap(), OTHER);
    assert_eq!(fs::read(&target).unwrap(), ORIGINAL);

    fs::remove_file(&source).unwrap();
    let undone = service.organize_undo(&moved.operation_id).unwrap();
    assert_eq!(undone.succeeded, 1, "{undone:?}");
    assert_absent(&target);
    assert_eq!(fs::read(&source).unwrap(), ORIGINAL);
    assert_catalog_path(&service, &source);
}

fn assert_catalog_path(service: &AppService, expected: &Path) {
    let page = service.catalog_query(&CatalogFilter::default()).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(
        fs::canonicalize(&page.items[0].path).unwrap(),
        fs::canonicalize(expected).unwrap()
    );
}

use media_shack_core::{
    cache::{posters_dir, register_cache_entry},
    cache_crypto::cache_writer,
    AppService,
};
use std::{
    fs,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[test]
#[ignore = "Synthetic disk timing: writes 92.25 MiB of temporary preview data per round"]
fn measure_preview_encryption() {
    let dir = tempfile::tempdir().unwrap();
    let app = AppService::new_for_test(dir.path().to_owned()).unwrap();
    let db = &app.scheduler.db;
    let pp = posters_dir(db);
    let boards = dir.path().join("previews/storyboards");
    let sample = dir.path().join("analysis_cache/one");
    let proxy = dir.path().join("previews/inline_cache");
    for folder in [&pp, &boards, &sample, &proxy] {
        fs::create_dir_all(folder).unwrap();
    }
    for (folder, count, size, ns) in [
        (&pp, 480, 32768, "posters"),
        (&boards, 16, 786432, "storyboards"),
        (&sample, 20, 65536, "analysis_frames"),
    ] {
        let mut image = vec![0x22; size];
        image[..3].copy_from_slice(&[0xff, 0xd8, 0xff]);
        for i in 0..count {
            let key = format!("{ns}_{i}");
            let f = folder.join(format!("{key}.jpg"));
            fs::write(&f, &image).unwrap();
            register_cache_entry(db, &key, ns, &f, None, None, size as u64);
        }
    }
    let movie = proxy.join("preview_00_480p.mp4");
    fs::write(&movie, vec![0x64; 64 * 1024 * 1024]).unwrap();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let tr = trace.clone();
    app.scheduler.set_event_sink(move |name, payload| {
        if name == "cache_migration" {
            tr.lock().unwrap().push((
                Instant::now(),
                payload["message"].as_str().unwrap_or_default().to_owned(),
            ));
        }
    });
    for n in 0..6 {
        let encrypt = n % 2 == 0;
        trace.lock().unwrap().clear();
        let writer = (n == 0).then(|| cache_writer(db).unwrap());
        let t = Instant::now();
        app.set_cache_encryption(encrypt).unwrap();
        if writer.is_some() {
            std::thread::sleep(Duration::from_millis(350));
        }
        drop(writer);
        loop {
            let tasks = app.tasks_list().unwrap();
            let running = tasks
                .iter()
                .any(|t| matches!(t.state.as_str(), "running" | "queued"));
            assert!(!tasks.iter().any(|t| t.state == "failed"), "{tasks:?}");
            let log = trace.lock().unwrap();
            if !running && tasks.len() == n + 1 && !log.is_empty() {
                let gap = log
                    .windows(2)
                    .map(|pair| pair[1].0.duration_since(pair[0].0).as_millis())
                    .max()
                    .unwrap_or(0);
                eprintln!("encrypt={encrypt} elapsed={}ms max_interval={gap}ms events={} first={} previous={} last={}",t.elapsed().as_millis(),log.len(),log.first().unwrap().1,log.get(log.len().saturating_sub(2)).unwrap().1,log.last().unwrap().1);
                break;
            }
            drop(log);
            assert!(t.elapsed() < Duration::from_secs(40));
            std::thread::sleep(Duration::from_millis(10));
        }
        if !encrypt {
            assert_eq!(fs::read(&movie).unwrap(), vec![0x64; 64 * 1024 * 1024]);
        }
    }
}

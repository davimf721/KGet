//! Thousands of jobs in the queue of the daemon (KGE-163). Nothing is
//! downloaded: every job is scheduled for later.

use kget::bandwidth::{MeteredMode, MeteredState};
use kget::daemon::paths::PathPolicy;
use kget::daemon::service::Service;
use kget::jobs::{DownloadState, JobManager};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn service(dir: &TempDir) -> Service {
    let manager = JobManager::new(kget::Config::default());
    manager.set_record_history(false);
    let policy = PathPolicy::new(dir.path(), false).unwrap();
    Service::new(manager, policy)
}

fn call(s: &Service, method: &str, params: Value) -> Value {
    s.handle(method, params).unwrap()
}

/// Queues `url` for later; returns the job's id and the name of its file.
fn submit(s: &Service, url: &str) -> (u64, String) {
    let at = s.manager().now() + 3600;
    let job = call(s, "submit", json!({"url": url, "scheduled_at": at}));
    let output = job["job"]["output"].as_str().unwrap();
    let name = std::path::Path::new(output).file_name().unwrap();
    (
        job["id"].as_u64().unwrap(),
        name.to_string_lossy().into_owned(),
    )
}

/// Each new job used to look at all the others: 10,000 took minutes in a
/// debug build. The limit is generous, for a busy machine.
#[test]
fn ten_thousand_links_join_the_queue_at_a_steady_pace() {
    for name in ["different", "same"] {
        let dir = TempDir::new().unwrap();
        let s = service(&dir);
        let start = Instant::now();
        for i in 0..10_000 {
            let url = match name {
                "same" => format!("https://h/{i}/f.bin"),
                _ => format!("https://h/f{i}.bin"),
            };
            submit(&s, &url);
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "{name}: only {i} links in a minute"
            );
        }
        println!("{name}: {:?}", start.elapsed());
    }
}

#[test]
fn a_name_is_free_again_when_its_job_ends_or_is_removed() {
    let dir = TempDir::new().unwrap();
    let s = service(&dir);
    let next = || submit(&s, "https://h/f.bin");
    let (first, name) = next();
    assert_eq!(name, "f.bin");
    let (second, name) = next();
    assert_eq!(name, "f (1).bin");
    assert_eq!(submit(&s, "https://h/F.bin").1, "F (2).bin");

    call(&s, "cancel", json!({"id": second}));
    let (third, name) = next();
    assert_eq!(name, "f (1).bin");
    // Removing the old job does not free the name for the one that has it.
    call(&s, "remove", json!({"id": second}));
    assert_eq!(next().1, "f (3).bin");
    call(&s, "cancel", json!({"id": third}));
    call(&s, "cancel", json!({"id": first}));
    assert_eq!(next().1, "f.bin");
    // A file on the disk has its name too.
    std::fs::write(dir.path().join("f (1).bin"), "x").unwrap();
    assert_eq!(next().1, "f (4).bin");
}

#[test]
fn names_of_restored_jobs_are_taken() {
    let dir = TempDir::new().unwrap();
    let s = service(&dir);
    let (id, _) = submit(&s, "https://h/f.bin");
    let saved = s.manager().get(id).unwrap();
    let s = service(&dir);
    assert!(s.manager().restore(saved));
    assert_eq!(submit(&s, "https://h/f.bin").1, "f (1).bin");
}

/// Past a hundred equal names the search goes on from the last number, but
/// only while jobs wait: afterwards the first free one is back.
#[test]
fn many_equal_names_never_share_a_file_and_start_again() {
    let dir = TempDir::new().unwrap();
    let s = service(&dir);
    let all: Vec<_> = (0..300).map(|_| submit(&s, "https://h/f.bin")).collect();
    let names: std::collections::HashSet<_> = all.iter().map(|(_, n)| n).collect();
    assert_eq!(names.len(), all.len());
    for (id, _) in &all {
        call(&s, "cancel", json!({"id": id}));
    }
    assert_eq!(submit(&s, "https://h/f.bin").1, "f.bin");
    assert_eq!(submit(&s, "https://h/f.bin").1, "f (1).bin");
}

/// Folders are saved with a separator at the end and searched without it.
#[test]
fn repeats_that_wait_never_share_a_folder() {
    for (url, saved, folders) in [
        (
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
            "movie",
            ["movie (1)", "movie (2)", "movie (3)"],
        ),
        (
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "clip.mp4",
            ["clip", "clip (1)", "clip (2)"],
        ),
    ] {
        let dir = TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let s = service(&dir);
        // Nothing starts on a metered network.
        s.manager().set_metered(MeteredState {
            on: true,
            mode: MeteredMode::Pause,
            limit: 1,
        });
        let id = call(&s, "submit", json!({"url": url}))["id"].clone();
        let mut done = s.manager().get(id.as_u64().unwrap()).unwrap();
        call(&s, "cancel", json!({"id": id}));
        call(&s, "remove", json!({"id": id}));
        let path = root.join(saved);
        if saved == "movie" {
            std::fs::create_dir(&path).unwrap();
        } else {
            std::fs::write(&path, "x").unwrap();
        }
        done.state = DownloadState::Completed;
        done.path = Some(path.to_string_lossy().into_owned());
        assert!(s.manager().restore(done));
        let repeat = || {
            let job = call(&s, "repeat", json!({"id": id}));
            let job = s.manager().get(job["id"].as_u64().unwrap()).unwrap();
            assert_eq!(job.state, DownloadState::Queued);
            std::path::PathBuf::from(job.job.output.unwrap())
        };
        assert_eq!([(); 3].map(|()| repeat()), folders.map(|f| root.join(f)));
    }
}

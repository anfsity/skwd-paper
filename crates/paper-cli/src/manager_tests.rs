use super::*;
use paper_control::{
    AudioSetRequest, FillMode, Layer, RendererPolicy, SandPolicy, SandQuality, SandScope,
    ScenePolicy, Source, SourceKind, TransitionPolicy,
};
use std::path::{Path, PathBuf};

fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(future)
}

fn fake_worker(directory: &Path) -> PathBuf {
    let path = directory.join("worker");
    paper_runtime::testing::write_executable(
        &path,
        concat!(
            "#!/bin/sh\n",
            "umask 077\n",
            "base=$(dirname \"$0\")\n",
            "printf '%s\\n' \"$@\" > \"$base/args-$$.part\"\n",
            "mv \"$base/args-$$.part\" \"$base/args-$$\"\n",
            "env | sort > \"$base/env-$$.part\"\n",
            "mv \"$base/env-$$.part\" \"$base/env-$$\"\n",
            "trap 'exit 0' TERM\n",
            "while IFS= read -r line; do\n",
            "  printf '%s\\n' \"$line\" >> \"$base/stdin-$$\"\n",
            "  case \"$line\" in\n",
            "    *'\"freeze\":\"'*|*'\"snapshot\":{'*) if [ -f \"$base/finish-on-freeze\" ]; then exit 0; fi; path=${line#*'\"freeze\":\"'}; case \"$line\" in *'\"snapshot\":{'*) path=${line#*'\"path\":\"'};; esac; path=${path%%'\"'*}; printf 'P6\\n1 1\\n255\\n\\000\\000\\000' > \"$path.part\"; ln \"$path.part\" \"$path\"; rm \"$path.part\";;\n",
            "  esac\n",
            "done\n",
            "printf 'eof' > \"$base/eof-$$\"\n",
        ),
    );
    path
}

fn freeze_error_worker(directory: &Path) -> PathBuf {
    let path = directory.join("error-worker");
    paper_runtime::testing::write_executable(
        &path,
        concat!(
            "#!/bin/sh\n",
            "umask 077\n",
            "base=$(dirname \"$0\")\n",
            "printf '%s\\n' \"$@\" > \"$base/args-$$\"\n",
            "env | sort > \"$base/env-$$\"\n",
            "trap 'exit 0' TERM\n",
            "while IFS= read -r line; do\n",
            "  printf '%s\\n' \"$line\" >> \"$base/stdin-$$\"\n",
            "  case \"$line\" in\n",
            "    *'\"freeze\":\"'*|*'\"snapshot\":{'*) path=${line#*'\"freeze\":\"'}; case \"$line\" in *'\"snapshot\":{'*) path=${line#*'\"path\":\"'};; esac; path=${path%%'\"'*}; printf 'capture failed' > \"$path.error.part\"; ln \"$path.error.part\" \"$path.error\"; rm \"$path.error.part\";;\n",
            "  esac\n",
            "done\n",
        ),
    );
    path
}

fn wait_log(directory: &Path, kind: &str, pid: u32, pattern: &str) -> String {
    let path = directory.join(format!("{kind}-{pid}"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let contents = std::fs::read_to_string(&path).unwrap_or_default();
        if contents.contains(pattern) {
            return contents;
        }
        assert!(std::time::Instant::now() < deadline, "missing {pattern:?}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn assignment(output: &str, source: Source) -> Assignment {
    Assignment::new(vec![output.to_string()], source)
}

fn apply(assignments: Vec<Assignment>, replace_all: bool) -> ApplyRequest {
    ApplyRequest { assignments, replace_all, policy: None }
}

async fn finish_overlays(manager: &mut Manager) {
    let finished: Vec<RendererReady> = manager
        .overlays
        .iter()
        .map(|overlay| RendererReady {
            pid: overlay.pid(),
            generation: overlay.generation,
            mirror: true,
        })
        .collect();
    for ready in &finished {
        manager.note_ready(ready);
    }
    manager.settle().await;
}

async fn ready(transaction: &mut ApplyTransaction) {
    loop {
        for readiness in transaction.candidate_readiness() {
            assert!(transaction.note_ready(&readiness));
        }
        assert!(transaction.all_ready());
        if !transaction.prepare_next().await.unwrap() {
            break;
        }
    }
}

struct Fixture {
    manager: Manager,
    directory: tempfile::TempDir,
    socket: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = paper_runtime::testing::socket_tempdir();
        let worker = fake_worker(directory.path());
        let backends = BackendPaths::from_executables(worker.clone(), worker);
        let socket = directory.path().join("paper.sock");
        let manager = Manager::with_backends(backends, directory.path().to_path_buf());
        Self { manager, directory, socket }
    }

    async fn commit(&mut self, request: &ApplyRequest) -> Vec<WorkerStatus> {
        let mut transaction = self.manager.begin_apply(request, &self.socket).await.unwrap();
        ready(&mut transaction).await;
        self.manager.commit(transaction).await.unwrap()
    }
}

#[test]
fn span_patch_stop() {
    block_on(async {
        for kind in [SourceKind::Static, SourceKind::Video, SourceKind::WallpaperEngine] {
            let mut fixture = Fixture::new();
            let source = match kind {
                SourceKind::Static => Source::static_file("/wall/one.png"),
                SourceKind::Video => Source::video("/wall/one.mp4"),
                SourceKind::WallpaperEngine => {
                    let project = fixture.directory.path().join("scene");
                    std::fs::create_dir(&project).unwrap();
                    std::fs::write(
                        project.join("project.json"),
                        r#"{"type":"scene","file":"scene.pkg"}"#,
                    )
                    .unwrap();
                    std::fs::write(project.join("scene.pkg"), []).unwrap();
                    Source::wallpaper_engine(project.display().to_string())
                }
            };
            let mut span =
                Assignment::new(vec!["DP-1".into(), "DP-2".into(), "DP-3".into()], source);
            span.fill_mode = FillMode::Span;
            span.mute = false;
            span.volume = 45;
            let first = fixture.commit(&apply(vec![span], false)).await;
            assert_eq!(first.len(), 1);
            assert_eq!(first[0].assignment.outputs, ["DP-1", "DP-2", "DP-3"]);
            let original_pid = first[0].pid;
            let args = wait_log(fixture.directory.path(), "args", original_pid, "DP-1,DP-2,DP-3");
            assert!(args.contains("--fill-mode\nspan"));

            let next = apply(vec![assignment("DP-1", Source::static_file("/wall/two.png"))], false);
            let mut transaction =
                fixture.manager.begin_apply(&next, &fixture.socket).await.unwrap();
            assert_eq!(fixture.manager.status()[0].pid, original_pid);
            ready(&mut transaction).await;
            let patched = fixture.manager.commit(transaction).await.unwrap();
            assert_eq!(patched.len(), 2);
            let remaining =
                patched.iter().find(|entry| entry.assignment.outputs == ["DP-2", "DP-3"]).unwrap();
            assert_ne!(remaining.pid, original_pid);
            assert!(
                wait_log(fixture.directory.path(), "args", remaining.pid, "DP-2,DP-3")
                    .contains("--fill-mode\nspan")
            );

            let stop = StopRequest { outputs: vec!["DP-2".into()] };
            let (mut transaction, count) =
                fixture.manager.begin_stop(&stop, &fixture.socket).await.unwrap().unwrap();
            assert_eq!(count, 1);
            assert_eq!(fixture.manager.status().len(), 2);
            ready(&mut transaction).await;
            let stopped = fixture.manager.commit(transaction).await.unwrap();
            assert_eq!(stopped.len(), 2);
            assert!(stopped.iter().any(|entry| entry.assignment.outputs == ["DP-1"]));
            let final_worker =
                stopped.iter().find(|entry| entry.assignment.outputs == ["DP-3"]).unwrap();
            assert!(
                wait_log(fixture.directory.path(), "args", final_worker.pid, "DP-3")
                    .contains("--fill-mode\nspan")
            );
            assert!(stopped.iter().all(|entry| !entry.assignment.outputs.contains(&"DP-2".into())));
        }
    });
}

#[test]
fn span_groups_compatible_assignments() {
    let source = Source::video("/wall/one.mp4");
    let mut first = assignment("DP-1", source.clone());
    first.fill_mode = FillMode::Span;
    first.mute = false;
    first.volume = 45;
    let mut second = assignment("DP-2", source.clone());
    second.fill_mode = FillMode::Span;
    second.mute = true;
    second.volume = 100;
    let grouped = expand(&[first.clone(), second.clone()], None);
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0].0.outputs, ["DP-1", "DP-2"]);
    assert!(!grouped[0].0.mute);
    assert_eq!(grouped[0].0.volume, 45);

    let mut different_source = second.clone();
    different_source.source = Source::video("/wall/two.mp4");
    let mut different_mode = second.clone();
    different_mode.fill_mode = FillMode::Fit;
    assert_eq!(expand(&[first.clone(), different_source], None).len(), 2);
    assert_eq!(expand(&[first.clone(), different_mode], None).len(), 2);
    first.fill_mode = FillMode::Fill;
    second.fill_mode = FillMode::Fill;
    assert_eq!(expand(&[first, second], None).len(), 2);
}

fn shared_source(fixture: &Fixture, family: &str) -> Source {
    match family {
        "static" => Source::static_file("/wall/one.png"),
        "video" => Source::video("/wall/one.mp4"),
        _ => {
            let project = fixture.directory.path().join("project");
            std::fs::create_dir(&project).unwrap();
            let (kind, file) =
                if family == "scene" { ("scene", "scene.pkg") } else { ("video", "clip.mp4") };
            std::fs::write(
                project.join("project.json"),
                serde_json::json!({"type":kind,"file":file}).to_string(),
            )
            .unwrap();
            std::fs::write(project.join(file), []).unwrap();
            Source::wallpaper_engine(project.display().to_string())
        }
    }
}

#[test]
fn shared_destinations() {
    block_on(async {
        for mode in [FillMode::Fill, FillMode::Fit] {
            for family in ["static", "video", "scene", "wevideo"] {
                let mut fixture = Fixture::new();
                let source = shared_source(&fixture, family);
                let assignments = ["DP-1", "DP-2", "DP-3"].map(|output| {
                    let mut item = assignment(output, source.clone());
                    item.fill_mode = mode;
                    item
                });
                let mut request = apply(assignments.to_vec(), true);
                request.policy =
                    Some(RendererPolicy { shared_outputs: Some(true), ..Default::default() });
                let status = fixture.commit(&request).await;
                assert_eq!(status.len(), assignments.len());
                assert_eq!(
                    status.iter().map(|worker| worker.pid).collect::<BTreeSet<_>>().len(),
                    1
                );
                for (actual, expected) in status.iter().zip(&assignments) {
                    assert_eq!(&actual.assignment, expected);
                }
                wait_log(fixture.directory.path(), "args", status[0].pid, "DP-1,DP-2,DP-3");
                fixture.manager.stop(&StopRequest { outputs: Vec::new() }).await.unwrap();
            }
        }
    });
}

#[test]
fn shared_transition_origins() {
    block_on(async {
        for family in ["video", "wevideo", "scene"] {
            let mut fixture = Fixture::new();
            let source = shared_source(&fixture, family);
            let assignments =
                [("DP-1", "/wall/old-a.png"), ("DP-2", "/wall/old-b.png")].map(|(output, from)| {
                    let mut item = assignment(output, source.clone());
                    item.transition =
                        Some(TransitionPolicy { from: Some(from.into()), ..Default::default() });
                    item
                });
            let mut request = apply(assignments.to_vec(), true);
            request.policy =
                Some(RendererPolicy { shared_outputs: Some(true), ..Default::default() });
            let status = fixture.commit(&request).await;
            assert_eq!(status[0].pid, status[1].pid);
            assert!(fixture.manager.overlays.is_empty());
            assert!(fixture.manager.workers[0].take_hold.is_none());
            assert_eq!(
                transition_origins(&fixture, status[0].pid),
                [
                    ("DP-1".into(), "/wall/old-a.png".into()),
                    ("DP-2".into(), "/wall/old-b.png".into())
                ]
                .into()
            );
            let args = wait_log(fixture.directory.path(), "args", status[0].pid, "DP-1,DP-2");
            assert_eq!(args.lines().next(), Some("DP-1,DP-2"));
            fixture.manager.stop(&StopRequest::default()).await.unwrap();
        }
    });
}

fn transition_origins(fixture: &Fixture, pid: u32) -> BTreeMap<String, String> {
    let env = wait_log(fixture.directory.path(), "env", pid, paper_control::TRANSITION_SOURCES_ENV);
    let prefix = format!("{}=", paper_control::TRANSITION_SOURCES_ENV);
    let value = env.lines().find_map(|line| line.strip_prefix(&prefix)).unwrap();
    serde_json::from_str(value).unwrap()
}

#[test]
fn shared_members_rollback() {
    block_on(async {
        let mut fixture = Fixture::new();
        let mut first = assignment("DP-1", Source::video("/wall/one.mp4"));
        first.mute = false;
        first.volume = 45;
        let mut second = first.clone();
        second.outputs = vec!["DP-2".into()];
        second.mute = true;
        let locked = assignment("DP-3", Source::static_file("/wall/locked.png"));
        let mut request = apply(vec![first, second.clone(), locked], true);
        request.policy = Some(RendererPolicy { shared_outputs: Some(true), ..Default::default() });
        let initial = fixture.commit(&request).await;
        for worker in &initial {
            wait_log(fixture.directory.path(), "args", worker.pid, &worker.assignment.outputs[0]);
        }
        let patch = apply(vec![assignment("DP-1", Source::video("/wall/two.mp4"))], false);
        let mut pending = fixture.manager.begin_apply(&patch, &fixture.socket).await.unwrap();
        ready(&mut pending).await;
        pending.rollback().await;
        assert_eq!(
            fixture.manager.status().iter().map(|worker| worker.pid).collect::<Vec<_>>(),
            initial.iter().map(|worker| worker.pid).collect::<Vec<_>>()
        );
        let changed = fixture.commit(&patch).await;
        let retained = changed.iter().find(|worker| worker.assignment.outputs == ["DP-2"]).unwrap();
        assert_eq!(retained.assignment, second);
        assert_eq!(
            changed.iter().find(|worker| worker.assignment.outputs == ["DP-3"]).unwrap().pid,
            initial[2].pid
        );
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn shared_global_unmute() {
    block_on(async {
        for volume in [45, 100] {
            let mut fixture = Fixture::new();
            let mut first = assignment("DP-1", Source::video("/wall/one.mp4"));
            first.mute = true;
            first.volume = 45;
            let mut second = first.clone();
            second.outputs = vec!["DP-2".into()];
            second.volume = volume;
            let mut request = apply(vec![first, second], true);
            request.policy =
                Some(RendererPolicy { shared_outputs: Some(true), ..Default::default() });
            let initial = fixture.commit(&request).await;
            assert_eq!(initial[0].pid == initial[1].pid, volume == 45);
            for mute in [false, true] {
                let (updated, status) = fixture
                    .manager
                    .audio(&AudioSetRequest { mute: Some(mute), ..Default::default() })
                    .await
                    .unwrap();
                assert_eq!(updated, initial.len());
                for (worker, before) in status.iter().zip(&initial) {
                    assert_eq!(worker.pid, before.pid);
                    assert_eq!(worker.assignment.volume, before.assignment.volume);
                    assert_eq!(worker.assignment.mute, mute);
                    wait_log(
                        fixture.directory.path(),
                        "args",
                        worker.pid,
                        &worker.assignment.outputs[0],
                    );
                }
            }
            fixture.manager.stop(&StopRequest::default()).await.unwrap();
        }
    });
}

#[test]
fn shared_pause_and_stop() {
    block_on(async {
        let mut fixture = Fixture::new();
        let assignments = ["DP-1", "DP-2", "DP-3"]
            .map(|output| assignment(output, Source::video("/wall/one.mp4")));
        let mut request = apply(assignments.to_vec(), true);
        request.policy = Some(RendererPolicy { shared_outputs: Some(true), ..Default::default() });
        let status = fixture.commit(&request).await;
        let pid = status[0].pid;
        assert!(fixture.manager.begin_pause(&fixture.socket).await.unwrap().is_none());
        assert!(fixture.manager.paused());
        assert!(fixture.manager.status().iter().all(|worker| worker.pid == pid));
        assert!(fixture.manager.begin_resume(&fixture.socket).await.unwrap().is_none());
        let commands = wait_log(fixture.directory.path(), "stdin", pid, "\"pause\":true");
        assert!(!commands.contains("freeze"));
        let stop = StopRequest { outputs: vec!["DP-2".into()] };
        assert!(fixture.manager.begin_stop(&stop, &fixture.socket).await.unwrap().is_none());
        assert_eq!(fixture.manager.stop(&stop).await.unwrap(), 1);
        let status = fixture.manager.status();
        assert_eq!(
            status.iter().map(|worker| worker.assignment.outputs[0].as_str()).collect::<Vec<_>>(),
            ["DP-1", "DP-3"]
        );
        assert!(status.iter().all(|worker| worker.pid == pid));
        wait_log(fixture.directory.path(), "stdin", pid, "\"outputs\":[\"DP-1\",\"DP-3\"]");
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn span_mixed_hints_cut() {
    let mut first = assignment("DP-1", Source::video("/wall/new.mp4"));
    first.fill_mode = FillMode::Span;
    first.transition = Some(TransitionPolicy {
        drawing_source: None,
        drawing: None,
        from: Some("/wall/old-one.mp4".into()),
        ..Default::default()
    });
    let mut second = first.clone();
    second.outputs = vec!["DP-2".into()];
    second.transition.as_mut().unwrap().from = Some("/wall/old-two.mp4".into());

    let cut = expand(&[first.clone(), second.clone()], None);
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].0.outputs, ["DP-1", "DP-2"]);
    assert!(cut[0].0.transition.is_none());

    second.transition = first.transition.clone();
    let fade = expand(&[first, second], None);
    assert_eq!(fade.len(), 1);
    assert_eq!(fade[0].0.transition.as_ref().unwrap().from.as_deref(), Some("/wall/old-one.mp4"));
}

#[test]
fn span_mixed_incumbents_cut() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(
                vec![
                    assignment("DP-1", Source::video("/wall/old-one.mp4")),
                    assignment("DP-2", Source::video("/wall/old-two.mp4")),
                ],
                true,
            ))
            .await;
        let mut wildcard = assignment("*", Source::video("/wall/another.mp4"));
        wildcard.transition = Some(TransitionPolicy::default());
        let error = fixture
            .manager
            .begin_apply(&apply(vec![wildcard], true), &fixture.socket)
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("explicit from hint"));
        let mut span =
            Assignment::new(vec!["DP-1".into(), "DP-2".into()], Source::video("/wall/new.mp4"));
        span.fill_mode = FillMode::Span;
        span.transition = Some(TransitionPolicy::default());
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![span], true), &fixture.socket).await.unwrap();
        assert_eq!(transaction.candidates.len(), 1);
        assert!(transaction.candidates[0].assignment.transition.is_none());
        ready(&mut transaction).await;
        let status = fixture.manager.commit(transaction).await.unwrap();
        assert_eq!(status[0].assignment.outputs, ["DP-1", "DP-2"]);
        let args = wait_log(fixture.directory.path(), "args", status[0].pid, "DP-1,DP-2");
        assert!(args.contains("--fill-mode\nspan"));
        assert!(!args.contains("--transition-from"));
    });
}

#[test]
fn span_missing_preview_cut() {
    block_on(async {
        let mut fixture = Fixture::new();
        let project = fixture.directory.path().join("scene");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("project.json"), r#"{"type":"scene","file":"scene.pkg"}"#)
            .unwrap();
        std::fs::write(project.join("scene.pkg"), []).unwrap();
        fixture
            .commit(&apply(
                vec![assignment("DP-1", Source::wallpaper_engine(project.display().to_string()))],
                true,
            ))
            .await;

        let mut span =
            Assignment::new(vec!["DP-1".into(), "DP-2".into()], Source::video("/wall/new.mp4"));
        span.fill_mode = FillMode::Span;
        span.transition = Some(TransitionPolicy::default());
        let transaction =
            fixture.manager.begin_apply(&apply(vec![span], true), &fixture.socket).await.unwrap();
        assert_eq!(transaction.candidates.len(), 1);
        assert!(transaction.candidates[0].assignment.transition.is_none());
        transaction.rollback().await;

        std::fs::write(project.join("preview.gif"), b"gif").unwrap();
        let mut span =
            Assignment::new(vec!["DP-1".into(), "DP-2".into()], Source::video("/wall/new.mp4"));
        span.fill_mode = FillMode::Span;
        span.transition = Some(TransitionPolicy::default());
        let transaction =
            fixture.manager.begin_apply(&apply(vec![span], true), &fixture.socket).await.unwrap();
        assert!(transaction.candidates[0].assignment.transition.is_some());
        transaction.rollback().await;
    });
}

#[test]
fn span_spawn_failure() {
    block_on(async {
        let mut fixture = Fixture::new();
        let mut span = Assignment::new(
            vec!["DP-1".into(), "DP-2".into()],
            Source::static_file("/wall/one.png"),
        );
        span.fill_mode = FillMode::Span;
        let first = fixture.commit(&apply(vec![span], false)).await;
        let original_pid = first[0].pid;
        wait_log(fixture.directory.path(), "args", original_pid, "DP-1");
        std::fs::remove_file(fixture.directory.path().join("worker")).unwrap();

        let replacement =
            apply(vec![assignment("DP-1", Source::static_file("/wall/two.png"))], false);
        assert!(fixture.manager.begin_apply(&replacement, &fixture.socket).await.is_err());
        assert_eq!(fixture.manager.status()[0].pid, original_pid);
        assert!(
            fixture
                .manager
                .begin_stop(&StopRequest { outputs: vec!["DP-1".into()] }, &fixture.socket)
                .await
                .is_err()
        );
        assert_eq!(fixture.manager.status()[0].pid, original_pid);
    });
}

#[test]
fn span_pause_resume() {
    block_on(async {
        let mut fixture = Fixture::new();
        let mut assignment = Assignment::new(
            vec!["DP-1".into(), "DP-2".into(), "DP-3".into()],
            Source::video("/wall/one.mp4"),
        );
        assignment.fill_mode = FillMode::Span;
        let initial = fixture.commit(&apply(vec![assignment], false)).await;
        let initial_pid = initial[0].pid;

        let mut pause = fixture.manager.begin_pause(&fixture.socket).await.unwrap().unwrap();
        ready(&mut pause).await;
        let paused = fixture.manager.commit_pause(pause).await.unwrap();
        assert_eq!(paused.len(), 1);
        assert_ne!(paused[0].pid, initial_pid);
        assert_eq!(paused[0].assignment.outputs, ["DP-1", "DP-2", "DP-3"]);

        let mut resume = fixture.manager.begin_resume(&fixture.socket).await.unwrap().unwrap();
        ready(&mut resume).await;
        let resumed = fixture.manager.commit_resume(resume).await.unwrap();
        assert_eq!(resumed.len(), 1);
        assert_ne!(resumed[0].pid, paused[0].pid);
        assert_eq!(resumed[0].assignment.outputs, ["DP-1", "DP-2", "DP-3"]);
    });
}

#[test]
fn patch_vs_replace_all() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;
        let first_pid = fixture.manager.status()[0].pid;

        fixture
            .commit(&apply(vec![assignment("DP-2", Source::video("/wall/two.mp4"))], false))
            .await;
        let status = fixture.manager.status();
        assert_eq!(status.len(), 2);
        assert!(status.iter().any(|entry| entry.pid == first_pid));

        let replacement =
            apply(vec![assignment("HDMI-A-1", Source::video("/wall/three.mp4"))], true);
        let mut transaction =
            fixture.manager.begin_apply(&replacement, &fixture.socket).await.unwrap();
        assert_eq!(fixture.manager.status().len(), 2);
        ready(&mut transaction).await;
        fixture.manager.commit(transaction).await.unwrap();
        let status = fixture.manager.status();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].assignment.outputs, ["HDMI-A-1"]);
    });
}

#[test]
fn rollback_keeps_prior() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;
        let first_pid = fixture.manager.status()[0].pid;

        let replacement = apply(
            vec![
                assignment("DP-1", Source::video("/wall/two.mp4")),
                assignment("DP-2", Source::static_file("/wall/three.png")),
            ],
            false,
        );
        let transaction = fixture.manager.begin_apply(&replacement, &fixture.socket).await.unwrap();
        transaction.rollback().await;
        let status = fixture.manager.status();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].pid, first_pid);
        assert_eq!(status[0].assignment.source.path, "/wall/one.png");
    });
}

#[test]
fn spawn_failure_keeps_incumbents() {
    block_on(async {
        let temp = paper_runtime::testing::socket_tempdir();
        let worker = fake_worker(temp.path());
        let missing = temp.path().join("missing-worker");
        let backends = BackendPaths::from_executables(missing, worker);
        let mut manager = Manager::with_backends(backends, temp.path().to_path_buf());
        let socket = temp.path().join("paper.sock");

        let initial = apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false);
        let mut transaction = manager.begin_apply(&initial, &socket).await.unwrap();
        ready(&mut transaction).await;
        manager.commit(transaction).await.unwrap();
        let first_pid = manager.status()[0].pid;

        let mixed = apply(
            vec![
                assignment("DP-1", Source::static_file("/wall/two.png")),
                assignment("DP-2", Source::video("/wall/three.mp4")),
            ],
            false,
        );
        let error = manager.begin_apply(&mixed, &socket).await.err().unwrap();
        assert!(error.to_string().contains("video media capability requires skwd-wall-vk"));
        let status = manager.status();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].pid, first_pid);
    });
}

#[test]
fn missing_still_replacement_keeps_video_incumbent() {
    block_on(async {
        let temp = paper_runtime::testing::socket_tempdir();
        let worker = fake_worker(temp.path());
        let missing = temp.path().join("missing-still-worker");
        let backends = BackendPaths::from_executables(worker, missing);
        let mut manager = Manager::with_backends(backends, temp.path().to_path_buf());
        let socket = temp.path().join("paper.sock");

        let initial = apply(vec![assignment("DP-1", Source::video("/wall/one.mp4"))], false);
        let mut transaction = manager.begin_apply(&initial, &socket).await.unwrap();
        ready(&mut transaction).await;
        manager.commit(transaction).await.unwrap();
        let first_pid = manager.status()[0].pid;

        let replacement =
            apply(vec![assignment("DP-1", Source::static_file("/wall/two.png"))], false);
        let error = manager.begin_apply(&replacement, &socket).await.err().unwrap();
        assert!(
            error.to_string().contains("static image media capability requires skwd-wall-still")
        );
        let status = manager.status();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].pid, first_pid);
        assert_eq!(status[0].assignment.source.path, "/wall/one.mp4");
    });
}

#[test]
fn stop_one_or_all() {
    block_on(async {
        let mut fixture = Fixture::new();
        let request = apply(
            vec![
                assignment("DP-1", Source::static_file("/wall/one.png")),
                assignment("DP-2", Source::static_file("/wall/two.png")),
            ],
            false,
        );
        fixture.commit(&request).await;
        assert_eq!(
            fixture.manager.stop(&StopRequest { outputs: vec!["DP-1".into()] }).await.unwrap(),
            1
        );
        assert_eq!(fixture.manager.status()[0].assignment.outputs, ["DP-2"]);
        assert_eq!(fixture.manager.stop(&StopRequest::default()).await.unwrap(), 1);
        assert!(fixture.manager.is_empty());
    });
}

const PLAYHEAD: paper_control::Playhead = paper_control::Playhead {
    position_ms: 0,
    at_ms: 0,
    duration_ms: 6_000,
    paused: false,
    rate_permille: paper_control::UNIT_RATE_PERMILLE,
};

fn leave_playheads(dir: &Path, pid: u32) {
    paper_control::write_playhead(dir, pid, None, PLAYHEAD).unwrap();
    paper_control::write_playhead(dir, pid, Some("DP-1"), PLAYHEAD).unwrap();
}

async fn playing_video() -> (Fixture, u32) {
    let mut fixture = Fixture::new();
    let video = assignment("DP-1", Source::video("/wall/one.mp4"));
    fixture.commit(&apply(vec![video], false)).await;
    let pid = fixture.manager.status()[0].pid;
    leave_playheads(fixture.directory.path(), pid);
    (fixture, pid)
}

fn playheads_gone(dir: &Path, pid: u32) -> bool {
    paper_control::read_playhead(dir, pid, None).is_none()
        && paper_control::read_playhead(dir, pid, Some("DP-1")).is_none()
}

#[test]
fn stop_drops_playheads() {
    block_on(async {
        let (mut fixture, pid) = playing_video().await;
        assert_eq!(fixture.manager.stop(&StopRequest::default()).await.unwrap(), 1);
        assert!(playheads_gone(fixture.directory.path(), pid));
    });
}

#[test]
fn pause_drops_playheads() {
    block_on(async {
        let (mut fixture, pid) = playing_video().await;
        let mut pause = fixture.manager.begin_pause(&fixture.socket).await.unwrap().unwrap();
        ready(&mut pause).await;
        let paused = fixture.manager.commit_pause(pause).await.unwrap();
        assert_ne!(paused[0].pid, pid);
        assert!(playheads_gone(fixture.directory.path(), pid));
    });
}

#[test]
fn exited_worker_drops_playheads() {
    block_on(async {
        let (mut fixture, pid) = playing_video().await;
        fixture.manager.workers[0].child.kill().await.unwrap();
        fixture.manager.refresh().unwrap();
        assert!(fixture.manager.status().iter().all(|worker| worker.pid != pid));
        assert!(playheads_gone(fixture.directory.path(), pid));
    });
}

#[test]
fn pause_freeze_resume() {
    block_on(async {
        let mut fixture = Fixture::new();
        let mut initial = assignment("DP-1", Source::video("/wall/one.mp4"));
        initial.layer = Layer::Top;
        fixture.commit(&apply(vec![initial], false)).await;
        let first_pid = fixture.manager.status()[0].pid;
        let mut pause = fixture.manager.begin_pause(&fixture.socket).await.unwrap().unwrap();
        ready(&mut pause).await;
        let paused = fixture.manager.commit_pause(pause).await.unwrap();
        assert!(fixture.manager.paused());
        wait_log(fixture.directory.path(), "stdin", first_pid, "\"freeze\":");
        assert_ne!(paused[0].pid, first_pid);
        assert_eq!(paused[0].assignment.source.path, "/wall/one.mp4");
        let frozen_args = wait_log(fixture.directory.path(), "args", paused[0].pid, ".ppm");
        let frozen_path = PathBuf::from(frozen_args.lines().nth(1).unwrap());
        assert!(frozen_path.is_file());
        assert!(frozen_args.contains("--layer\ntop\n"));

        let mut replacement_assignment = assignment("DP-1", Source::video("/wall/two.mp4"));
        replacement_assignment.transition = Some(TransitionPolicy::default());
        let replacement = apply(vec![replacement_assignment], false);
        assert!(fixture.manager.begin_apply(&replacement, &fixture.socket).await.is_err());

        let mut resume = fixture.manager.begin_resume(&fixture.socket).await.unwrap().unwrap();
        ready(&mut resume).await;
        let resumed = fixture.manager.commit_resume(resume).await.unwrap();
        assert!(!fixture.manager.paused());
        assert_eq!(resumed[0].assignment.source.path, "/wall/one.mp4");
        assert!(!frozen_path.exists());

        let mut transaction =
            fixture.manager.begin_apply(&replacement, &fixture.socket).await.unwrap();
        ready(&mut transaction).await;
        let status = fixture.manager.commit(transaction).await.unwrap();
        assert_eq!(status.len(), 1);
        assert!(status[0].assignment.transition.is_none());
        assert_eq!(status[0].assignment.source.path, "/wall/two.mp4");
    });
}

#[test]
fn freeze_failure_unpauses() {
    block_on(async {
        let directory = paper_runtime::testing::socket_tempdir();
        let worker = freeze_error_worker(directory.path());
        let backends = BackendPaths::from_executables(worker.clone(), worker);
        let mut manager = Manager::with_backends(backends, directory.path().to_path_buf());
        let socket = directory.path().join("paper.sock");
        let initial = apply(vec![assignment("DP-1", Source::video("/wall/one.mp4"))], false);
        let mut transaction = manager.begin_apply(&initial, &socket).await.unwrap();
        ready(&mut transaction).await;
        let status = manager.commit(transaction).await.unwrap();
        let pid = status[0].pid;

        let error = match manager.begin_pause(&socket).await {
            Err(error) => error.to_string(),
            Ok(_) => panic!("freeze capture unexpectedly succeeded"),
        };
        assert_eq!(error, "capture failed");
        assert!(!manager.paused());
        assert_eq!(manager.status()[0].pid, pid);
        wait_log(directory.path(), "stdin", pid, "\"pause\":false");
    });
}

#[test]
fn audio_updates_state() {
    block_on(async {
        let mut fixture = Fixture::new();
        let request = apply(
            vec![
                assignment("DP-1", Source::video("/wall/one.mp4")),
                assignment("DP-2", Source::static_file("/wall/two.png")),
            ],
            false,
        );
        fixture.commit(&request).await;
        let dynamic_pid = fixture
            .manager
            .status()
            .into_iter()
            .find(|status| status.assignment.outputs == ["DP-1"])
            .unwrap()
            .pid;

        let update = AudioSetRequest {
            duck: None,
            outputs: vec!["DP-1".into(), "DP-2".into()],
            mute: Some(false),
            volume: Some(42),
            system_audio: Some(false),
        };
        let (updated, status) = fixture.manager.audio(&update).await.unwrap();
        assert_eq!(updated, 2);
        assert!(status.iter().all(|entry| !entry.assignment.mute));
        assert!(status.iter().all(|entry| entry.assignment.volume == 42));
        let input = wait_log(fixture.directory.path(), "stdin", dynamic_pid, "\"volume\":42");
        assert!(input.contains("\"mute\":false"));
        assert!(input.contains("\"system_audio\":false"));
        assert!(status.iter().all(|entry| entry.assignment.system_audio == Some(false)));
    });
}

#[test]
fn policy_inheritance() {
    block_on(async {
        let mut fixture = Fixture::new();
        let policy = RendererPolicy {
            shared_outputs: None,
            transition_fps: Some(120),
            load_timeout_ms: Some(30_000),
            surface: None,
            idle_seconds: Some(30),
            transitions_enabled: Some(true),
            sand: Some(SandPolicy {
                quality: Some(SandQuality::Low),
                fps: Some(24),
                ..Default::default()
            }),
            scene: Some(ScenePolicy { fps: Some(60), strict: Some(true), ..Default::default() }),
            output_fps: [("DP-1".into(), 60)].into(),
            software_decode: Some(true),
        };
        let mut initial = apply(vec![assignment("DP-1", Source::video("/wall/one.mp4"))], false);
        initial.policy = Some(policy.clone());
        let status = fixture.commit(&initial).await;
        let environment =
            wait_log(fixture.directory.path(), "env", status[0].pid, "SKWD_PAPER_IDLE_SEC=30");
        assert!(environment.contains("SKWD_PAPER_SAND_QUALITY=low"));
        assert!(environment.contains("SKWD_PAPER_LOAD_TIMEOUT_MS=30000"));
        assert!(environment.contains("SKWD_PAPER_SAND_FPS=24"));
        assert!(environment.contains("SKWD_PAPER_TRANSITION_FPS=120"));
        assert!(environment.contains("SKWD_PAPER_WE_FPS=60"));
        assert!(environment.contains("SKWD_VK_SCENE_STRICT=1"));
        assert!(environment.contains("SKWD_PAPER_OUTPUT_FPS=DP-1=60"));
        assert!(environment.contains("SKWD_VK_DECODE=sw"));
        assert_eq!(fixture.manager.policy(), Some(policy.clone()));

        let mut changed = apply(vec![assignment("DP-2", Source::video("/wall/two.mp4"))], false);
        changed.policy = Some(RendererPolicy { idle_seconds: Some(60), ..Default::default() });
        assert!(fixture.manager.begin_apply(&changed, &fixture.socket).await.is_err());

        let inherited = apply(vec![assignment("DP-2", Source::video("/wall/two.mp4"))], false);
        let status = fixture.commit(&inherited).await;
        let second = status.iter().find(|status| status.assignment.outputs == ["DP-2"]).unwrap();
        wait_log(fixture.directory.path(), "env", second.pid, "SKWD_PAPER_IDLE_SEC=30");
    });
}

#[test]
fn sand_primary_scope() {
    block_on(async {
        let mut fixture = Fixture::new();
        let transition = Some(TransitionPolicy {
            drawing_source: None,
            drawing: None,
            analysis: None,
            fps: None,
            from: Some("/wall/old.png".into()),
            effect: Some("sand-donut".into()),
            duration_ms: Some(800),
            start_ms: None,
            colours: None,
            titles: paper_control::TransitionTitles::default(),
            references: paper_control::TransitionReferences::default(),
            not_before_ms: None,
            notice_ms: None,
            shown: std::collections::BTreeMap::new(),
        });
        let mut first = assignment("DP-1", Source::video("/wall/new.mp4"));
        first.transition.clone_from(&transition);
        let mut second = assignment("DP-2", Source::video("/wall/new.mp4"));
        second.transition = transition;
        let mut request = apply(vec![first, second], true);
        request.policy = Some(RendererPolicy {
            sand: Some(SandPolicy {
                scope: Some(SandScope::Primary),
                primary: Some("DP-2".into()),
                ..Default::default()
            }),
            ..Default::default()
        });

        let status = fixture.commit(&request).await;
        let first = status.iter().find(|status| status.assignment.outputs == ["DP-1"]).unwrap();
        let second = status.iter().find(|status| status.assignment.outputs == ["DP-2"]).unwrap();
        let first_args = wait_log(fixture.directory.path(), "args", first.pid, "--persist");
        let second_args =
            wait_log(fixture.directory.path(), "args", second.pid, "--transition-from");
        assert!(!first_args.contains("--transition-from"));
        assert!(second_args.contains("--shader\nsand-donut"));
    });
}

#[test]
fn sand_primary_fallback() {
    let transition = Some(TransitionPolicy {
        drawing_source: None,
        drawing: None,
        effect: Some("sand-donut".into()),
        ..Default::default()
    });
    let mut first = assignment("DP-4", Source::static_file("/wall/new.png"));
    first.transition.clone_from(&transition);
    let mut second = assignment("eDP-1", Source::static_file("/wall/new.png"));
    second.transition = transition;
    let policy = RendererPolicy {
        sand: Some(SandPolicy {
            scope: Some(SandScope::Primary),
            primary: Some("e-DP1".into()),
            ..Default::default()
        }),
        ..Default::default()
    };

    assert_eq!(
        primary_sand_transition_output(Some(&policy), &[first, second]).as_deref(),
        Some("DP-4")
    );
}

#[test]
fn sand_primary_ignores_fade() {
    let mut first = assignment("DP-1", Source::video("/wall/new.mp4"));
    first.transition =
        Some(TransitionPolicy { drawing: None, effect: Some("fade".into()), ..Default::default() });
    let policy = RendererPolicy {
        sand: Some(SandPolicy {
            scope: Some(SandScope::Primary),
            primary: Some("DP-1".into()),
            ..Default::default()
        }),
        ..Default::default()
    };

    assert_eq!(primary_sand_transition_output(Some(&policy), &[first]), None);
}

#[test]
fn transition_from_incumbent() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;

        let mut next = assignment("DP-1", Source::video("/wall/two.mp4"));
        next.transition = Some(TransitionPolicy {
            drawing_source: None,
            drawing: None,
            analysis: None,
            fps: None,
            from: None,
            effect: Some("fade".into()),
            duration_ms: Some(800),
            start_ms: None,
            colours: None,
            titles: paper_control::TransitionTitles::default(),
            references: paper_control::TransitionReferences::default(),
            not_before_ms: None,
            notice_ms: None,
            shown: std::collections::BTreeMap::new(),
        });
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![next], false), &fixture.socket).await.unwrap();
        ready(&mut transaction).await;
        let status = fixture.manager.commit(transaction).await.unwrap();
        let args = wait_log(fixture.directory.path(), "args", status[0].pid, "--transition-from");
        assert!(args.contains("--persist\n"));
        assert!(args.contains("/wall/one.png"));
        assert!(args.contains("--duration-ms\n800"));
    });
}

#[test]
fn reveal_follows_overlay() {
    block_on(async {
        let mut fixture = Fixture::new();
        let initial = fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![next], false), &fixture.socket).await.unwrap();
        let steady = transaction.candidates[0].pid();
        let args = wait_log(fixture.directory.path(), "args", steady, "--persist");
        assert!(args.contains("/wall/two.png"));
        assert!(args.contains("--layer\nbackground"));
        let env = wait_log(fixture.directory.path(), "env", steady, "SKWD_PAPER_SIGNAL_MAPPED=1");
        assert!(env.contains("SKWD_PAPER_PREPARE_HIDDEN=1"));
        assert!(transaction.overlays.is_empty());
        assert!(!transaction.can_advance());
        assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
        let still = transaction.candidate_readiness();
        assert!(transaction.note_mapped(&still[0]));
        assert!(transaction.can_advance());
        assert!(transaction.prepare_next().await.unwrap());
        let overlay = transaction.candidates[0].pid();
        let args = wait_log(fixture.directory.path(), "args", overlay, "--transition-hold");
        assert!(args.contains("--transition-from\n/wall/one.png"));
        assert!(args.contains("--layer\nbackground"));
        assert!(!args.contains("--persist"));
        assert!(!transaction.can_advance());
        for notification in transaction.candidate_readiness() {
            transaction.note_ready(&notification);
        }
        assert!(!transaction.can_advance());
        assert!(transaction.note_ready(&still[0]));
        assert!(transaction.can_advance());
        assert!(!transaction.prepare_next().await.unwrap());
        assert_eq!(transaction.candidates[0].pid(), steady);
        assert_eq!(transaction.overlays[0].pid(), overlay);
        assert!(transaction.all_ready());
        let status = fixture.manager.commit(transaction).await.unwrap();
        assert_eq!(status[0].pid, steady);
        assert!(status[0].assignment.transition.is_none());
        wait_log(fixture.directory.path(), "stdin", overlay, "\"pause\":false");
        assert!(!fixture.directory.path().join(format!("stdin-{steady}")).exists());
        assert!(alive(initial[0].pid));
        finish_overlays(&mut fixture.manager).await;
        wait_log(fixture.directory.path(), "stdin", steady, "\"reveal\":true");
        assert!(alive(initial[0].pid) && alive(overlay));
        let revealed =
            RendererReady { pid: steady, generation: status[0].generation, mirror: true };
        fixture.manager.note_ready(&revealed);
        fixture.manager.settle().await;
        wait_log(fixture.directory.path(), "stdin", initial[0].pid, "\"blank\":true");
        assert!(alive(initial[0].pid) && alive(overlay));
        fixture.manager.note_ready(&RendererReady {
            pid: initial[0].pid,
            generation: initial[0].generation,
            mirror: true,
        });
        fixture.manager.settle().await;
        assert!(!alive(initial[0].pid) && !alive(overlay));
        assert!(fixture.manager.overlays.is_empty());
        assert_eq!(fixture.manager.status()[0].pid, steady);
    });
}

struct Revealing {
    initial: WorkerStatus,
    steady: u32,
    overlay: u32,
}

async fn revealing(fixture: &mut Fixture) -> Revealing {
    let initial = fixture
        .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
        .await
        .remove(0);
    let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
    next.transition = Some(TransitionPolicy::default());
    let steady = fixture.commit(&apply(vec![next], false)).await[0].pid;
    let overlay = fixture.manager.overlays[0].pid();
    finish_overlays(&mut fixture.manager).await;
    wait_log(fixture.directory.path(), "stdin", steady, "\"reveal\":true");
    Revealing { initial, steady, overlay }
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[test]
fn reveal_failure_restores() {
    block_on(async {
        let mut fixture = Fixture::new();
        let Revealing { initial, steady, overlay } = revealing(&mut fixture).await;
        let kill = std::process::Command::new("kill").args(["-KILL", &steady.to_string()]).status();
        assert!(kill.unwrap().success());
        while fixture.manager.workers.iter_mut().all(|worker| worker.exited().unwrap().is_none()) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        fixture.manager.refresh().unwrap();
        fixture.manager.settle().await;
        let status = fixture.manager.status();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].pid, initial.pid);
        assert_eq!(status[0].assignment.source.path, "/wall/one.png");
        assert!(alive(initial.pid) && !alive(overlay));
        assert!(fixture.manager.overlays.is_empty());
        let commands = std::fs::read_to_string(
            fixture.directory.path().join(format!("stdin-{}", initial.pid)),
        )
        .unwrap_or_default();
        assert!(!commands.contains("blank"));
    });
}

#[test]
fn hung_reveal_restores() {
    block_on(async {
        let mut fixture = Fixture::new();
        let Revealing { initial, steady, overlay } = revealing(&mut fixture).await;
        let started = std::time::Instant::now();
        let stop = std::process::Command::new("kill").args(["-STOP", &steady.to_string()]).status();
        assert!(stop.unwrap().success());
        tokio::time::sleep(paper_control::REVEAL_FLOOR).await;
        fixture.manager.settle().await;
        assert!(started.elapsed() < paper_control::REVEAL_FLOOR + crate::backend::EXIT_GRACE);
        let status = fixture.manager.status();
        assert_eq!(status[0].pid, initial.pid, "hung still kept");
        assert_eq!(status[0].assignment.source.path, "/wall/one.png");
        assert!(alive(initial.pid) && !alive(steady) && !alive(overlay));
    });
}

const LATE: std::time::Duration = std::time::Duration::from_millis(200);

async fn reveal_late(
    fixture: &mut Fixture,
    next: &ApplyRequest,
    decode: std::time::Duration,
) -> u32 {
    fixture
        .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
        .await;
    let mut transaction = fixture.manager.begin_apply(next, &fixture.socket).await.unwrap();
    tokio::time::sleep(decode).await;
    ready(&mut transaction).await;
    let steady = fixture.manager.commit(transaction).await.unwrap().remove(0);
    finish_overlays(&mut fixture.manager).await;
    wait_log(fixture.directory.path(), "stdin", steady.pid, "\"reveal\":true");
    tokio::time::sleep(paper_control::REVEAL_FLOOR + LATE).await;
    fixture.manager.settle().await;
    let revealed = RendererReady { pid: steady.pid, generation: steady.generation, mirror: true };
    fixture.manager.note_ready(&revealed);
    fixture.manager.settle().await;
    steady.pid
}

#[test]
fn slow_reveal_keeps_still() {
    block_on(async {
        let mut fixture = Fixture::new();
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let decode = paper_control::REVEAL_FLOOR / 2 + LATE;
        let steady = reveal_late(&mut fixture, &apply(vec![next], false), decode).await;
        assert_eq!(fixture.manager.status()[0].pid, steady, "slow still rolled back");
    });
}

#[test]
fn dynamic_reveal_keeps_worker() {
    block_on(async {
        let mut fixture = Fixture::new();
        let root = fixture.directory.path().to_owned();
        let next = handoff::media_take(&root, Source::video("/wall/new.mp4"), "old", "new");
        let request = apply(vec![next], true);
        let steady = reveal_late(&mut fixture, &request, std::time::Duration::ZERO).await;
        assert_eq!(fixture.manager.status()[0].pid, steady, "dynamic worker rolled back");
    });
}

#[test]
fn unready_overlay_killed_promptly() {
    block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let stubborn = directory.path().join("stubborn");
        paper_runtime::testing::write_executable(
            &stubborn,
            "#!/bin/sh\ntrap '' TERM\nexec sleep 30\n",
        );
        let backends = BackendPaths::from_executables(stubborn, fake_worker(directory.path()));
        let mut manager = Manager::with_backends(backends, directory.path().to_path_buf());
        let socket = directory.path().join("paper.sock");
        let first = apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false);
        let mut transaction = manager.begin_apply(&first, &socket).await.unwrap();
        ready(&mut transaction).await;
        let initial = manager.commit(transaction).await.unwrap();
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let mut transaction =
            manager.begin_apply(&apply(vec![next], false), &socket).await.unwrap();
        let still = transaction.candidate_readiness();
        assert!(transaction.note_mapped(&still[0]));
        assert!(transaction.prepare_next().await.unwrap());
        let overlay = transaction.candidates[0].pid();
        let started = std::time::Instant::now();
        transaction.rollback().await;
        assert!(started.elapsed() < crate::backend::EXIT_GRACE);
        for pid in [still[0].pid, overlay] {
            assert!(!Path::new(&format!("/proc/{pid}")).exists());
        }
        assert_eq!(manager.status()[0].pid, initial[0].pid);
    });
}

#[test]
fn ready_counts_as_mapped() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![next], false), &fixture.socket).await.unwrap();
        let still = transaction.candidate_readiness();
        assert!(transaction.note_ready(&still[0]));
        assert!(transaction.can_advance());
        assert!(transaction.prepare_next().await.unwrap());
        assert_eq!(transaction.overlays[0].pid(), still[0].pid);
        for notification in transaction.candidate_readiness() {
            transaction.note_ready(&notification);
        }
        assert!(transaction.can_advance());
        assert!(!transaction.prepare_next().await.unwrap());
        assert_eq!(transaction.candidates[0].pid(), still[0].pid);
    });
}

#[test]
fn still_exit_rolls_back() {
    block_on(async {
        let mut fixture = Fixture::new();
        let initial = fixture
            .commit(&apply(vec![assignment("DP-1", Source::video("/wall/one.mp4"))], false))
            .await;
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![next], false), &fixture.socket).await.unwrap();
        let still = transaction.candidate_readiness();
        assert!(transaction.note_mapped(&still[0]));
        assert!(transaction.prepare_next().await.unwrap());
        let overlay = transaction.candidates[0].pid();
        let failed = RendererFailed {
            pid: still[0].pid,
            generation: still[0].generation,
            code: paper_control::RENDERER_STARTUP.into(),
            message: "decode".into(),
        };
        assert!(transaction.note_failed(&failed));
        assert!(transaction.failed().unwrap().is_some());
        let kill =
            std::process::Command::new("kill").args(["-KILL", &still[0].pid.to_string()]).status();
        assert!(kill.unwrap().success());
        transaction.candidate_exit().await;
        assert!(transaction.failed().unwrap().is_some());
        transaction.rollback().await;
        assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
        assert!(fixture.manager.overlays.is_empty());
        for pid in [still[0].pid, overlay] {
            assert!(!Path::new(&format!("/proc/{pid}")).exists());
        }
    });
}

#[test]
fn static_transition_rollback_preserves_prior_composition() {
    block_on(async {
        let mut fixture = Fixture::new();
        let initial = fixture
            .commit(&apply(vec![assignment("DP-1", Source::video("/wall/one.mp4"))], false))
            .await;
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![next], false), &fixture.socket).await.unwrap();
        for notification in transaction.candidate_readiness() {
            transaction.note_ready(&notification);
        }
        transaction.prepare_next().await.unwrap();
        transaction.rollback().await;
        assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
        assert!(fixture.manager.overlays.is_empty());
    });
}

#[test]
fn failed_overlay_spawn_retires_the_hidden_steady_on_rollback() {
    block_on(async {
        let mut fixture = Fixture::new();
        let initial = fixture
            .commit(&apply(vec![assignment("DP-1", Source::video("/wall/one.mp4"))], false))
            .await;
        let mut next = assignment("DP-1", Source::static_file("/wall/two.png"));
        next.transition = Some(TransitionPolicy::default());
        let mut transaction =
            fixture.manager.begin_apply(&apply(vec![next], false), &fixture.socket).await.unwrap();
        for notification in transaction.candidate_readiness() {
            transaction.note_ready(&notification);
        }
        let worker = fixture.directory.path().join("worker");
        std::fs::remove_file(&worker).unwrap();
        assert!(transaction.prepare_next().await.is_err());
        transaction.rollback().await;
        assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
    });
}

#[test]
fn overview_surface_pause_retains_video_player() {
    block_on(async {
        let mut fixture = Fixture::new();
        let project = fixture.directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("project.json"), r#"{"type":"video","file":"clip.mp4"}"#)
            .unwrap();
        std::fs::write(project.join("clip.mp4"), []).unwrap();
        for source in [
            Source::video("/wall/clip.mp4"),
            Source::wallpaper_engine(project.display().to_string()),
        ] {
            let mut request = apply(vec![assignment("DP-1", source)], true);
            request.policy = Some(RendererPolicy {
                surface: Some(Box::new(paper_control::SurfacePolicy {
                    namespace: "skwd-paper-backdrop".into(),
                    blur: 12,
                    dim: 20,
                })),
                ..Default::default()
            });
            let initial = fixture.commit(&request).await;
            for _ in 0..3 {
                assert!(fixture.manager.begin_pause(&fixture.socket).await.unwrap().is_none());
                assert!(fixture.manager.paused());
                assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
                assert!(fixture.manager.begin_resume(&fixture.socket).await.unwrap().is_none());
                assert!(!fixture.manager.paused());
                assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
            }
            let cycle = "{\"to\":\"\",\"pause\":true}\n{\"to\":\"\",\"pause\":false}\n";
            let commands =
                wait_log(fixture.directory.path(), "stdin", initial[0].pid, &cycle.repeat(3));
            assert!(!commands.contains("freeze"));
        }
    });
}

#[test]
fn static_transition_rollback_preserves_incumbents_at_each_stage() {
    block_on(async {
        for stage in 0..3 {
            let mut fixture = Fixture::new();
            let initial = fixture
                .commit(&apply(
                    vec![
                        assignment("DP-1", Source::video("/wall/old.mp4")),
                        assignment("DP-2", Source::static_file("/wall/other.png")),
                    ],
                    false,
                ))
                .await;
            let mut next = assignment("DP-1", Source::static_file("/wall/new.png"));
            next.transition = Some(TransitionPolicy::default());
            let mut transaction = fixture
                .manager
                .begin_apply(&apply(vec![next], false), &fixture.socket)
                .await
                .unwrap();
            for round in 0..stage {
                for notification in transaction.candidate_readiness() {
                    transaction.note_ready(&notification);
                }
                assert_eq!(transaction.prepare_next().await.unwrap(), round == 0);
            }
            let owned: Vec<_> = transaction
                .candidates
                .iter()
                .chain(&transaction.overlays)
                .map(Worker::pid)
                .collect();
            transaction.rollback().await;
            assert_eq!(
                fixture.manager.status().iter().map(|worker| worker.pid).collect::<Vec<_>>(),
                initial.iter().map(|worker| worker.pid).collect::<Vec<_>>()
            );
            for pid in owned {
                assert!(!Path::new(&format!("/proc/{pid}")).exists());
            }
        }
    });
}

#[test]
fn mixed_reveals_after_overlays() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("*", Source::static_file("/wall/old.png"))], false))
            .await;
        let mut assignments = vec![
            assignment("DP-1", Source::static_file("/wall/a.png")),
            assignment("DP-2", Source::static_file("/wall/b.png")),
            assignment("DP-3", Source::video("/wall/c.mp4")),
        ];
        for assignment in &mut assignments {
            assignment.transition = Some(TransitionPolicy::default());
        }
        let mut transaction =
            fixture.manager.begin_apply(&apply(assignments, true), &fixture.socket).await.unwrap();
        assert_eq!(transaction.candidates.len(), 3);
        let initial_pids: Vec<_> = transaction.candidates.iter().map(Worker::pid).collect();
        for notification in transaction.candidate_readiness() {
            transaction.note_ready(&notification);
        }
        assert!(transaction.prepare_next().await.unwrap());
        assert_eq!(transaction.candidates.len(), 2);
        for notification in transaction.candidate_readiness() {
            transaction.note_ready(&notification);
        }
        assert!(!transaction.prepare_next().await.unwrap());
        assert_eq!(
            transaction.candidates.iter().map(Worker::pid).collect::<Vec<_>>(),
            initial_pids
        );
        assert!(transaction.all_ready());
        assert_eq!(fixture.manager.commit(transaction).await.unwrap().len(), 3);
        for pid in &initial_pids[..2] {
            assert!(!fixture.directory.path().join(format!("stdin-{pid}")).exists());
        }
        finish_overlays(&mut fixture.manager).await;
        for pid in &initial_pids[..2] {
            wait_log(fixture.directory.path(), "stdin", *pid, "\"reveal\":true");
        }
    });
}

#[test]
fn same_static_source_and_nontransition_applies_do_not_prepare_hidden() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/old.png"))], false))
            .await;
        for (path, transition) in
            [("/wall/new.png", None), ("/wall/old.png", Some(TransitionPolicy::default()))]
        {
            let mut next = assignment("DP-1", Source::static_file(path));
            next.transition = transition;
            let transaction = fixture
                .manager
                .begin_apply(&apply(vec![next], false), &fixture.socket)
                .await
                .unwrap();
            assert!(transaction.next.is_none());
            let environment = wait_log(
                fixture.directory.path(),
                "env",
                transaction.candidates[0].pid(),
                "SKWD_PAPER_GENERATION",
            );
            assert!(!environment.contains("SKWD_PAPER_PREPARE_HIDDEN"));
            transaction.rollback().await;
        }
    });
}

#[test]
fn video_transitions_preserve_all_requested_layers_without_hidden_preparation() {
    block_on(async {
        for layer in [Layer::Background, Layer::Bottom, Layer::Top, Layer::Overlay] {
            let mut fixture = Fixture::new();
            fixture
                .commit(&apply(
                    vec![assignment("DP-1", Source::static_file("/wall/old.png"))],
                    false,
                ))
                .await;
            let mut next = assignment("DP-1", Source::video("/wall/new.mp4"));
            next.layer = layer;
            next.transition = Some(TransitionPolicy::default());
            let transaction = fixture
                .manager
                .begin_apply(&apply(vec![next], false), &fixture.socket)
                .await
                .unwrap();
            assert!(transaction.next.is_none());
            let worker = &transaction.candidates[0];
            let args =
                wait_log(fixture.directory.path(), "args", worker.pid(), "--transition-from");
            assert!(args.contains(&format!(
                "--layer\n{}",
                serde_json::to_value(layer).unwrap().as_str().unwrap()
            )));
            assert!(!args.contains("--transition-hold"));
            let environment =
                wait_log(fixture.directory.path(), "env", worker.pid(), "SKWD_PAPER_GENERATION");
            assert!(!environment.contains("SKWD_PAPER_PREPARE_HIDDEN"));
            transaction.rollback().await;
        }
    });
}

#[test]
fn commit_rejects_each_unfinished_static_transition_stage() {
    block_on(async {
        for stage in 0..2 {
            let mut fixture = Fixture::new();
            let initial = fixture
                .commit(&apply(
                    vec![assignment("DP-1", Source::static_file("/wall/old.png"))],
                    false,
                ))
                .await;
            let mut next = assignment("DP-1", Source::static_file("/wall/new.png"));
            next.transition = Some(TransitionPolicy::default());
            let mut transaction = fixture
                .manager
                .begin_apply(&apply(vec![next], false), &fixture.socket)
                .await
                .unwrap();
            for _ in 0..stage {
                for notification in transaction.candidate_readiness() {
                    transaction.note_ready(&notification);
                }
                transaction.prepare_next().await.unwrap();
            }
            assert!(fixture.manager.commit(transaction).await.is_err());
            assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
        }
    });
}

#[test]
fn live_surface_effects_preserve_workers_and_follow_replacement() {
    block_on(async {
        let mut fixture = Fixture::new();
        let sharp =
            paper_control::SurfacePolicy { namespace: "stationary".into(), blur: 0, dim: 0 };
        let blurred = paper_control::SurfacePolicy { blur: 20, dim: 15, ..sharp.clone() };
        for source in [Source::static_file("/wall/still.png"), Source::video("/wall/clip.mp4")] {
            let mut request = apply(vec![assignment("DP-1", source)], true);
            request.policy = Some(RendererPolicy {
                surface: Some(Box::new(sharp.clone())),
                ..Default::default()
            });
            let initial = fixture.commit(&request).await;
            fixture.manager.set_surface(blurred.clone()).await.unwrap();
            assert_eq!(fixture.manager.status()[0].pid, initial[0].pid);
            let lines = wait_log(fixture.directory.path(), "stdin", initial[0].pid, "surface");
            assert!(lines.contains("\"blur\":20"));
            assert_eq!(fixture.manager.policy().unwrap().surface.as_deref(), Some(&blurred));
            let replaced = fixture.commit(&request).await;
            assert_ne!(replaced[0].pid, initial[0].pid);
            assert_eq!(fixture.manager.policy().unwrap().surface.as_deref(), Some(&blurred));
            fixture.manager.set_surface(sharp.clone()).await.unwrap();
            assert_eq!(fixture.manager.status()[0].pid, replaced[0].pid);
            let lines = wait_log(fixture.directory.path(), "stdin", replaced[0].pid, "surface");
            assert!(lines.contains("\"blur\":0"));
            let mismatch =
                paper_control::SurfacePolicy { namespace: "another".into(), blur: 80, dim: 0 };
            assert!(
                fixture
                    .manager
                    .set_surface(mismatch)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("namespace")
            );
            assert_eq!(fixture.manager.status()[0].pid, replaced[0].pid);
            assert_eq!(fixture.manager.policy().unwrap().surface.as_deref(), Some(&sharp));
            assert_eq!(fixture.manager.surface_override.as_ref(), Some(&sharp));
            let lines = std::fs::read_to_string(
                fixture.directory.path().join(format!("stdin-{}", replaced[0].pid)),
            )
            .unwrap();
            assert!(!lines.contains("\"blur\":80"));
        }
    });
}

#[test]
fn mirror_routes_output() {
    block_on(async {
        for source in [Source::static_file("/wall/a.png"), Source::video("/wall/a.mp4")] {
            let mut fixture = Fixture::new();
            let status = fixture
                .commit(&apply(
                    vec![
                        assignment("DP-1", source),
                        assignment("DP-2", Source::static_file("/wall/b.png")),
                    ],
                    false,
                ))
                .await;
            let target = paper_control::MirrorTarget {
                output: "DP-1".into(),
                socket: "/run/lock.sock".into(),
                shm: false,
            };
            fixture.manager.mirror(&target).await.unwrap();
            let pid =
                status.iter().find(|status| status.assignment.outputs == ["DP-1"]).unwrap().pid;
            let lines = wait_log(fixture.directory.path(), "stdin", pid, "mirror");
            let command: serde_json::Value =
                serde_json::from_str(lines.lines().last().unwrap()).unwrap();
            assert_eq!(
                command["mirror"],
                serde_json::json!({"output":"DP-1","socket":"/run/lock.sock"})
            );
            let other =
                status.iter().find(|status| status.assignment.outputs == ["DP-2"]).unwrap().pid;
            assert!(!fixture.directory.path().join(format!("stdin-{other}")).exists());
            assert!(
                fixture
                    .manager
                    .mirror(&paper_control::MirrorTarget {
                        output: "missing".into(),
                        socket: target.socket,
                        shm: false,
                    })
                    .await
                    .is_err()
            );
        }
    });
}

#[test]
fn mirrorless_worker_refuses() {
    block_on(async {
        let mut fixture = Fixture::new();
        let request = apply(vec![assignment("DP-1", Source::video("/wall/a.mp4"))], false);
        let mut transaction = fixture.manager.begin_apply(&request, &fixture.socket).await.unwrap();
        for mut readiness in transaction.candidate_readiness() {
            readiness.mirror = false;
            assert!(transaction.note_ready(&readiness));
        }
        let status = fixture.manager.commit(transaction).await.unwrap();
        let mut target = paper_control::MirrorTarget {
            output: "DP-1".into(),
            socket: "/run/lock.sock".into(),
            shm: false,
        };
        let error = fixture.manager.mirror(&target).await.unwrap_err();
        assert!(error.to_string().contains("cannot mirror"), "{error}");
        assert!(fixture.manager.mirrors.is_empty());
        assert!(!fixture.directory.path().join(format!("stdin-{}", status[0].pid)).exists());
        target.shm = true;
        fixture.manager.mirror(&target).await.unwrap();
        let sent = wait_log(fixture.directory.path(), "stdin", status[0].pid, "mirror");
        assert!(sent.contains("\"shm\":true"));
        target.socket.clear();
        fixture.manager.mirror(&target).await.unwrap();
    });
}

#[test]
fn mirrors_follow_replacement() {
    block_on(async {
        let mut fixture = Fixture::new();
        let socket = fixture.directory.path().join("mirror.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        fixture.commit(&apply(vec![assignment("DP-1", Source::video("/wall/a.mp4"))], false)).await;
        let target = paper_control::MirrorTarget {
            output: "DP-1".into(),
            socket: socket.display().to_string(),
            shm: true,
        };
        fixture.manager.mirror(&target).await.unwrap();
        let mut pause = fixture.manager.begin_pause(&fixture.socket).await.unwrap().unwrap();
        ready(&mut pause).await;
        let paused = fixture.manager.commit_pause(pause).await.unwrap();
        assert!(
            wait_log(fixture.directory.path(), "stdin", paused[0].pid, "mirror")
                .contains(&target.socket)
        );
        let mut resume = fixture.manager.begin_resume(&fixture.socket).await.unwrap().unwrap();
        ready(&mut resume).await;
        let resumed = fixture.manager.commit_resume(resume).await.unwrap();
        assert_ne!(paused[0].pid, resumed[0].pid);
        let replayed = wait_log(fixture.directory.path(), "stdin", resumed[0].pid, "mirror");
        assert!(replayed.contains(&target.socket));
        assert!(replayed.contains("\"shm\":true"));
        let replaced = fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/b.png"))], false))
            .await;
        assert_ne!(resumed[0].pid, replaced[0].pid);
        assert!(
            wait_log(fixture.directory.path(), "stdin", replaced[0].pid, "mirror")
                .contains(&target.socket)
        );
        drop(listener);
        assert!(socket.exists());
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/c.png"))], false))
            .await;
        assert!(fixture.manager.mirrors.is_empty());
    });
}

#[test]
fn disable_removes_registration() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture.commit(&apply(vec![assignment("DP-1", Source::video("/wall/a.mp4"))], false)).await;
        let mut target = paper_control::MirrorTarget {
            output: "DP-1".into(),
            socket: "/run/lock.sock".into(),
            shm: false,
        };
        fixture.manager.mirror(&target).await.unwrap();
        assert_eq!(fixture.manager.mirrors.len(), 1);
        target.socket.clear();
        fixture.manager.mirror(&target).await.unwrap();
        assert!(fixture.manager.mirrors.is_empty());
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
        fixture.manager.mirror(&target).await.unwrap();
        assert!(fixture.manager.is_empty());
    });
}

#[test]
fn span_mirror_survives_stop() {
    block_on(async {
        let mut fixture = Fixture::new();
        let socket = fixture.directory.path().join("mirror.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let mut span = Assignment::new(
            vec!["DP-1".into(), "DP-2".into()],
            Source::static_file("/wall/span.png"),
        );
        span.fill_mode = FillMode::Span;
        fixture.commit(&apply(vec![span], false)).await;
        for output in ["DP-1", "DP-2"] {
            fixture
                .manager
                .mirror(&paper_control::MirrorTarget {
                    output: output.into(),
                    socket: socket.display().to_string(),
                    shm: false,
                })
                .await
                .unwrap();
        }
        let (mut transaction, _) = fixture
            .manager
            .begin_stop(&StopRequest { outputs: vec!["DP-1".into()] }, &fixture.socket)
            .await
            .unwrap()
            .unwrap();
        ready(&mut transaction).await;
        let remaining = fixture.manager.commit(transaction).await.unwrap();
        assert_eq!(remaining[0].assignment.outputs, ["DP-2"]);
        assert_eq!(fixture.manager.mirrors.keys().collect::<Vec<_>>(), ["DP-2"]);
        let commands = wait_log(fixture.directory.path(), "stdin", remaining[0].pid, "mirror");
        assert!(commands.contains("DP-2"));
        assert!(!commands.contains("DP-1"));
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
        assert!(fixture.manager.mirrors.is_empty());
        assert!(fixture.manager.is_empty());
    });
}

#[path = "handoff_tests.rs"]
mod handoff;

#[path = "playback_tests.rs"]
mod playback_tests;

#[path = "surface_tests.rs"]
mod surface_tests;

#[test]
fn unanswered_blank_stops() {
    block_on(async {
        let mut fixture = Fixture::new();
        let Revealing { initial, steady, overlay } = revealing(&mut fixture).await;
        let generation = fixture.manager.status()[0].generation;
        fixture.manager.note_ready(&RendererReady { pid: steady, generation, mirror: true });
        fixture.manager.settle().await;
        wait_log(fixture.directory.path(), "stdin", initial.pid, "\"blank\":true");
        assert!(alive(initial.pid) && alive(overlay));
        tokio::time::sleep(paper_control::BLANK_BUDGET).await;
        fixture.manager.settle().await;
        assert!(!alive(initial.pid) && !alive(overlay));
        assert_eq!(fixture.manager.status()[0].pid, steady);
    });
}

fn shared_scene(fixture: &Fixture) -> (Source, ApplyRequest) {
    let source = shared_source(fixture, "scene");
    let mut request =
        apply(["DP-1", "DP-3"].map(|output| assignment(output, source.clone())).to_vec(), true);
    request.policy = Some(RendererPolicy { shared_outputs: Some(true), ..Default::default() });
    (source, request)
}

fn caught_up(output: &str, source: &Source) -> Assignment {
    let mut item = assignment(output, source.clone());
    item.transition = Some(TransitionPolicy {
        from: Some(format!("/cache/{output}.ppm")),
        start_ms: Some(2040),
        ..Default::default()
    });
    item
}

#[test]
fn take_joins_renderer() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (source, mut request) = shared_scene(&fixture);
        request.assignments = ["DP-1", "DP-3"].map(|output| caught_up(output, &source)).to_vec();
        let status = fixture.commit(&request).await;
        assert_eq!(status.len(), 2);
        assert_eq!(status[0].pid, status[1].pid);
        assert_eq!(fixture.manager.overlays.len(), 2);
        let args = wait_log(fixture.directory.path(), "args", status[0].pid, "DP-1,DP-3");
        assert!(args.contains("--start-ms\n2040"));
        let env = wait_log(fixture.directory.path(), "env", status[0].pid, "PREPARE_HIDDEN");
        assert!(env.contains("SKWD_PAPER_PREPARE_HIDDEN=1"));
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn change_keeps_neighbour() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (_, request) = shared_scene(&fixture);
        let shared = fixture.commit(&request).await[0].pid;
        let still = assignment("DP-3", Source::static_file("/wall/two.png"));
        let status = fixture.commit(&apply(vec![still], false)).await;
        let kept = status.iter().find(|worker| worker.assignment.outputs == ["DP-1"]).unwrap();
        assert_eq!(kept.pid, shared);
        let commands =
            wait_log(fixture.directory.path(), "stdin", shared, "\"outputs\":[\"DP-1\"]");
        assert!(!commands.contains("\"pause\":true"));
        assert_eq!(fixture.manager.workers.len(), 2);
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn take_trims_after_reveal() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (_, request) = shared_scene(&fixture);
        let shared = fixture.commit(&request).await[0].pid;
        let mut still = assignment("DP-3", Source::static_file("/wall/two.png"));
        still.transition = Some(TransitionPolicy::default());
        let status = fixture.commit(&apply(vec![still], false)).await;
        let kept = status.iter().find(|worker| worker.pid == shared).unwrap();
        assert_eq!(kept.assignment.outputs, ["DP-1"]);
        let commands =
            std::fs::read_to_string(fixture.directory.path().join(format!("stdin-{shared}")))
                .unwrap_or_default();
        assert!(!commands.contains("\"outputs\":[\"DP-1\"]"));
        assert!(!commands.contains("\"pause\":true"));
        let steady = status.iter().find(|worker| worker.pid != shared).unwrap();
        finish_overlays(&mut fixture.manager).await;
        wait_log(fixture.directory.path(), "stdin", steady.pid, "\"reveal\":true");
        let revealed =
            RendererReady { pid: steady.pid, generation: steady.generation, mirror: true };
        fixture.manager.note_ready(&revealed);
        fixture.manager.settle().await;
        wait_log(fixture.directory.path(), "stdin", shared, "\"outputs\":[\"DP-1\"]");
        assert!(alive(shared));
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn failed_reveal_rewidens() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (_, request) = shared_scene(&fixture);
        let shared = fixture.commit(&request).await[0].pid;
        let mut still = assignment("DP-3", Source::static_file("/wall/two.png"));
        still.transition = Some(TransitionPolicy::default());
        let status = fixture.commit(&apply(vec![still], false)).await;
        let steady = status.iter().find(|worker| worker.pid != shared).unwrap().pid;
        finish_overlays(&mut fixture.manager).await;
        wait_log(fixture.directory.path(), "stdin", steady, "\"reveal\":true");
        let kill = std::process::Command::new("kill").args(["-KILL", &steady.to_string()]).status();
        assert!(kill.unwrap().success());
        while fixture.manager.workers.iter_mut().all(|worker| worker.exited().unwrap().is_none()) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        fixture.manager.refresh().unwrap();
        fixture.manager.settle().await;
        let status = fixture.manager.status();
        assert!(status.iter().all(|worker| worker.pid == shared));
        assert_eq!(
            status.iter().map(|worker| worker.assignment.outputs[0].as_str()).collect::<Vec<_>>(),
            ["DP-1", "DP-3"]
        );
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

async fn crash(fixture: &mut Fixture, pid: u32) {
    let kill = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
    assert!(kill.unwrap().success());
    while alive(pid)
        && fixture.manager.workers.iter_mut().all(|worker| worker.exited().unwrap().is_none())
    {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    fixture.manager.refresh().unwrap();
}

fn drawn(fixture: &Fixture) -> Vec<String> {
    let mut outputs: Vec<String> = fixture
        .manager
        .status()
        .into_iter()
        .filter(|worker| alive(worker.pid))
        .flat_map(|worker| worker.assignment.outputs)
        .collect();
    outputs.sort();
    outputs
}

#[test]
fn held_crash_restores() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (source, mut request) = shared_scene(&fixture);
        let still = assignment("DP-3", Source::static_file("/wall/two.png"));
        request.assignments = vec![assignment("DP-1", source.clone()), still];
        let before: Vec<u32> =
            fixture.commit(&request).await.iter().map(|worker| worker.pid).collect();
        request.assignments = ["DP-1", "DP-3"].map(|output| caught_up(output, &source)).to_vec();
        let held = fixture.commit(&request).await[0].pid;
        crash(&mut fixture, held).await;
        finish_overlays(&mut fixture.manager).await;
        fixture.manager.settle().await;
        assert_eq!(drawn(&fixture), ["DP-1", "DP-3"]);
        assert!(fixture.manager.status().iter().all(|worker| before.contains(&worker.pid)));
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn trimmed_crash_rewidens() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (_, request) = shared_scene(&fixture);
        let shared = fixture.commit(&request).await[0].pid;
        let mut still = assignment("DP-3", Source::static_file("/wall/two.png"));
        still.transition = Some(TransitionPolicy::default());
        let status = fixture.commit(&apply(vec![still], false)).await;
        let steady = status.iter().find(|worker| worker.pid != shared).unwrap().pid;
        crash(&mut fixture, shared).await;
        finish_overlays(&mut fixture.manager).await;
        wait_log(fixture.directory.path(), "stdin", steady, "\"reveal\":true");
        crash(&mut fixture, steady).await;
        fixture.manager.settle().await;
        assert_eq!(drawn(&fixture), ["DP-1", "DP-3"]);
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn trimmed_crash_narrows() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (_, request) = shared_scene(&fixture);
        let shared = fixture.commit(&request).await[0].pid;
        let mut still = assignment("DP-3", Source::static_file("/wall/two.png"));
        still.transition = Some(TransitionPolicy::default());
        let status = fixture.commit(&apply(vec![still], false)).await;
        let steady = status.iter().find(|worker| worker.pid != shared).unwrap();
        crash(&mut fixture, shared).await;
        let respawned =
            fixture.manager.status().iter().find(|worker| worker.pid != steady.pid).unwrap().pid;
        wait_log(fixture.directory.path(), "args", respawned, "DP-1,DP-3");
        finish_overlays(&mut fixture.manager).await;
        wait_log(fixture.directory.path(), "stdin", steady.pid, "\"reveal\":true");
        fixture.manager.note_ready(&RendererReady {
            pid: steady.pid,
            generation: steady.generation,
            mirror: true,
        });
        fixture.manager.settle().await;
        wait_log(fixture.directory.path(), "stdin", respawned, "\"outputs\":[\"DP-1\"]");
        assert_eq!(drawn(&fixture), ["DP-1", "DP-3"]);
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
    });
}

#[test]
fn crashed_worker_respawns() {
    block_on(async {
        let mut fixture = Fixture::new();
        let (_, request) = shared_scene(&fixture);
        let mut pid = fixture.commit(&request).await[0].pid;
        for _ in 0..3 {
            let kill =
                std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
            assert!(kill.unwrap().success());
            while fixture
                .manager
                .workers
                .iter_mut()
                .all(|worker| worker.exited().unwrap().is_none())
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            fixture.manager.refresh().unwrap();
            let status = fixture.manager.status();
            assert_eq!(status.len(), 2);
            assert!(status.iter().all(|worker| worker.pid == status[0].pid && worker.pid != pid));
            pid = status[0].pid;
            wait_log(fixture.directory.path(), "args", pid, "DP-1,DP-3");
        }
        let kill = std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status();
        assert!(kill.unwrap().success());
        while fixture.manager.workers.iter_mut().all(|worker| worker.exited().unwrap().is_none()) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        fixture.manager.refresh().unwrap();
        assert!(fixture.manager.status().is_empty());
    });
}

async fn transition_to(fixture: &mut Fixture, path: &str) -> Vec<WorkerStatus> {
    let mut next = assignment("DP-1", Source::static_file(path));
    next.transition = Some(TransitionPolicy::default());
    fixture.commit(&apply(vec![next], false)).await
}

#[test]
fn replaced_overlays_bounded() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;
        let mut overlays = Vec::new();
        for path in ["/wall/two.png", "/wall/three.png", "/wall/four.png"] {
            transition_to(&mut fixture, path).await;
            overlays.push(fixture.manager.overlays[0].pid());
        }
        wait_log(fixture.directory.path(), "stdin", overlays[0], "\"blank\":true");
        fixture.manager.note_ready(&RendererReady {
            pid: overlays[0],
            generation: 1,
            mirror: true,
        });
        fixture.manager.settle().await;
        assert!(!alive(overlays[0]));
        assert!(alive(overlays[1]) && alive(overlays[2]));
    });
}

#[test]
fn replaced_overlay_lingers() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(vec![assignment("DP-1", Source::static_file("/wall/one.png"))], false))
            .await;
        transition_to(&mut fixture, "/wall/two.png").await;
        let overlay = fixture.manager.overlays[0].pid();
        let status = transition_to(&mut fixture, "/wall/three.png").await;
        assert!(alive(overlay));
        wait_log(fixture.directory.path(), "stdin", overlay, "\"pause\":true");
        finish_overlays(&mut fixture.manager).await;
        fixture.manager.note_ready(&RendererReady {
            pid: status[0].pid,
            generation: status[0].generation,
            mirror: true,
        });
        fixture.manager.settle().await;
        wait_log(fixture.directory.path(), "stdin", overlay, "\"blank\":true");
        fixture.manager.stop(&StopRequest::default()).await.unwrap();
        assert!(!alive(overlay));
    });
}

#[test]
fn timed_transitions_wait() {
    block_on(async {
        let mut fixture = Fixture::new();
        fixture
            .commit(&apply(
                vec![
                    assignment("DP-1", Source::static_file("/wall/one.png")),
                    assignment("DP-2", Source::static_file("/wall/one.png")),
                ],
                false,
            ))
            .await;
        let at_ms = paper_control::monotonic_ms() + 4_000;
        let next = [
            assignment("DP-1", Source::video("/wall/two.mp4")),
            assignment("DP-2", Source::static_file("/wall/two.png")),
        ]
        .map(|mut next| {
            next.transition =
                Some(TransitionPolicy { not_before_ms: Some(at_ms), ..Default::default() });
            next
        });
        let mut transaction =
            fixture.manager.begin_apply(&apply(next.into(), false), &fixture.socket).await.unwrap();
        ready(&mut transaction).await;
        let start = format!("--transition-not-before-ms\n{at_ms}");
        let playing = transaction.candidates.iter().find(|worker| worker.dynamic()).unwrap().pid();
        let overlay = transaction.overlays[0].pid();
        for pid in [playing, overlay] {
            let args = wait_log(fixture.directory.path(), "args", pid, &start);
            assert!(args.contains("--transition-hold"), "{args}");
        }
        fixture.manager.commit(transaction).await.unwrap();
        for pid in [playing, overlay] {
            wait_log(fixture.directory.path(), "stdin", pid, "\"pause\":false");
        }
        let deadline = fixture.manager.reveal_deadline().unwrap();
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(left > paper_control::STILL_DECODE_BUDGET + Duration::from_secs(4), "{left:?}");
    });
}

#[test]
fn noticed_start_leads() {
    const NOTICE_MS: u64 = 2_000;
    block_on(async {
        let mut fixture = Fixture::new();
        let shown =
            ["DP-1", "DP-2"].map(|output| assignment(output, Source::static_file("/wall/one.png")));
        fixture.commit(&apply(shown.into(), false)).await;
        let late = paper_control::monotonic_ms();
        let next = [
            assignment("DP-1", Source::video("/wall/two.mp4")),
            assignment("DP-2", Source::static_file("/wall/two.png")),
        ]
        .map(|mut next| {
            next.transition = Some(TransitionPolicy {
                not_before_ms: Some(late),
                notice_ms: Some(NOTICE_MS),
                ..Default::default()
            });
            next
        });
        let mut transaction =
            fixture.manager.begin_apply(&apply(next.into(), false), &fixture.socket).await.unwrap();
        ready(&mut transaction).await;
        let loaded = paper_control::monotonic_ms();
        let start = transaction.settle_start().unwrap();
        assert!(start >= loaded + NOTICE_MS, "{start} after {loaded}");
        let playing = transaction.candidates.iter().find(|worker| worker.dynamic()).unwrap().pid();
        let overlay = transaction.overlays[0].pid();
        fixture.manager.commit(transaction).await.unwrap();
        let release = format!("\"pause\":false,\"not_before_ms\":{start}");
        for pid in [playing, overlay] {
            wait_log(fixture.directory.path(), "stdin", pid, &release);
        }
    });
}

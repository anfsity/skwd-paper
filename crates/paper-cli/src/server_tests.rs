use super::*;
use paper_control::{
    ApplyRequest, Assignment, AudioSetRequest, CapabilitiesRequest, PauseRequest, RendererPolicy,
    Request, RequestParams, Source, StatusRequest, StopRequest, decode_ndjson, encode_ndjson,
};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;

#[test]
fn parent_perms_unchanged() {
    let temp = paper_runtime::testing::socket_tempdir();
    let parent = temp.path().join("custom");
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o750)).unwrap();
    let socket = parent.join("paper.sock");
    assert!(prepare_parent(&socket).is_err());
    assert_eq!(std::fs::symlink_metadata(&parent).unwrap().mode() & 0o777, 0o750);
}

#[test]
fn parent_and_lock_private() {
    let temp = paper_runtime::testing::socket_tempdir();
    let socket = temp.path().join("skwd-paper-v2/paper.sock");
    let parent = prepare_parent(&socket).unwrap();
    assert_eq!(std::fs::symlink_metadata(&parent).unwrap().mode() & 0o777, 0o700);
    let lock = acquire_lock(&socket).unwrap();
    assert_eq!(
        lock.metadata().unwrap().ino(),
        parent.join("manager.lock").metadata().unwrap().ino()
    );
    let contention = acquire_lock(&socket);
    assert!(contention.is_err());
    drop(contention);
    drop(lock);
    drop(wait_for_released_lock(&socket));
}

fn wait_for_released_lock(socket: &std::path::Path) -> std::fs::File {
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        match acquire_lock(socket) {
            Ok(lock) => return lock,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("Paper manager lock was not released: {error}"),
        }
    }
}

#[test]
fn custom_socket_locks_are_private_independent_and_reusable() {
    let temp = paper_runtime::testing::socket_tempdir();
    let first = temp.path().join("overview.sock");
    let second = temp.path().join("overview.other");
    let first_lock = acquire_lock(&first).unwrap();
    let second_lock = acquire_lock(&second).unwrap();
    assert_eq!(first_lock.metadata().unwrap().mode() & 0o777, 0o600);
    assert_eq!(second_lock.metadata().unwrap().mode() & 0o777, 0o600);
    assert!(acquire_lock(&first).is_err());
    assert!(acquire_lock(&second).is_err());
    drop(first_lock);
    let _reacquired = wait_for_released_lock(&first);
    assert!(acquire_lock(&second).is_err());
}

#[test]
fn custom_socket_lock_rejects_symlinks_and_shared_files() {
    let temp = paper_runtime::testing::socket_tempdir();
    let socket = temp.path().join("overview-backdrop.sock");
    let lock = temp.path().join("overview-backdrop.sock.manager.lock");
    let target = temp.path().join("target");
    std::fs::write(&target, "preserve").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&target, &lock).unwrap();
    assert!(acquire_lock(&socket).is_err());
    std::fs::remove_file(&lock).unwrap();
    std::fs::hard_link(&target, &lock).unwrap();
    assert!(acquire_lock(&socket).is_err());
    std::fs::remove_file(&lock).unwrap();
    std::fs::write(&lock, "").unwrap();
    std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(acquire_lock(&socket).is_err());
    assert_eq!(std::fs::read_to_string(target).unwrap(), "preserve");
}

#[test]
fn overview_and_default_controllers_coexist_in_either_start_order() {
    for names in
        [["paper.sock", "overview-backdrop.sock"], ["overview-backdrop.sock", "paper.sock"]]
    {
        let temp = paper_runtime::testing::socket_tempdir();
        let sockets = names.map(|name| temp.path().join("runtime").join(name));
        let mut servers = Vec::new();
        for socket in &sockets {
            let path = socket.clone();
            servers.push(std::thread::spawn(move || run_at(&path).unwrap()));
            wait_for_socket(socket);
            let inode = socket.metadata().unwrap().ino();
            assert!(
                run_at(socket).unwrap_err().to_string().contains("already starting or running")
            );
            assert_eq!(socket.metadata().unwrap().ino(), inode);
        }
        let pause = serde_json::to_value(request(
            &sockets[0],
            &Request::new(
                1,
                RequestParams::Pause(PauseRequest {
                    overrides: std::collections::BTreeMap::new(),
                    paused: true,
                    outputs: Vec::new(),
                }),
            ),
        ))
        .unwrap();
        assert_eq!(pause["result"]["paused"], true);
        let status = serde_json::to_value(request(
            &sockets[1],
            &Request::new(2, RequestParams::Status(StatusRequest {})),
        ))
        .unwrap();
        assert_eq!(status["result"]["paused"], false);
        for socket in &sockets {
            request(socket, &Request::new(3, RequestParams::Stop(StopRequest::default())));
        }
        for server in servers {
            server.join().unwrap();
        }
        for socket in &sockets {
            assert!(!socket.exists());
            drop(wait_for_released_lock(socket));
        }
    }
}

#[test]
fn custom_controller_recovers_stale_socket_without_replacing_regular_files() {
    let temp = paper_runtime::testing::socket_tempdir();
    let socket = temp.path().join("runtime/overview-backdrop.sock");
    prepare_parent(&socket).unwrap();
    let raw = std::ffi::CString::new(socket.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mknod(raw.as_ptr(), libc::S_IFSOCK | 0o600, 0) }, 0);
    assert_eq!(
        StdUnixStream::connect(&socket).unwrap_err().kind(),
        std::io::ErrorKind::ConnectionRefused
    );
    let path = socket.clone();
    let server = std::thread::spawn(move || run_at(&path).unwrap());
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if StdUnixStream::connect(&socket).is_ok() {
            break;
        }
        assert!(Instant::now() < deadline, "stale socket was not recovered");
        std::thread::sleep(Duration::from_millis(10));
    }
    request(&socket, &Request::new(1, RequestParams::Stop(StopRequest::default())));
    server.join().unwrap();
    std::fs::write(&socket, "preserve").unwrap();
    assert!(run_at(&socket).unwrap_err().to_string().contains("refusing to replace non-socket"));
    assert_eq!(std::fs::read_to_string(socket).unwrap(), "preserve");
}

#[test]
fn empty_manager_grace() {
    let temp = paper_runtime::testing::socket_tempdir();
    let socket = temp.path().join("skwd-paper-v2/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_at(&server_socket).unwrap());
    wait_for_socket(&socket);

    let status = request(&socket, &Request::new(1, RequestParams::Status(StatusRequest {})));
    assert_eq!(status.id, 1);
    let capabilities = request(
        &socket,
        &Request::new(2, RequestParams::Capabilities(CapabilitiesRequest::default())),
    );
    assert_eq!(capabilities.id, 2);
    server.join().unwrap();
    assert!(!socket.exists());
}

#[test]
fn status_and_capabilities_report_each_missing_renderer() {
    for missing_vk in [true, false] {
        let temp = paper_runtime::testing::socket_tempdir();
        let available = temp.path().join("available-worker");
        paper_runtime::testing::write_executable(&available, "#!/bin/sh\nexit 0\n");
        let missing = temp.path().join("missing-worker");
        let (vk, still) =
            if missing_vk { (missing.clone(), available) } else { (available, missing.clone()) };
        let manager = Manager::with_backends(
            crate::backend::BackendPaths::from_executables(vk, still),
            temp.path().to_path_buf(),
        );
        let socket = temp.path().join("runtime/paper.sock");
        let server_socket = socket.clone();
        let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
        wait_for_socket(&socket);

        let status = serde_json::to_value(request(
            &socket,
            &Request::new(40, RequestParams::Status(StatusRequest {})),
        ))
        .unwrap();
        let capabilities = serde_json::to_value(request(
            &socket,
            &Request::new(41, RequestParams::Capabilities(CapabilitiesRequest::default())),
        ))
        .unwrap();
        let status_renderers = status["result"]["renderers"].as_array().unwrap();
        let capability_renderers = capabilities["result"]["renderers"].as_array().unwrap();
        assert_eq!(status_renderers, capability_renderers);
        let index = usize::from(!missing_vk);
        assert_eq!(status_renderers[index]["present"], false);
        assert_eq!(status_renderers[index]["executable_file"], false);
        assert_eq!(status_renderers[index]["path"], missing.display().to_string());
        assert_eq!(status_renderers[usize::from(missing_vk)]["executable_file"], true);
        let source = if missing_vk {
            Source::video("/wall/a.mp4")
        } else {
            Source::static_file("/wall/a.png")
        };
        let apply = Request::new(
            42,
            RequestParams::Apply(ApplyRequest {
                assignments: vec![Assignment::new(vec!["DP-1".into()], source)],
                replace_all: false,
                policy: None,
            }),
        );
        let apply = serde_json::to_value(request(&socket, &apply)).unwrap();
        assert_eq!(apply["error"]["code"], "renderer_unavailable");
        let message = apply["error"]["message"].as_str().unwrap();
        assert!(message.contains("media capability requires"));
        assert!(message.contains(if missing_vk { "skwd-wall-vk" } else { "skwd-wall-still" }));
        server.join().unwrap();
    }
}

#[test]
fn incomplete_client_timeout() {
    let temp = paper_runtime::testing::socket_tempdir();
    let socket = temp.path().join("skwd-paper-v2/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_at(&server_socket).unwrap());
    wait_for_socket(&socket);

    let started = Instant::now();
    let mut stalled = UnixStream::connect(&socket).unwrap();
    stalled.write_all(b"{").unwrap();
    let status = request(&socket, &Request::new(3, RequestParams::Status(StatusRequest {})));
    assert_eq!(status.id, 3);
    assert!(started.elapsed() >= CONNECTION_TIMEOUT);
    drop(stalled);
    server.join().unwrap();
}

fn ready_worker(directory: &Path) -> std::path::PathBuf {
    let worker = directory.join("worker");
    paper_runtime::testing::write_executable(
        &worker,
        concat!(
            "#!/usr/bin/python3\n",
            "import json, os, socket, sys\n",
            "peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n",
            "peer.connect(os.environ['SKWD_PAPER_READY_SOCKET'])\n",
            "message = {'id': 0, 'method': 'paper.ready', 'params': {'pid': os.getpid(), 'generation': int(os.environ['SKWD_PAPER_GENERATION'])}}\n",
            "peer.sendall((json.dumps(message, separators=(',', ':')) + '\\n').encode())\n",
            "peer.close()\n",
            "for line in sys.stdin:\n",
            "    command = json.loads(line)\n",
            "    if 'freeze' in command:\n",
            "        temporary = command['freeze'] + '.part'\n",
            "        fd = os.open(temporary, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)\n",
            "        with os.fdopen(fd, 'wb') as frame:\n",
            "            frame.write(b'P6\\n1 1\\n255\\n\\0\\0\\0')\n",
            "            frame.flush()\n",
            "        os.link(temporary, command['freeze'])\n",
            "        os.unlink(temporary)\n",
        ),
    );
    worker
}

#[test]
fn notice_precedes_result() {
    const NOTICE_MS: u64 = 80;
    let temp = paper_runtime::testing::socket_tempdir();
    let worker = ready_worker(temp.path());
    let backends = crate::backend::BackendPaths::from_executables(worker.clone(), worker);
    let manager = Manager::with_backends(backends, temp.path().to_path_buf());
    let socket = temp.path().join("runtime/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
    wait_for_socket(&socket);
    let mut next = Assignment::new(vec!["DP-1".into()], Source::video("/wall/b.mp4"));
    next.transition = Some(paper_control::TransitionPolicy {
        from: Some("/wall/a.png".into()),
        notice_ms: Some(NOTICE_MS),
        ..Default::default()
    });
    let apply = ApplyRequest { assignments: vec![next], replace_all: false, policy: None };
    let mut stream = UnixStream::connect(&socket).unwrap();
    let asked = paper_control::monotonic_ms();
    let line = encode_ndjson(&Request::new(4, RequestParams::Apply(apply))).unwrap();
    stream.write_all(line.as_bytes()).unwrap();
    let answer = std::io::read_to_string(stream).unwrap();
    let (notice, result) = answer.split_at(answer.find('\n').unwrap() + 1);
    let notice: paper_control::StartNotice = decode_ndjson(notice).unwrap();
    assert_eq!(notice.id, 4);
    assert!(notice.starting_at_ms >= asked + NOTICE_MS);
    assert!(result.contains("\"result\""), "{result}");
    let stop = StopRequest { outputs: Vec::new() };
    request(&socket, &Request::new(5, RequestParams::Stop(stop)));
    server.join().unwrap();
}

#[test]
fn mixed_apply_lifecycle() {
    let temp = paper_runtime::testing::socket_tempdir();
    let worker = ready_worker(temp.path());
    let manager = Manager::with_backends(
        crate::backend::BackendPaths::from_executables(worker.clone(), worker),
        temp.path().to_path_buf(),
    );
    let socket = temp.path().join("runtime/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
    wait_for_socket(&socket);

    let apply = Request::new(
        4,
        RequestParams::Apply(ApplyRequest {
            assignments: vec![
                Assignment::new(vec!["DP-1".into()], Source::static_file("/wall/a.png")),
                Assignment::new(vec!["DP-2".into()], Source::video("/wall/b.mp4")),
            ],
            replace_all: false,
            policy: Some(RendererPolicy { idle_seconds: Some(5), ..Default::default() }),
        }),
    );
    let apply = serde_json::to_value(request(&socket, &apply)).unwrap();
    assert!(apply["result"].is_object(), "{apply}");
    assert_eq!(apply["result"]["assignments"].as_array().unwrap().len(), 2);
    assert_eq!(apply["result"]["paused"], false);
    assert_eq!(apply["result"]["policy"]["idle_seconds"], 5);
    let pause = serde_json::to_value(request(
        &socket,
        &Request::new(
            5,
            RequestParams::Pause(PauseRequest {
                overrides: std::collections::BTreeMap::new(),
                paused: true,
                outputs: Vec::new(),
            }),
        ),
    ))
    .unwrap();
    assert_eq!(pause["result"]["paused"], true, "{pause}");
    let audio = serde_json::to_value(request(
        &socket,
        &Request::new(
            6,
            RequestParams::AudioSet(AudioSetRequest {
                duck: None,
                outputs: vec!["DP-1".into(), "DP-2".into()],
                mute: Some(false),
                volume: Some(35),
                system_audio: None,
            }),
        ),
    ))
    .unwrap();
    assert_eq!(audio["result"]["updated"], 2, "{audio}");
    let status = serde_json::to_value(request(
        &socket,
        &Request::new(7, RequestParams::Status(StatusRequest {})),
    ))
    .unwrap();
    assert!(status["result"].is_object(), "{status}");
    assert_eq!(status["result"]["assignments"].as_array().unwrap().len(), 2);
    assert_eq!(status["result"]["paused"], true);
    assert_eq!(status["result"]["policy"]["idle_seconds"], 5);
    assert!(
        status["result"]["assignments"]
            .as_array()
            .unwrap()
            .iter()
            .all(|assignment| assignment["mute"] == false && assignment["volume"] == 35)
    );
    let stop = serde_json::to_value(request(
        &socket,
        &Request::new(8, RequestParams::Stop(StopRequest::default())),
    ))
    .unwrap();
    assert_eq!(stop["result"]["stopped"], 2, "{stop}");
    server.join().unwrap();
}

#[test]
fn startup_failure_code() {
    let temp = paper_runtime::testing::socket_tempdir();
    let worker = temp.path().join("worker");
    paper_runtime::testing::write_executable(
        &worker,
        concat!(
            "#!/usr/bin/python3\n",
            "import json, os, socket\n",
            "peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n",
            "peer.connect(os.environ['SKWD_PAPER_READY_SOCKET'])\n",
            "message = {'id': 0, 'method': 'paper.failed', 'params': {",
            "'pid': os.getpid(), 'generation': int(os.environ['SKWD_PAPER_GENERATION']), ",
            "'code': 'renderer_startup', 'message': '[native-scene-gap:light-objects] unsupported object'}}\n",
            "peer.sendall((json.dumps(message, separators=(',', ':')) + '\\n').encode())\n",
            "peer.close()\n",
        ),
    );
    let manager = Manager::with_backends(
        crate::backend::BackendPaths::from_executables(worker.clone(), worker),
        temp.path().to_path_buf(),
    );
    let socket = temp.path().join("runtime/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
    wait_for_socket(&socket);

    let apply = Request::new(
        20,
        RequestParams::Apply(ApplyRequest {
            assignments: vec![Assignment::new(vec!["DP-1".into()], Source::video("/wall/b.mp4"))],
            replace_all: false,
            policy: None,
        }),
    );
    let apply = serde_json::to_value(request(&socket, &apply)).unwrap();
    assert_eq!(apply["error"]["code"], "apply_failed");
    assert!(apply["error"]["message"].as_str().unwrap().contains("native-scene-gap:light-objects"));
    server.join().unwrap();
}

#[test]
fn span_take_refusal() {
    let temp = paper_runtime::testing::socket_tempdir();
    let missing = temp.path().join("worker");
    let backends = crate::backend::BackendPaths::from_executables(missing.clone(), missing);
    let mut manager = crate::manager::Manager::with_backends(backends, temp.path().to_path_buf());
    let take = serde_json::json!({
        "effect": "topo-lines",
        "from": "/cache/a.webp",
        "analysis": {
            "from": "/cache/a/analysis.json",
            "to": "/cache/b/analysis.json",
            "from_source": "/cache/a.webp",
            "to_source": "/cache/b.webp",
        },
    });
    let drawing = serde_json::json!({
        "effect": paper_control::DRAWING_EFFECT,
        "from": "/cache/a.webp",
        "drawing": {"artifact": "/cache/b/drawing.json"},
        "drawing_source": "/cache/b.webp",
    });
    for transition in [take, drawing] {
        let mut item = Assignment::new(vec!["DP-1".into(), "DP-2".into()], Source::video("/b.mp4"));
        item.fill_mode = paper_control::FillMode::Span;
        item.transition = Some(serde_json::from_value(transition).unwrap());
        let request = ApplyRequest { assignments: vec![item], replace_all: true, policy: None };
        let error = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(manager.begin_apply(&request, &temp.path().join("paper.sock")))
            .err()
            .expect("span refusal");
        assert_eq!(apply_rejection_code(&error), "transition_unavailable", "{error:#}");
    }
}

#[test]
fn idle_loop_no_sweeps() {
    let temp = paper_runtime::testing::socket_tempdir();
    let worker = temp.path().join("worker");
    paper_runtime::testing::write_executable(
        &worker,
        concat!(
            "#!/usr/bin/python3\n",
            "import json, os, socket, sys\n",
            "peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n",
            "peer.connect(os.environ['SKWD_PAPER_READY_SOCKET'])\n",
            "message = {'id': 0, 'method': 'paper.ready', 'params': {'pid': os.getpid(), 'generation': int(os.environ['SKWD_PAPER_GENERATION'])}}\n",
            "peer.sendall((json.dumps(message, separators=(',', ':')) + '\\n').encode())\n",
            "peer.close()\n",
            "for line in sys.stdin:\n",
            "    pass\n",
        ),
    );
    let manager = Manager::with_backends(
        crate::backend::BackendPaths::from_executables(worker.clone(), worker),
        temp.path().to_path_buf(),
    );
    let sweeps = manager.refresh_sweeps();
    let socket = temp.path().join("runtime/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
    wait_for_socket(&socket);

    let apply = Request::new(
        30,
        RequestParams::Apply(ApplyRequest {
            assignments: vec![Assignment::new(
                vec!["DP-1".into()],
                Source::static_file("/wall/a.png"),
            )],
            replace_all: false,
            policy: None,
        }),
    );
    let apply = serde_json::to_value(request(&socket, &apply)).unwrap();
    assert_eq!(apply["result"]["assignments"].as_array().unwrap().len(), 1);
    let baseline = sweeps.load(std::sync::atomic::Ordering::Relaxed);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(sweeps.load(std::sync::atomic::Ordering::Relaxed), baseline);
    let stop = serde_json::to_value(request(
        &socket,
        &Request::new(31, RequestParams::Stop(StopRequest::default())),
    ))
    .unwrap();
    assert_eq!(stop["result"]["stopped"], 1);
    server.join().unwrap();
}

fn wait_for_socket(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !path.exists() {
        assert!(Instant::now() < deadline, "server did not bind");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn request(path: &Path, request: &Request) -> paper_control::Response<serde_json::Value> {
    let mut stream = UnixStream::connect(path).unwrap();
    stream.write_all(encode_ndjson(&request).unwrap().as_bytes()).unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    decode_ndjson(&line).unwrap()
}

#[test]
fn mapped_still_spawns_overlay() {
    let temp = paper_runtime::testing::socket_tempdir();
    let worker = temp.path().join("worker");
    paper_runtime::testing::write_executable(
        &worker,
        concat!(
            "#!/usr/bin/python3\n",
            "import json, os, pathlib, socket, sys, time\n",
            "overlay = pathlib.Path(sys.argv[0]).parent / 'overlay'\n",
            "def send(method, **extra):\n",
            "    peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n",
            "    peer.connect(os.environ['SKWD_PAPER_READY_SOCKET'])\n",
            "    message = {'id': 0, 'method': method, 'params': {'pid': os.getpid(), 'generation': int(os.environ['SKWD_PAPER_GENERATION']), **extra}}\n",
            "    peer.sendall((json.dumps(message, separators=(',', ':')) + '\\n').encode())\n",
            "    peer.close()\n",
            "if '--transition-hold' in sys.argv:\n",
            "    overlay.touch()\n",
            "elif os.environ.get('SKWD_PAPER_SIGNAL_MAPPED') == '1':\n",
            "    send('paper.mapped')\n",
            "    deadline = time.monotonic() + 5\n",
            "    while not overlay.exists():\n",
            "        if time.monotonic() > deadline:\n",
            "            send('paper.failed', code='overlay_missing', message='no overlay after paper.mapped')\n",
            "            sys.exit(1)\n",
            "        time.sleep(0.01)\n",
            "send('paper.ready')\n",
            "for line in sys.stdin:\n",
            "    command = json.loads(line)\n",
            "    if command.get('reveal') or command.get('blank') or command.get('pause') is False:\n",
            "        send('paper.ready')\n",
        ),
    );
    let manager = Manager::with_backends(
        crate::backend::BackendPaths::from_executables(worker.clone(), worker),
        temp.path().to_path_buf(),
    );
    let socket = temp.path().join("runtime/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
    wait_for_socket(&socket);

    for (id, path, transition) in [
        (40, "/wall/a.png", None),
        (41, "/wall/b.png", Some(paper_control::TransitionPolicy::default())),
    ] {
        let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file(path));
        assignment.transition = transition;
        let apply = Request::new(
            id,
            RequestParams::Apply(ApplyRequest {
                assignments: vec![assignment],
                replace_all: false,
                policy: None,
            }),
        );
        let apply = serde_json::to_value(request(&socket, &apply)).unwrap();
        assert_eq!(apply["result"]["assignments"][0]["source"]["path"], path, "{apply}");
    }
    assert!(temp.path().join("overlay").exists());
    let stop = serde_json::to_value(request(
        &socket,
        &Request::new(42, RequestParams::Stop(StopRequest::default())),
    ))
    .unwrap();
    assert_eq!(stop["result"]["stopped"], 1);
    server.join().unwrap();
}

fn events(path: &Path, until: &[String]) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let lines: Vec<String> =
            std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_owned).collect();
        let seen = until.iter().all(|event| lines.iter().any(|line| line.starts_with(event)));
        if seen || Instant::now() >= deadline {
            return lines;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn event_server(directory: &Path) -> (std::path::PathBuf, std::thread::JoinHandle<()>) {
    let worker = directory.join("worker");
    paper_runtime::testing::write_executable(
        &worker,
        concat!(
            "#!/usr/bin/python3\n",
            "import json, os, pathlib, signal, socket, sys, time\n",
            "base = pathlib.Path(sys.argv[0]).parent\n",
            "log = base / 'events'\n",
            "held = '--transition-hold' in sys.argv\n",
            "role = 'overlay' if held else 'still'\n",
            "def note(event):\n",
            "    with open(log, 'a') as out:\n",
            "        out.write(f'{event} {role} {os.getpid()}\\n')\n",
            "def stop(*_):\n",
            "    note('exit')\n",
            "    sys.exit(0)\n",
            "signal.signal(signal.SIGTERM, stop)\n",
            "def send(method):\n",
            "    peer = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n",
            "    peer.connect(os.environ['SKWD_PAPER_READY_SOCKET'])\n",
            "    message = {'id': 0, 'method': method, 'params': {'pid': os.getpid(), 'generation': int(os.environ['SKWD_PAPER_GENERATION'])}}\n",
            "    peer.sendall((json.dumps(message) + '\\n').encode())\n",
            "    peer.close()\n",
            "if os.environ.get('SKWD_PAPER_SIGNAL_MAPPED') == '1':\n",
            "    send('paper.mapped')\n",
            "send('paper.ready')\n",
            "for line in sys.stdin:\n",
            "    command = json.loads(line)\n",
            "    if command.get('reveal'):\n",
            "        note('reveal')\n",
            "        if (base / 'fail-reveal').exists():\n",
            "            sys.exit(1)\n",
            "        send('paper.ready')\n",
            "    if command.get('blank'):\n",
            "        note('blank')\n",
            "        send('paper.ready')\n",
            "    if held and command.get('pause') is False:\n",
            "        note('start')\n",
            "        time.sleep(0.2)\n",
            "        note('finished')\n",
            "        send('paper.ready')\n",
            "note('exit')\n",
        ),
    );
    let manager = Manager::with_backends(
        crate::backend::BackendPaths::from_executables(worker.clone(), worker),
        directory.to_path_buf(),
    );
    let socket = directory.join("runtime/paper.sock");
    let server_socket = socket.clone();
    let server = std::thread::spawn(move || run_with_manager(&server_socket, manager).unwrap());
    wait_for_socket(&socket);
    (socket, server)
}

fn transition_applies(socket: &Path) -> Vec<serde_json::Value> {
    [
        (50, "/wall/a.png", None),
        (51, "/wall/b.png", Some(paper_control::TransitionPolicy::default())),
    ]
    .into_iter()
    .map(|(id, path, transition)| {
        let mut assignment = Assignment::new(vec!["DP-1".into()], Source::static_file(path));
        assignment.transition = transition;
        let apply = Request::new(
            id,
            RequestParams::Apply(ApplyRequest {
                assignments: vec![assignment],
                replace_all: false,
                policy: None,
            }),
        );
        serde_json::to_value(request(socket, &apply)).unwrap()
    })
    .collect()
}

fn stop_all(socket: &Path, server: std::thread::JoinHandle<()>) {
    let stop = serde_json::to_value(request(
        socket,
        &Request::new(52, RequestParams::Stop(StopRequest::default())),
    ))
    .unwrap();
    assert_eq!(stop["result"]["stopped"], 1);
    server.join().unwrap();
}

#[test]
fn overlay_done_reveals_still() {
    let temp = paper_runtime::testing::socket_tempdir();
    let (socket, server) = event_server(temp.path());
    let started = Instant::now();
    let pids: Vec<u64> = transition_applies(&socket)
        .iter()
        .map(|apply| apply["result"]["assignments"][0]["pid"].as_u64().unwrap())
        .collect();
    assert!(started.elapsed() < DEFAULT_READY_TIMEOUT / 2, "applies waited out readiness");
    let old_exit = format!("exit still {}", pids[0]);
    let lines = events(&temp.path().join("events"), &["exit overlay".into(), old_exit.clone()]);
    let at = |event: &str| {
        lines.iter().position(|line| line.starts_with(event)).unwrap_or_else(|| panic!("{lines:?}"))
    };
    let reveal = at(&format!("reveal still {}", pids[1]));
    let blank = at(&format!("blank still {}", pids[0]));
    assert!(at("finished overlay") < reveal, "{lines:?}");
    assert!(reveal < blank && blank < at(&old_exit), "{lines:?}");
    assert!(reveal < at("exit overlay"), "{lines:?}");
    stop_all(&socket, server);
}

#[test]
fn reveal_failure_rolls_back() {
    let temp = paper_runtime::testing::socket_tempdir();
    std::fs::write(temp.path().join("fail-reveal"), []).unwrap();
    let (socket, server) = event_server(temp.path());
    let applies = transition_applies(&socket);
    assert!(applies[1]["result"].is_object(), "{}", applies[1]);
    let first = &applies[0]["result"]["assignments"][0];
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        let status = serde_json::to_value(request(
            &socket,
            &Request::new(53, RequestParams::Status(StatusRequest {})),
        ))
        .unwrap();
        let assignments = &status["result"]["assignments"];
        if assignments[0]["pid"] == first["pid"] || Instant::now() >= deadline {
            break status;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let assignments = status["result"]["assignments"].as_array().unwrap();
    assert_eq!(assignments.len(), 1, "{status}");
    assert_eq!(assignments[0]["source"]["path"], "/wall/a.png");
    assert_eq!(assignments[0]["pid"], first["pid"]);
    stop_all(&socket, server);
}

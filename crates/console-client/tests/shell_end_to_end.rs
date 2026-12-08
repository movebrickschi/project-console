//! Local PTY console end-to-end: spawn a real shell in the daemon, type a
//! command, and read the echo back through `shell.attach`.

#![forbid(unsafe_code)]

use std::{fs, path::PathBuf, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_client::{ClientConfig, ConnectionState, DaemonClient};
use console_proto::{
    AckResult, AppPaths, AttachShellSessionParams, AttachShellSessionResult,
    CloseShellSessionParams, EventTopic, ListShellSessionsResult, OpenShellSessionParams,
    RenameShellSessionParams, RpcMethod, ShellSessionId, ShellSessionResult, ShutdownParams,
    SshSessionState, SubscribeParams, SubscribeResult, WriteShellSessionParams,
};
use tokio::time::Instant;
use uuid::Uuid;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-shell-e2e-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("temporary root should be created");
        Self(path)
    }

    fn paths(&self) -> AppPaths {
        AppPaths::from_root(&self.0)
    }
}

impl Drop for TemporaryRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace_binary(name: &str) -> PathBuf {
    let mut directory = std::env::current_exe().expect("test executable path should be available");
    directory.pop();
    directory.pop();
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let candidate = directory.join(file);
    assert!(
        candidate.is_file(),
        "{} is missing at {}; run `cargo test --workspace` or `cargo build -p console-daemon`",
        name,
        candidate.display()
    );
    candidate
}

async fn connect(paths: &AppPaths, label: &str) -> DaemonClient {
    let client = DaemonClient::spawn(
        ClientConfig::new(paths.clone(), label)
            .with_daemon_program(workspace_binary("project-console-daemon"))
            .with_request_timeout(Duration::from_secs(30)),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = client.status();
        if status.state == ConnectionState::Connected {
            return client;
        }
        assert!(
            Instant::now() < deadline,
            "{label} never connected: {status:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `CSI 6 n`, the escape sequence a program sends to ask for the cursor
/// position, and the `CSI row ; col R` a terminal answers with.
const CURSOR_POSITION_QUERY: &str = "\u{1b}[6n";
const CURSOR_POSITION_REPORT: &str = "\u{1b}[1;1R";

async fn write_shell(client: &DaemonClient, session_id: &ShellSessionId, bytes: &[u8]) {
    let _: AckResult = client
        .call_typed(
            RpcMethod::ShellWrite,
            &WriteShellSessionParams {
                session_id: session_id.clone(),
                data_base64: STANDARD.encode(bytes),
            },
        )
        .await
        .expect("shell.write");
}

#[tokio::test]
async fn local_shell_echoes_a_command() {
    let root = TemporaryRoot::new();
    let client = connect(&root.paths(), "shell-e2e").await;

    let _: SubscribeResult = client
        .call_typed(
            RpcMethod::EventsSubscribe,
            &SubscribeParams {
                topics: vec![EventTopic::Shell],
                run_ids: vec![],
            },
        )
        .await
        .expect("subscribe");

    let opened: ShellSessionResult = client
        .call_typed(
            RpcMethod::ShellOpen,
            &OpenShellSessionParams {
                cols: 80,
                rows: 24,
                cwd: Some(root.0.to_string_lossy().into_owned()),
            },
        )
        .await
        .expect("shell.open");
    assert_eq!(opened.session.state, SshSessionState::Connecting);

    let token = "PROJECT_CONSOLE_SHELL_OK";
    let command = if cfg!(windows) {
        format!("echo {token}\r")
    } else {
        format!("echo {token}\n")
    };

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut output = String::new();
    let mut after_seq = None;
    let mut wrote = false;
    let mut answered_cursor_query = false;
    while Instant::now() < deadline {
        let attached: AttachShellSessionResult = client
            .call_typed(
                RpcMethod::ShellAttach,
                &AttachShellSessionParams {
                    session_id: opened.session.id.clone(),
                    after_seq,
                },
            )
            .await
            .expect("shell.attach");
        if attached.session.state == SshSessionState::Failed {
            panic!("shell failed: {:?}", attached.session.error);
        }
        if attached.session.state == SshSessionState::Connected && !wrote {
            write_shell(&client, &opened.session.id, command.as_bytes()).await;
            wrote = true;
        }
        for chunk in attached.chunks {
            after_seq = Some(chunk.seq);
            if let Ok(text) =
                String::from_utf8(STANDARD.decode(&chunk.data_base64).unwrap_or_default())
            {
                output.push_str(&text);
            }
        }
        // PowerShell (and ConPTY inherit-cursor) ask where the cursor is
        // before drawing a prompt and block until something answers. The
        // daemon replies to the inherit-cursor query; the GUI's emulator
        // answers later ones. This test stands in for the emulator.
        if !answered_cursor_query && output.contains(CURSOR_POSITION_QUERY) {
            write_shell(
                &client,
                &opened.session.id,
                CURSOR_POSITION_REPORT.as_bytes(),
            )
            .await;
            answered_cursor_query = true;
        }
        if output.contains(token) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    assert!(
        output.contains(token),
        "expected {token} in PTY output, got {output:?}"
    );

    let renamed: ShellSessionResult = client
        .call_typed(
            RpcMethod::ShellRename,
            &RenameShellSessionParams {
                session_id: opened.session.id.clone(),
                title: "  构建机  ".to_owned(),
            },
        )
        .await
        .expect("shell.rename");
    assert_eq!(renamed.session.title, "构建机");

    let listed: ListShellSessionsResult = client
        .call_typed(RpcMethod::ShellList, &console_proto::EmptyParams {})
        .await
        .expect("shell.list");
    assert_eq!(listed.items.len(), 1);
    assert_eq!(listed.items[0].title, "构建机");

    let _: AckResult = client
        .call_typed(
            RpcMethod::ShellClose,
            &CloseShellSessionParams {
                session_id: opened.session.id,
            },
        )
        .await
        .expect("shell.close");

    let _: AckResult = client
        .call_typed(RpcMethod::SystemShutdown, &ShutdownParams { force: true })
        .await
        .expect("shutdown");
}

#[tokio::test]
async fn attach_pages_stay_under_the_frame_limit_after_a_flood() {
    let root = TemporaryRoot::new();
    let client = connect(&root.paths(), "shell-flood").await;

    let opened: ShellSessionResult = client
        .call_typed(
            RpcMethod::ShellOpen,
            &OpenShellSessionParams {
                cols: 120,
                rows: 30,
                cwd: Some(root.0.to_string_lossy().into_owned()),
            },
        )
        .await
        .expect("shell.open");
    let session_id = opened.session.id.clone();

    // Wait until the shell is up, answering its cursor query like a terminal.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut answered = false;
    loop {
        let attached: AttachShellSessionResult = client
            .call_typed(
                RpcMethod::ShellAttach,
                &AttachShellSessionParams {
                    session_id: session_id.clone(),
                    after_seq: None,
                },
            )
            .await
            .expect("shell.attach");
        let text: String = attached
            .chunks
            .iter()
            .filter_map(|chunk| String::from_utf8(STANDARD.decode(&chunk.data_base64).ok()?).ok())
            .collect();
        if !answered && text.contains(CURSOR_POSITION_QUERY) {
            write_shell(&client, &session_id, CURSOR_POSITION_REPORT.as_bytes()).await;
            answered = true;
        }
        if attached.session.state == SshSessionState::Connected && text.contains('>') {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "shell never showed a prompt: {text:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // First thousands of tiny spinner redraws (one PTY chunk each, so the
    // per-chunk JSON envelope outweighs the payload), then colourful,
    // wide-character lines: the two shapes a TUI such as Grok produces.
    let command = if cfg!(windows) {
        "$e=[char]27; 1..1500 | % { [Console]::Write(\"$e[?25l$e[20;1H$e[2K$e[38;2;120;200;255m*$e[0m $e[1;38;5;214mThinking $_$e[0m$e[?25h\"); Start-Sleep -Milliseconds 10 }; 1..4000 | % { \"$e[3$($_ % 8)m$e[1m第 $_ 行 \" + ('█' * 90) + \"$e[0m\" }; echo ('FLOOD' + '_DONE')\r"
    } else {
        "for i in $(seq 1 4000); do printf '\\033[3%dm\\033[1m第 %d 行 %s\\033[0m\\n' $((i % 8)) $i \"$(printf '█%.0s' $(seq 1 90))\"; done; echo FLOOD''_DONE\n"
    };
    write_shell(&client, &session_id, command.as_bytes()).await;

    // Follow the output like a terminal would, answering cursor-position
    // queries (ConPTY stalls until someone does), until the flood finishes.
    let deadline = Instant::now() + Duration::from_secs(240);
    let mut follow_seq = None;
    let mut tail = String::new();
    loop {
        let attached: AttachShellSessionResult = client
            .call_typed(
                RpcMethod::ShellAttach,
                &AttachShellSessionParams {
                    session_id: session_id.clone(),
                    after_seq: follow_seq,
                },
            )
            .await
            .expect("shell.attach while following");
        for chunk in &attached.chunks {
            follow_seq = Some(chunk.seq);
            let bytes = STANDARD.decode(&chunk.data_base64).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes);
            for _ in 0..text.matches(CURSOR_POSITION_QUERY).count() {
                write_shell(&client, &session_id, CURSOR_POSITION_REPORT.as_bytes()).await;
            }
            tail.push_str(&text);
            if tail.len() > 4096 {
                let mut cut = tail.len() - 2048;
                while !tail.is_char_boundary(cut) {
                    cut += 1;
                }
                tail = tail.split_off(cut);
            }
        }
        if tail.contains("FLOOD_DONE") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "flood never finished, last seq {follow_seq:?}"
        );
        if !attached.more {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    eprintln!("flood finished at seq {follow_seq:?}");

    // Replay the whole retained scrollback page by page like the GUI does.
    let mut after_seq = None;
    let mut pages = 0;
    let mut max_chunks = 0;
    loop {
        let attached: AttachShellSessionResult = client
            .call_typed(
                RpcMethod::ShellAttach,
                &AttachShellSessionParams {
                    session_id: session_id.clone(),
                    after_seq,
                },
            )
            .await
            .expect("every attach page must fit in one frame");
        let encoded = serde_json::to_vec(&attached).expect("serialize").len();
        eprintln!(
            "attach page {pages}: {} chunks, {encoded} bytes, more={}",
            attached.chunks.len(),
            attached.more
        );
        assert!(encoded < console_proto::MAX_FRAME_BYTES);
        let chunk_bytes = serde_json::to_vec(&attached.chunks)
            .expect("serialize")
            .len();
        assert!(
            chunk_bytes <= console_proto::MAX_FRAME_BYTES / 2,
            "chunk budget: {chunk_bytes}"
        );
        max_chunks = max_chunks.max(attached.chunks.len());
        pages += 1;
        if let Some(last) = attached.chunks.last() {
            after_seq = Some(last.seq);
        }
        if !attached.more {
            break;
        }
    }
    assert!(pages >= 1);
    eprintln!("largest page held {max_chunks} chunks");

    let _: AckResult = client
        .call_typed(RpcMethod::SystemShutdown, &ShutdownParams { force: true })
        .await
        .expect("shutdown");
}

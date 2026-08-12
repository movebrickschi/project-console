//! Deterministic child-process fixture for process-manager integration tests.

#![forbid(unsafe_code)]

use std::{
    env, fs, io,
    io::Write as _,
    path::Path,
    process::{Command, ExitCode, Stdio},
    thread,
    time::Duration,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("process fixture failed: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> io::Result<u8> {
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap_or_default();
    match mode.as_str() {
        "exit" => Ok(parse::<u8>(args.next(), "exit code")?),
        "sleep" => {
            thread::sleep(Duration::from_millis(parse(args.next(), "sleep duration")?));
            Ok(0)
        }
        "flood" => {
            flood(parse(args.next(), "byte count")?)?;
            Ok(0)
        }
        "mixed-logs" => {
            mixed_logs()?;
            Ok(0)
        }
        "write-args" => {
            let destination = args
                .next()
                .ok_or_else(|| invalid("missing argument dump path"))?;
            // One per line: the payload deliberately contains characters a
            // shell might mangle, but never a newline.
            fs::write(destination, args.collect::<Vec<_>>().join("\n"))?;
            Ok(0)
        }
        "line-flood" => {
            line_flood(
                parse(args.next(), "line count")?,
                parse(args.next(), "payload bytes")?,
            )?;
            Ok(0)
        }
        "tree" => {
            let marker = args
                .next()
                .ok_or_else(|| invalid("missing descendant marker path"))?;
            let delay = args
                .next()
                .ok_or_else(|| invalid("missing descendant delay"))?;
            Command::new(env::current_exe()?)
                .args(["delayed-write", &marker, &delay])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            // One line of output lets log assertions cover this mode too.
            println!("tree-root-started");
            io::stdout().flush()?;
            thread::sleep(Duration::from_secs(60));
            Ok(0)
        }
        "root-exit-with-child" => {
            let marker = args
                .next()
                .ok_or_else(|| invalid("missing descendant marker path"))?;
            let delay = args
                .next()
                .ok_or_else(|| invalid("missing descendant delay"))?;
            Command::new(env::current_exe()?)
                .args(["delayed-write", &marker, &delay])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(0)
        }
        "delayed-write" => {
            let marker = args.next().ok_or_else(|| invalid("missing marker path"))?;
            let delay = parse(args.next(), "write delay")?;
            thread::sleep(Duration::from_millis(delay));
            fs::write(marker, b"descendant survived")?;
            Ok(0)
        }
        "ignore-term" => ignore_term().await,
        "counted-crash" => {
            let counter = args
                .next()
                .ok_or_else(|| invalid("missing crash counter path"))?;
            increment(Path::new(&counter))?;
            Ok(23)
        }
        "counted-sleep" => {
            let counter = args
                .next()
                .ok_or_else(|| invalid("missing start counter path"))?;
            increment(Path::new(&counter))?;
            thread::sleep(Duration::from_secs(60));
            Ok(0)
        }
        "logged-sleep" => {
            let counter = args
                .next()
                .ok_or_else(|| invalid("missing start counter path"))?;
            let count = increment(Path::new(&counter))?;
            println!("stdout-start-{count}");
            eprintln!("stderr-start-{count}");
            io::stdout().flush()?;
            io::stderr().flush()?;
            thread::sleep(Duration::from_secs(60));
            Ok(0)
        }
        _ => Err(invalid("unknown fixture mode")),
    }
}

fn flood(byte_count: usize) -> io::Result<()> {
    let chunk = vec![b'x'; 16 * 1024];
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    let mut remaining = byte_count;
    while remaining > 0 {
        let length = remaining.min(chunk.len());
        stdout.write_all(&chunk[..length])?;
        stderr.write_all(&chunk[..length])?;
        remaining -= length;
    }
    stdout.flush()?;
    stderr.flush()
}

fn mixed_logs() -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    stdout.write_all(b"stdout-one\r\ninvalid-utf8:\xff\n")?;
    stdout.flush()?;
    stderr.write_all(b"stderr-one\n")?;
    stderr.flush()?;

    stdout.write_all(&vec![b'L'; 70 * 1024])?;
    stdout.write_all(b"\nstdout-eof")?;
    stdout.flush()?;
    stderr.write_all(b"stderr-eof")?;
    stderr.flush()
}

fn line_flood(line_count: usize, payload_bytes: usize) -> io::Result<()> {
    let payload = vec![b'x'; payload_bytes];
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    for index in 0..line_count {
        write!(stdout, "stdout-{index:06}-")?;
        stdout.write_all(&payload)?;
        stdout.write_all(b"\n")?;
        write!(stderr, "stderr-{index:06}-")?;
        stderr.write_all(&payload)?;
        stderr.write_all(b"\n")?;
    }
    stdout.flush()?;
    stderr.flush()
}

fn increment(path: &Path) -> io::Result<u32> {
    let current = fs::read_to_string(path)
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or(0);
    let next = current + 1;
    fs::write(path, next.to_string())?;
    Ok(next)
}

fn parse<T>(value: Option<String>, label: &str) -> io::Result<T>
where
    T: std::str::FromStr,
{
    value
        .ok_or_else(|| invalid(format!("missing {label}")))?
        .parse()
        .map_err(|_| invalid(format!("invalid {label}")))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(unix)]
async fn ignore_term() -> io::Result<u8> {
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    while terminate.recv().await.is_some() {}
    Ok(0)
}

#[cfg(windows)]
async fn ignore_term() -> io::Result<u8> {
    tokio::time::sleep(Duration::from_secs(60)).await;
    Ok(0)
}

#[cfg(not(any(unix, windows)))]
async fn ignore_term() -> io::Result<u8> {
    tokio::time::sleep(Duration::from_secs(60)).await;
    Ok(0)
}

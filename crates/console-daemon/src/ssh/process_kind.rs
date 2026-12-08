//! Classify a remote process from its command line and cgroup.
//!
//! Matching is table-driven and runs in the daemon so the GUI never has its
//! own heuristics. More specific rules come first. Kind is decided from
//! `comm` (plus optional arg constraints); cgroup is only used for
//! container id / unit.

use console_proto::ProcessFamily;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KindInfo {
    pub kind: &'static str,
    pub label: &'static str,
    pub family: ProcessFamily,
}

struct Rule {
    info: KindInfo,
    comms: &'static [&'static str],
    args_any: &'static [&'static str],
}

impl Rule {
    fn matches(&self, comm: &str, command: &str) -> bool {
        if !self.comms.iter().any(|name| comm_matches(comm, name)) {
            return false;
        }
        self.args_any.is_empty() || self.args_any.iter().any(|needle| command.contains(needle))
    }
}

fn comm_matches(comm: &str, name: &str) -> bool {
    if comm == name {
        return true;
    }
    let Some(rest) = comm.strip_prefix(name) else {
        return false;
    };
    let Some(first) = rest.chars().next() else {
        return false;
    };
    first == '.'
        || first.is_ascii_digit()
        || (first == '-' && rest.chars().nth(1).is_some_and(|ch| ch.is_ascii_digit()))
}

const PROCESS: KindInfo = KindInfo {
    kind: "process",
    label: "进程",
    family: ProcessFamily::Process,
};

const DOCKER_CONTAINER: KindInfo = KindInfo {
    kind: "docker",
    label: "Docker",
    family: ProcessFamily::Container,
};

const PODMAN: KindInfo = KindInfo {
    kind: "podman",
    label: "Podman",
    family: ProcessFamily::Container,
};

const CRIO: KindInfo = KindInfo {
    kind: "crio",
    label: "CRI-O",
    family: ProcessFamily::Engine,
};

const LXC: KindInfo = KindInfo {
    kind: "lxc",
    label: "LXC",
    family: ProcessFamily::Container,
};

const RULES: &[Rule] = &[
    Rule {
        info: KindInfo {
            kind: "tomcat",
            label: "Tomcat",
            family: ProcessFamily::Runtime,
        },
        comms: &["java", "jsvc"],
        args_any: &["org.apache.catalina", "catalina.home", "catalina.base"],
    },
    Rule {
        info: KindInfo {
            kind: "spring",
            label: "Spring",
            family: ProcessFamily::Runtime,
        },
        comms: &["java"],
        args_any: &["org.springframework", "spring-boot"],
    },
    Rule {
        info: KindInfo {
            kind: "es",
            label: "Elasticsearch",
            family: ProcessFamily::Data,
        },
        comms: &["java"],
        args_any: &["org.elasticsearch"],
    },
    Rule {
        info: KindInfo {
            kind: "kafka",
            label: "Kafka",
            family: ProcessFamily::Queue,
        },
        comms: &["java"],
        args_any: &["kafka.kafka"],
    },
    Rule {
        info: KindInfo {
            kind: "rocketmq",
            label: "RocketMQ",
            family: ProcessFamily::Queue,
        },
        comms: &["java"],
        args_any: &["org.apache.rocketmq"],
    },
    Rule {
        info: KindInfo {
            kind: "jenkins",
            label: "Jenkins",
            family: ProcessFamily::App,
        },
        comms: &["java"],
        args_any: &["jenkins.war", "hudson.war", "jenkins.main"],
    },
    Rule {
        info: KindInfo {
            kind: "java",
            label: "Java",
            family: ProcessFamily::Runtime,
        },
        comms: &["java", "jsvc"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "pm2",
            label: "PM2",
            family: ProcessFamily::Runtime,
        },
        comms: &["pm2"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "node",
            label: "Node",
            family: ProcessFamily::Runtime,
        },
        comms: &["node", "nodejs"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "gunicorn",
            label: "Gunicorn",
            family: ProcessFamily::Runtime,
        },
        comms: &["gunicorn"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "uwsgi",
            label: "uWSGI",
            family: ProcessFamily::Runtime,
        },
        comms: &["uwsgi"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "celery",
            label: "Celery",
            family: ProcessFamily::Runtime,
        },
        comms: &["celery"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "python",
            label: "Python",
            family: ProcessFamily::Runtime,
        },
        comms: &["python", "python2", "python3"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "php",
            label: "PHP",
            family: ProcessFamily::Runtime,
        },
        comms: &["php", "php-fpm", "php-cgi"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "puma",
            label: "Puma",
            family: ProcessFamily::Runtime,
        },
        comms: &["puma"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "unicorn",
            label: "Unicorn",
            family: ProcessFamily::Runtime,
        },
        comms: &["unicorn", "unicorn_rails"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "ruby",
            label: "Ruby",
            family: ProcessFamily::Runtime,
        },
        comms: &["ruby"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "dotnet",
            label: ".NET",
            family: ProcessFamily::Runtime,
        },
        comms: &["dotnet", "mono"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "perl",
            label: "Perl",
            family: ProcessFamily::Runtime,
        },
        comms: &["perl", "perl5"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "elixir",
            label: "Elixir",
            family: ProcessFamily::Runtime,
        },
        comms: &["elixir", "iex", "mix"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "lua",
            label: "Lua",
            family: ProcessFamily::Runtime,
        },
        comms: &["lua", "luajit"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "rabbitmq",
            label: "RabbitMQ",
            family: ProcessFamily::Queue,
        },
        comms: &["beam.smp", "erl"],
        args_any: &["rabbit"],
    },
    Rule {
        info: KindInfo {
            kind: "elixir",
            label: "Elixir",
            family: ProcessFamily::Runtime,
        },
        comms: &["beam.smp", "erl"],
        args_any: &["elixir", "mix"],
    },
    Rule {
        info: KindInfo {
            kind: "erlang",
            label: "Erlang",
            family: ProcessFamily::Runtime,
        },
        comms: &["beam.smp", "erl"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "dockerd",
            label: "Docker 引擎",
            family: ProcessFamily::Engine,
        },
        comms: &["dockerd", "docker-init"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "containerd",
            label: "containerd",
            family: ProcessFamily::Engine,
        },
        comms: &["containerd"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "kubelet",
            label: "Kubelet",
            family: ProcessFamily::Engine,
        },
        comms: &["kubelet"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "pause",
            label: "K8s Pause",
            family: ProcessFamily::Container,
        },
        comms: &["pause", "pod-infra"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "crio",
            label: "CRI-O",
            family: ProcessFamily::Engine,
        },
        comms: &["crio"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "podman",
            label: "Podman",
            family: ProcessFamily::Container,
        },
        comms: &["podman"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "lxc",
            label: "LXC",
            family: ProcessFamily::Container,
        },
        comms: &["lxc-start", "lxcfs"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "nginx",
            label: "Nginx",
            family: ProcessFamily::Web,
        },
        comms: &["nginx", "openresty"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "httpd",
            label: "Apache",
            family: ProcessFamily::Web,
        },
        comms: &["httpd", "apache2"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "caddy",
            label: "Caddy",
            family: ProcessFamily::Web,
        },
        comms: &["caddy"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "haproxy",
            label: "HAProxy",
            family: ProcessFamily::Web,
        },
        comms: &["haproxy"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "traefik",
            label: "Traefik",
            family: ProcessFamily::Web,
        },
        comms: &["traefik"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "envoy",
            label: "Envoy",
            family: ProcessFamily::Web,
        },
        comms: &["envoy"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "lighttpd",
            label: "Lighttpd",
            family: ProcessFamily::Web,
        },
        comms: &["lighttpd"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "mysql",
            label: "MySQL",
            family: ProcessFamily::Data,
        },
        comms: &["mysqld", "mariadbd"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "postgres",
            label: "Postgres",
            family: ProcessFamily::Data,
        },
        comms: &["postgres", "postmaster"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "redis",
            label: "Redis",
            family: ProcessFamily::Data,
        },
        comms: &["redis-server"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "mongo",
            label: "MongoDB",
            family: ProcessFamily::Data,
        },
        comms: &["mongod"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "clickhouse",
            label: "ClickHouse",
            family: ProcessFamily::Data,
        },
        comms: &["clickhouse-server"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "nats",
            label: "NATS",
            family: ProcessFamily::Queue,
        },
        comms: &["nats-server"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "memcached",
            label: "Memcached",
            family: ProcessFamily::Data,
        },
        comms: &["memcached"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "etcd",
            label: "etcd",
            family: ProcessFamily::Data,
        },
        comms: &["etcd"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "consul",
            label: "Consul",
            family: ProcessFamily::App,
        },
        comms: &["consul"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "sshd",
            label: "SSH",
            family: ProcessFamily::Os,
        },
        comms: &["sshd"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "cron",
            label: "Cron",
            family: ProcessFamily::Os,
        },
        comms: &["cron", "crond"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "supervisord",
            label: "Supervisor",
            family: ProcessFamily::App,
        },
        comms: &["supervisord"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "grafana",
            label: "Grafana",
            family: ProcessFamily::App,
        },
        comms: &["grafana-server"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "prometheus",
            label: "Prometheus",
            family: ProcessFamily::App,
        },
        comms: &["prometheus"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "alertmanager",
            label: "Alertmanager",
            family: ProcessFamily::App,
        },
        comms: &["alertmanager"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "fail2ban",
            label: "Fail2ban",
            family: ProcessFamily::Os,
        },
        comms: &["fail2ban-server"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "rsyslog",
            label: "rsyslog",
            family: ProcessFamily::Os,
        },
        comms: &["rsyslogd"],
        args_any: &[],
    },
    Rule {
        info: KindInfo {
            kind: "systemd",
            label: "systemd",
            family: ProcessFamily::Os,
        },
        comms: &["systemd"],
        args_any: &[],
    },
];

/// Basename of the first command token (`/usr/bin/redis-server -x` → `redis-server`).
pub(crate) fn comm_of(command: &str) -> String {
    let first = command.split_whitespace().next().unwrap_or(command);
    let name = first.rsplit(['/', '\\']).next().unwrap_or(first);
    name.trim().trim_end_matches(':').to_ascii_lowercase()
}

/// True when two container ids (short or full) refer to the same container.
pub(crate) fn same_container_id(left: &str, right: &str) -> bool {
    let a = left.trim().to_ascii_lowercase();
    let b = right.trim().to_ascii_lowercase();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || a.starts_with(&b) || b.starts_with(&a)
}

/// Docker / podman / crio container id (short) from a cgroup path.
pub(crate) fn parse_container_id(cgroup: Option<&str>) -> Option<String> {
    let value = cgroup?;
    for (needle, take_hex) in [
        ("docker-", true),
        ("/docker/", true),
        ("libpod-", true),
        ("/libpod/", true),
        ("crio-", true),
        ("/crio/", true),
        ("cri-containerd-", true),
    ] {
        if let Some(index) = value.find(needle) {
            let rest = &value[index + needle.len()..];
            let token = rest
                .split(['/', '.', ':', '\n', ' '])
                .next()
                .unwrap_or(rest)
                .trim_start_matches(|ch: char| !ch.is_ascii_hexdigit());
            let hex: String = token
                .chars()
                .take_while(|ch| ch.is_ascii_hexdigit())
                .collect();
            if take_hex && hex.len() >= 12 {
                return Some(hex.chars().take(12).collect());
            }
        }
    }
    None
}

/// The systemd service a process belongs to, read from its cgroup path(s).
///
/// The deepest `.service` segment of a path is the unit an operator means: a
/// user service lives at `user@1000.service/app.slice/foo.service`, and
/// `foo.service` is what "restart" has to touch. The `user@UID.service`
/// manager itself is never reported, because restarting it tears down every
/// service of that login rather than the one process that was clicked.
pub(crate) fn parse_unit(cgroup: Option<&str>) -> Option<String> {
    let value = cgroup?;
    value.split([' ', '\n']).find_map(|path| {
        path.rsplit('/')
            .find(|part| is_service_unit(part))
            .map(ToOwned::to_owned)
    })
}

fn is_service_unit(part: &str) -> bool {
    part.len() > ".service".len() && part.ends_with(".service") && !part.starts_with("user@")
}

/// The container a runtime helper serves, read from its own arguments.
///
/// A shim or `conmon` lives in the host's cgroup, not the container's, so the
/// cgroup says nothing; the id is on the command line instead. Knowing it lets
/// the row resolve to the container's name and offer the container actions.
fn container_id_from_args(command: &str, comm: &str) -> Option<String> {
    let args: Vec<&str> = command.split_whitespace().skip(1).collect();
    let raw = if comm.starts_with("containerd-shim") {
        value_of(&args, &["-id"])?
    } else if comm == "conmon" {
        value_of(&args, &["-c", "--cid"])?
    } else {
        return None;
    };
    let hex: String = raw.chars().take_while(char::is_ascii_hexdigit).collect();
    (hex.len() >= 12).then(|| hex.chars().take(12).collect())
}

/// Kind, family, label, plus container id / unit extracted from the cgroup.
pub(crate) fn classify(
    command: &str,
    cgroup: Option<&str>,
) -> (KindInfo, Option<String>, Option<String>) {
    let comm = comm_of(command);
    let command_l = command.to_ascii_lowercase();
    let container_id =
        parse_container_id(cgroup).or_else(|| container_id_from_args(command, &comm));
    let unit = parse_unit(cgroup);
    for rule in RULES {
        if rule.matches(&comm, &command_l) {
            return (rule.info, container_id, unit);
        }
    }
    if comm.starts_with("containerd-shim") || comm == "docker-proxy" || comm == "conmon" {
        return (
            runtime_from_cgroup(cgroup, DOCKER_CONTAINER),
            container_id,
            unit,
        );
    }
    if container_id.is_some() {
        return (
            runtime_from_cgroup(cgroup, DOCKER_CONTAINER),
            container_id,
            unit,
        );
    }
    (PROCESS, container_id, unit)
}

fn runtime_from_cgroup(cgroup: Option<&str>, fallback: KindInfo) -> KindInfo {
    let Some(value) = cgroup else {
        return fallback;
    };
    if value.contains("libpod") {
        PODMAN
    } else if value.contains("crio") || value.contains("/cri-o/") {
        CRIO
    } else if value.contains("/lxc/") || value.contains("lxc.payload") {
        LXC
    } else {
        fallback
    }
}

/// What an operator would call this process, beyond its kind.
///
/// The kind says *what* is running ("Java", "Nginx"); this says *which one*.
/// The systemd unit comes first, since that is the name the process was
/// installed under and the one `restart` acts on. Failing that, the command
/// line is read the way a person would: the jar or script handed to a runtime,
/// the module a server was told to load, the role a daemon announces in its
/// process title. A process of no known kind is named after its executable,
/// because there the label ("进程") says nothing at all.
///
/// Candidates that merely repeat the label or the executable name are dropped
/// so the header never reads "Nginx · nginx". Container names are not derived
/// here — they need the runtime's own listing, which callers overlay.
pub(crate) fn display_name(command: &str, info: &KindInfo, unit: Option<&str>) -> Option<String> {
    let comm = comm_of(command);
    if let Some(stem) = unit.map(unit_stem)
        && !repeats_label(&stem, info, &comm)
    {
        return Some(stem);
    }
    if info.kind == PROCESS.kind {
        return process_title_role(command)
            .or_else(|| Some(comm.clone()))
            .filter(|name| !name.is_empty() && name != "-");
    }
    name_from_command(command, info).filter(|name| !repeats_label(name, info, &comm))
}

/// `nginx.service` → `nginx`; `getty@tty1.service` → `getty@tty1`.
fn unit_stem(unit: &str) -> String {
    unit.strip_suffix(".service").unwrap_or(unit).to_owned()
}

fn repeats_label(candidate: &str, info: &KindInfo, comm: &str) -> bool {
    let lowered = candidate.to_ascii_lowercase();
    lowered == info.kind
        || lowered == comm
        || info
            .label
            .to_ascii_lowercase()
            .split(|ch: char| !ch.is_alphanumeric())
            .any(|word| word == lowered)
}

/// What actually runs, as distinct from what it is called (`display_name`):
/// the jar, script, dll or module handed to a runtime, or failing that the
/// executable itself. Container images are not known here; callers that have
/// asked the runtime overlay them.
pub(crate) fn program_of(command: &str, info: &KindInfo) -> Option<String> {
    let args: Vec<&str> = command.split_whitespace().skip(1).collect();
    artifact_of(&args, info).or_else(|| {
        let comm = comm_of(command);
        (!comm.is_empty() && comm != "-").then_some(comm)
    })
}

fn name_from_command(command: &str, info: &KindInfo) -> Option<String> {
    if let Some(role) = process_title_role(command) {
        return Some(role);
    }
    let args: Vec<&str> = command.split_whitespace().skip(1).collect();
    artifact_of(&args, info)
}

/// The thing a runtime was told to run, when the kind has such a notion.
fn artifact_of(args: &[&str], info: &KindInfo) -> Option<String> {
    match info.kind {
        "tomcat" | "spring" | "es" | "kafka" | "rocketmq" | "jenkins" | "java" => java_name(args),
        "node" | "pm2" => node_name(args),
        "python" => python_name(args),
        "gunicorn" => gunicorn_name(args),
        "uwsgi" => uwsgi_name(args),
        "celery" => value_of(args, &["-A", "--app"]).map(ToOwned::to_owned),
        "php" | "ruby" | "perl" | "lua" => {
            first_operand(args, &[]).map(|path| basename(path).to_owned())
        }
        "dotnet" => args
            .iter()
            .find(|arg| arg.to_ascii_lowercase().ends_with(".dll"))
            .map(|path| basename(path).to_owned()),
        _ => None,
    }
}

/// The role a daemon wrote into its own title: `nginx: master process …` →
/// `master`, `postgres: checkpointer` → `checkpointer`, `php-fpm: pool www` →
/// `pool www`, `sshd: root@pts/0` → `root@pts/0`.
///
/// Only the words before the first path or option count; what follows is the
/// original command line echoed back, not part of the role.
fn process_title_role(command: &str) -> Option<String> {
    let (head, rest) = command.split_once(": ")?;
    if head.is_empty() || head.contains(char::is_whitespace) {
        return None;
    }
    let mut words: Vec<&str> = rest
        .split_whitespace()
        .take_while(|word| !word.starts_with(['/', '-', '[', '(']))
        .collect();
    if words.last() == Some(&"process") {
        words.pop();
    }
    (!words.is_empty()).then(|| words.join(" "))
}

fn java_name(args: &[&str]) -> Option<String> {
    // A Tomcat instance is named by its base directory, whatever jar starts it.
    if let Some(base) = args
        .iter()
        .find_map(|arg| arg.strip_prefix("-Dcatalina.base="))
    {
        return Some(basename(base).to_owned());
    }
    if let Some(jar) = value_of(args, &["-jar"]) {
        return Some(basename(jar).to_owned());
    }
    first_operand(
        args,
        &[
            "-cp",
            "-classpath",
            "--class-path",
            "-p",
            "--module-path",
            "--add-modules",
            "--add-opens",
            "--add-exports",
            "--add-reads",
        ],
    )
    .map(ToOwned::to_owned)
}

fn node_name(args: &[&str]) -> Option<String> {
    if args
        .iter()
        .any(|arg| matches!(*arg, "-e" | "--eval" | "-p" | "--print"))
    {
        return None;
    }
    first_operand(
        args,
        &[
            "-r",
            "--require",
            "--import",
            "--loader",
            "--experimental-loader",
        ],
    )
    .map(|path| script_name(path, NODE_GENERIC_SCRIPTS))
}

fn python_name(args: &[&str]) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match *arg {
            "-c" => return None,
            "-m" => {
                let module = iter.next()?;
                // `-m uvicorn main:app`: the app reference is what tells two
                // uvicorns apart, so it stays attached to the module.
                let target = iter
                    .find(|next| !next.starts_with('-'))
                    .filter(|next| next.contains(':') || next.contains('.'));
                return Some(match target {
                    Some(target) => format!("{module} {target}"),
                    None => (*module).to_owned(),
                });
            }
            _ if arg.starts_with('-') => {}
            path => return Some(script_name(path, PYTHON_GENERIC_SCRIPTS)),
        }
    }
    None
}

fn gunicorn_name(args: &[&str]) -> Option<String> {
    if let Some(name) = value_of(args, &["-n", "--name"]) {
        return Some(name.to_owned());
    }
    first_operand(
        args,
        &[
            "-c",
            "--config",
            "-b",
            "--bind",
            "-w",
            "--workers",
            "-k",
            "--worker-class",
            "-p",
            "--pid",
            "-u",
            "--user",
            "-g",
            "--group",
            "-t",
            "--timeout",
            "-e",
            "--env",
            "--threads",
            "--chdir",
            "--pythonpath",
            "--log-level",
            "--log-file",
            "--access-logfile",
            "--error-logfile",
            "--worker-connections",
            "--max-requests",
            "--max-requests-jitter",
            "--graceful-timeout",
            "--keep-alive",
            "--backlog",
            "--certfile",
            "--keyfile",
        ],
    )
    .map(ToOwned::to_owned)
}

fn uwsgi_name(args: &[&str]) -> Option<String> {
    value_of(args, &["--ini", "--yaml", "--wsgi-file"])
        .map(|path| basename(path).to_owned())
        .or_else(|| value_of(args, &["-w", "--module", "--mount"]).map(ToOwned::to_owned))
}

/// `key value` or `key=value` for any of `keys`.
fn value_of<'a>(args: &[&'a str], keys: &[&str]) -> Option<&'a str> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        for key in keys {
            if arg == key {
                return iter.next().copied();
            }
            if let Some(value) = arg
                .strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('='))
            {
                return Some(value);
            }
        }
    }
    None
}

/// The first argument that is not an option, skipping the values of options
/// listed in `takes_value`.
fn first_operand<'a>(args: &[&'a str], takes_value: &[&str]) -> Option<&'a str> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if takes_value.contains(arg) {
            iter.next();
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return Some(arg);
    }
    None
}

const NODE_GENERIC_SCRIPTS: &[&str] = &[
    "index.js",
    "index.mjs",
    "index.cjs",
    "index.ts",
    "main.js",
    "main.mjs",
    "main.ts",
    "app.js",
    "app.mjs",
    "app.ts",
    "server.js",
    "server.mjs",
    "server.ts",
    "start.js",
    "www",
];

const PYTHON_GENERIC_SCRIPTS: &[&str] = &[
    "manage.py",
    "main.py",
    "app.py",
    "run.py",
    "server.py",
    "wsgi.py",
    "asgi.py",
    "__main__.py",
];

/// A script's file name, prefixed with its directory when the file name alone
/// is one every project uses (`index.js`, `manage.py`), so `shop/manage.py`
/// and `crm/manage.py` do not both read as `manage.py`.
fn script_name(path: &str, generic: &[&str]) -> String {
    let name = basename(path);
    if !generic.contains(&name) {
        return name.to_owned();
    }
    let parent = path
        .trim_end_matches(name)
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    if parent.is_empty() || parent == "." {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

fn basename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::{
        classify, comm_of, display_name, parse_container_id, parse_unit, program_of,
        same_container_id,
    };
    use console_proto::ProcessFamily;

    fn name(command: &str, unit: Option<&str>) -> Option<String> {
        let (info, _, _) = classify(command, None);
        display_name(command, &info, unit)
    }

    fn program(command: &str) -> Option<String> {
        let (info, _, _) = classify(command, None);
        program_of(command, &info)
    }

    #[test]
    fn program_is_the_artifact_or_else_the_executable() {
        // The name may be the unit; the program is still the jar.
        assert_eq!(
            program("java -Xmx512m -jar /opt/app/billing-1.2.jar"),
            Some("billing-1.2.jar".to_owned())
        );
        assert_eq!(
            program("node /srv/api/index.js"),
            Some("api/index.js".to_owned())
        );
        assert_eq!(
            program("python3 -m uvicorn main:app"),
            Some("uvicorn main:app".to_owned())
        );
        // A daemon's title role is a name, not a program: the program is nginx.
        assert_eq!(
            program("nginx: master process /usr/sbin/nginx -c /etc/nginx/nginx.conf"),
            Some("nginx".to_owned())
        );
        assert_eq!(
            program("postgres: 14/main: checkpointer"),
            Some("postgres".to_owned())
        );
        assert_eq!(
            program("/usr/bin/redis-server *:6379"),
            Some("redis-server".to_owned())
        );
        assert_eq!(
            program("./huizhi-open-router -conf ./configs"),
            Some("huizhi-open-router".to_owned())
        );
        assert_eq!(program("-"), None);
    }

    #[test]
    fn unit_names_the_process_unless_it_only_repeats_the_kind() {
        assert_eq!(
            name("java -jar /opt/app/app.jar", Some("billing.service")),
            Some("billing".to_owned())
        );
        // "nginx" adds nothing to "Nginx"; the worker role does.
        assert_eq!(
            name("nginx: worker process", Some("nginx.service")),
            Some("worker".to_owned())
        );
        assert_eq!(
            name("/usr/bin/redis-server *:6379", Some("redis-server.service")),
            None
        );
        assert_eq!(
            name(
                "dockerd --host=unix:///var/run/docker.sock",
                Some("docker.service")
            ),
            None
        );
    }

    #[test]
    fn process_titles_yield_the_role() {
        assert_eq!(
            name(
                "nginx: master process /usr/sbin/nginx -c /etc/nginx/nginx.conf",
                None
            ),
            Some("master".to_owned())
        );
        assert_eq!(
            name("nginx: cache manager process", None),
            Some("cache manager".to_owned())
        );
        assert_eq!(
            name("postgres: 14/main: checkpointer", None),
            Some("14/main: checkpointer".to_owned())
        );
        assert_eq!(name("php-fpm: pool www", None), Some("pool www".to_owned()));
        assert_eq!(
            name("sshd: root@pts/0", None),
            Some("root@pts/0".to_owned())
        );
        // The listener only echoes its own command line back.
        assert_eq!(
            name(
                "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups",
                None
            ),
            None
        );
    }

    #[test]
    fn java_is_named_by_jar_instance_or_main_class() {
        assert_eq!(
            name(
                "java -Xmx512m -jar /opt/app/billing-1.2.jar --spring.profiles.active=prod",
                None
            ),
            Some("billing-1.2.jar".to_owned())
        );
        assert_eq!(
            name(
                "java -Dcatalina.base=/opt/tomcat-shop -cp /opt/tomcat/bin/bootstrap.jar org.apache.catalina.startup.Bootstrap start",
                None
            ),
            Some("tomcat-shop".to_owned())
        );
        assert_eq!(
            name(
                "java -cp /opt/app/lib/* --add-opens java.base/java.lang=ALL-UNNAMED com.example.Main",
                None
            ),
            Some("com.example.Main".to_owned())
        );
    }

    #[test]
    fn scripts_are_named_by_file_with_a_directory_when_generic() {
        assert_eq!(
            name("node /app/dist/worker.js", None),
            Some("worker.js".to_owned())
        );
        assert_eq!(
            name(
                "node --max-old-space-size=4096 -r dotenv/config /srv/api/index.js",
                None
            ),
            Some("api/index.js".to_owned())
        );
        assert_eq!(name("node -e console.log(1)", None), None);
        assert_eq!(
            name("python3 /srv/shop/manage.py runserver", None),
            Some("shop/manage.py".to_owned())
        );
        assert_eq!(
            name("python3 -m http.server 8000", None),
            Some("http.server".to_owned())
        );
        assert_eq!(
            name("/usr/bin/python3 -m uvicorn main:app --host 0.0.0.0", None),
            Some("uvicorn main:app".to_owned())
        );
        assert_eq!(
            name("gunicorn -w 4 -b 0.0.0.0:8000 shop.wsgi:application", None),
            Some("shop.wsgi:application".to_owned())
        );
        assert_eq!(
            name("celery -A shop worker -l info", None),
            Some("shop".to_owned())
        );
        // The Elasticsearch kind is "es"; it still gets the Java naming.
        assert_eq!(
            name(
                "java -Xms1g -jar /opt/es/search-node.jar org.elasticsearch.bootstrap.Elasticsearch",
                None
            ),
            Some("search-node.jar".to_owned())
        );
        assert_eq!(
            name("dotnet /app/Api.dll", None),
            Some("Api.dll".to_owned())
        );
        assert_eq!(
            name("php /var/www/artisan queue:work", None),
            Some("artisan".to_owned())
        );
    }

    #[test]
    fn unknown_programs_are_named_after_their_executable() {
        assert_eq!(
            name("./huizhi-open-router -conf ./configs", None),
            Some("huizhi-open-router".to_owned())
        );
        assert_eq!(
            name("/usr/local/bin/myapp --port 80", None),
            Some("myapp".to_owned())
        );
        assert_eq!(name("myapp: worker 3", None), Some("worker 3".to_owned()));
    }

    #[test]
    fn well_known_daemons_without_a_more_specific_name_get_none() {
        assert_eq!(
            name("/usr/sbin/mysqld --datadir=/var/lib/mysql", None),
            None
        );
        assert_eq!(
            name("/usr/bin/containerd-shim-runc-v2 -namespace moby", None),
            None
        );
        assert_eq!(name("/lib/systemd/systemd --system", None), None);
    }

    #[test]
    fn runtime_helpers_reveal_their_container_from_arguments() {
        let (info, id, _) = classify(
            "/usr/bin/containerd-shim-runc-v2 -namespace moby -id 0123456789abcdef0123456789abcdef -address /run/containerd/containerd.sock",
            Some("0::/system.slice/containerd.service"),
        );
        assert_eq!(info.kind, "docker");
        assert_eq!(id.as_deref(), Some("0123456789ab"));
        let (_, id, _) = classify("/usr/bin/conmon --cid abcdef0123456789abcdef -n web", None);
        assert_eq!(id.as_deref(), Some("abcdef012345"));
        // Nothing to go on: no id, no cgroup.
        let (_, id, _) = classify("/usr/bin/docker-proxy -proto tcp -host-port 8080", None);
        assert_eq!(id, None);
    }

    #[test]
    fn unit_is_the_deepest_service_segment() {
        assert_eq!(
            parse_unit(Some("0::/system.slice/nginx.service")),
            Some("nginx.service".to_owned())
        );
        // cgroup v1 lines joined with spaces, as the inspect script emits them.
        assert_eq!(
            parse_unit(Some(
                "12:pids:/system.slice/app.service 1:name=systemd:/system.slice/app.service"
            )),
            Some("app.service".to_owned())
        );
        assert_eq!(
            parse_unit(Some(
                "0::/system.slice/system-getty.slice/getty@tty1.service"
            )),
            Some("getty@tty1.service".to_owned())
        );
    }

    #[test]
    fn user_manager_is_never_the_unit() {
        // A user service: the app unit wins over the per-user manager above it.
        assert_eq!(
            parse_unit(Some(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/syncthing.service"
            )),
            Some("syncthing.service".to_owned())
        );
        // The manager itself, or a scope under it, has no restartable unit.
        assert_eq!(
            parse_unit(Some(
                "0::/user.slice/user-1000.slice/user@1000.service/init.scope"
            )),
            None
        );
        assert_eq!(
            parse_unit(Some("0::/user.slice/user-1000.slice/session-3.scope")),
            None
        );
        assert_eq!(parse_unit(Some("0::/.service")), None);
        assert_eq!(parse_unit(None), None);
    }

    fn kind(command: &str, cgroup: Option<&str>) -> &'static str {
        classify(command, cgroup).0.kind
    }

    #[test]
    fn comm_uses_basename() {
        assert_eq!(comm_of("/usr/bin/redis-server *"), "redis-server");
        assert_eq!(comm_of("java -jar app.jar"), "java");
    }

    #[test]
    fn specific_java_apps_beat_generic_java() {
        assert_eq!(
            kind(
                "java -cp /opt/tomcat org.apache.catalina.startup.Bootstrap",
                None
            ),
            "tomcat"
        );
        assert_eq!(
            kind(
                "java -jar app.jar org.springframework.boot.loader.JarLauncher",
                None
            ),
            "spring"
        );
        assert_eq!(kind("java -jar /opt/app/app.jar", None), "java");
        assert_eq!(
            kind("java -jar /usr/share/java/jenkins.war", None),
            "jenkins"
        );
    }

    #[test]
    fn path_substrings_do_not_steal_kind() {
        assert_eq!(
            kind("java -jar /home/jenkins/workspace/app.jar", None),
            "java"
        );
        assert_eq!(kind("java -jar /opt/tomcat/webapps/app.jar", None), "java");
        assert_eq!(
            kind("java -jar /usr/share/elasticsearch/lib/other.jar", None),
            "java"
        );
        assert_eq!(kind("nginx -c /etc/nginx/elixir.conf", None), "nginx");
    }

    #[test]
    fn classifies_runtimes_web_and_data() {
        assert_eq!(kind("nginx: master process /usr/sbin/nginx", None), "nginx");
        assert_eq!(
            kind("/usr/sbin/mysqld --datadir=/var/lib/mysql", None),
            "mysql"
        );
        assert_eq!(kind("postgres: writer process", None), "postgres");
        assert_eq!(kind("/usr/bin/redis-server 127.0.0.1:6379", None), "redis");
        assert_eq!(kind("node /app/server.js", None), "node");
        assert_eq!(kind("python3 -m http.server", None), "python");
        assert_eq!(kind("/usr/bin/python3.11 -m http.server", None), "python");
        assert_eq!(kind("php-fpm: master process", None), "php");
        assert_eq!(kind("elixir --sname app -S mix phx.server", None), "elixir");
        assert_eq!(kind("mix phx.server", None), "elixir");
        assert_eq!(
            kind("dockerd --host=unix:///var/run/docker.sock", None),
            "dockerd"
        );
        assert_eq!(kind("/usr/sbin/sshd -D", None), "sshd");
        assert_eq!(
            kind("./huizhi-open-router -conf ./configs", None),
            "process"
        );
    }

    #[test]
    fn docker_cgroup_marks_container_and_id() {
        let cg = Some("0::/system.slice/docker-0123456789abcdef0123456789abcdef.scope");
        let (info, id, _) = classify("nginx: worker process", cg);
        assert_eq!(info.kind, "nginx");
        assert_eq!(id.as_deref(), Some("0123456789ab"));
        let (info, id, _) = classify("/pause", cg);
        assert_eq!(info.family, ProcessFamily::Container);
        assert_eq!(id.as_deref(), Some("0123456789ab"));
        assert_eq!(
            parse_container_id(Some("1:name=systemd:/docker/abcdef0123456789")),
            Some("abcdef012345".to_owned())
        );
        assert_eq!(
            parse_container_id(Some("11:memory:/docker/abcdef0123456789")),
            Some("abcdef012345".to_owned())
        );
        assert!(same_container_id("eb802232440d", "eb802232440def0123"));
        assert!(!same_container_id("eb802232440d", "aaaaaaaaaaaa"));
    }

    #[test]
    fn container_cgroup_does_not_override_app_kind() {
        let cg = Some("11:memory:/system.slice/libpod/abcdef0123456789aaaa");
        let (info, id, _) = classify("nginx: worker process", cg);
        assert_eq!(info.kind, "nginx");
        assert_eq!(id.as_deref(), Some("abcdef012345"));
        let cri = Some("0::/crio/0123456789abcdef0123");
        assert_eq!(kind("mysqld --datadir=/var/lib/mysql", cri), "mysql");
    }

    #[test]
    fn dash_suffix_is_version_only_when_numeric() {
        assert_eq!(kind("/usr/bin/containerd-shim-runc-v2", None), "docker");
        assert_eq!(kind("/usr/bin/node-exporter", None), "process");
        assert_eq!(kind("/usr/bin/consul-template", None), "process");
        assert_eq!(kind("/usr/bin/nginx-exporter", None), "process");
        assert_eq!(kind("/usr/bin/mysqld-exporter", None), "process");
        assert_eq!(kind("php-fpm: master process", None), "php");
        assert_eq!(kind("java-11-openjdk -jar app.jar", None), "java");
    }

    #[test]
    fn rabbit_beats_generic_erlang() {
        assert_eq!(
            kind("beam.smp -W w -K true -A 64 -- -root rabbit", None),
            "rabbitmq"
        );
        assert_eq!(kind("beam.smp -- -root erlang", None), "erlang");
        assert_eq!(kind("beam.smp -- -root elixir", None), "elixir");
    }
}

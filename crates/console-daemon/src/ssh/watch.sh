#!/bin/sh
# Deployed by Project Console. Polls every watched target and posts one
# DingTalk message per up -> down transition. Runs from cron or a
# systemd --user timer, so it must stay POSIX sh and never read stdin.
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH
WATCH_DIR="${PC_WATCH_DIR:-$HOME/.project-console/watch}"

if [ ! -d "$WATCH_DIR" ]; then
  exit 0
fi

uid=$(id -u 2>/dev/null || echo 0)
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$uid}"

# Optional shared settings (proxy only); each watch carries its own webhook.
if [ -f "$WATCH_DIR/common.env" ]; then
  # shellcheck disable=SC1091
  . "$WATCH_DIR/common.env"
  if [ -n "${HTTPS_PROXY:-}" ]; then
    export https_proxy="$HTTPS_PROXY"
    export HTTPS_PROXY
  fi
fi

# Every field a watch config may define. Reset before sourcing each one so a
# value never leaks from the previous config in the loop.
reset_conf() {
  KIND=
  TARGET=
  SCOPE=
  LABEL=
  HOST_NAME=
  HOST_ADDR=
  WEBHOOK=
  SECRET=
  CHANNEL=
}

load_conf() {
  reset_conf
  # shellcheck disable=SC1090
  . "$1" || return 1
  [ -n "$KIND" ] && [ -n "$TARGET" ] && [ -n "$WEBHOOK" ]
}

# Escapes one field for a JSON string; line breaks inside a field become spaces.
json_escape() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | tr '\n\r\t' '   '
}

urlencode() {
  printf '%s' "$1" | sed 's/+/%2B/g; s/\//%2F/g; s/=/%3D/g'
}

dingtalk_url() {
  url="$WEBHOOK"
  if [ -z "${SECRET:-}" ]; then
    printf '%s' "$url"
    return
  fi
  ts=$(date +%s%3N 2>/dev/null)
  case "$ts" in
    ""|*[!0-9]*) ts=$(date +%s)000 ;;
  esac
  string_to_sign="${ts}
${SECRET}"
  if command -v openssl >/dev/null 2>&1; then
    sign=$(printf '%s' "$string_to_sign" | openssl dgst -sha256 -hmac "$SECRET" -binary 2>/dev/null | openssl base64 -A 2>/dev/null)
  elif command -v python3 >/dev/null 2>&1; then
    sign=$(SECRET="$SECRET" TS="$ts" python3 -c 'import os,hmac,hashlib,base64; s=os.environ["SECRET"]; t=os.environ["TS"]; print(base64.b64encode(hmac.new(s.encode(), (t+"\n"+s).encode(), hashlib.sha256).digest()).decode())')
  else
    return 1
  fi
  [ -n "$sign" ] || return 1
  sep='?'
  case "$url" in
    *'?'*) sep='&' ;;
  esac
  printf '%s' "${url}${sep}timestamp=${ts}&sign=$(urlencode "$sign")"
}

# $1 title (raw), $2 markdown body already JSON-escaped (may contain \n sequences).
# DingTalk answers 200 even when it rejects the message, so the body is checked.
send_dingtalk() {
  title_json=$(json_escape "$1")
  text_json="$2"
  url=$(dingtalk_url) || return 1
  body=$(printf '{"msgtype":"markdown","markdown":{"title":"%s","text":"%s"}}' "$title_json" "$text_json")
  if command -v curl >/dev/null 2>&1; then
    resp=$(curl -sS -m 15 -H 'Content-Type: application/json' -d "$body" "$url" 2>/dev/null) || return 1
  elif command -v wget >/dev/null 2>&1; then
    resp=$(wget -q -T 15 -O - --header='Content-Type: application/json' --post-data="$body" "$url" 2>/dev/null) || return 1
  else
    return 1
  fi
  case "$resp" in
    *'"errcode":0,'*|*'"errcode":0}'*|*'"errcode": 0'*) return 0 ;;
  esac
  return 1
}

probe_state() {
  kind="$1"
  target="$2"
  scope="$3"
  case "$kind" in
    systemd)
      if [ "$scope" = "user" ]; then
        state=$(systemctl --user show "$target" --value -p ActiveState 2>/dev/null) || {
          echo inconclusive
          return
        }
      else
        state=$(systemctl show "$target" --value -p ActiveState 2>/dev/null) || {
          echo inconclusive
          return
        }
      fi
      if [ -z "$state" ]; then
        echo inconclusive
        return
      fi
      case "$state" in
        active|activating|reloading|deactivating) echo up ;;
        inactive|failed) echo down ;;
        *) echo inconclusive ;;
      esac
      ;;
    container)
      running=""
      err=""
      for rt in docker podman; do
        command -v "$rt" >/dev/null 2>&1 || continue
        if out=$("$rt" inspect --type container -f '{{.State.Running}}' "$target" 2>&1); then
          running="$out"
          break
        fi
        err="$err $out"
      done
      case "$running" in
        true) echo up; return ;;
        false) echo down; return ;;
      esac
      if [ -z "$err" ]; then
        echo inconclusive
        return
      fi
      case "$err" in
        *[Nn]o\ such*|*[Nn]ot\ found*|*no\ container*) echo down ;;
        *) echo inconclusive ;;
      esac
      ;;
    exe)
      exe=$(printf '%s' "$target" | awk 'BEGIN{RS="\n"; ORS=""} NR==1{print; exit}')
      disc=$(printf '%s' "$target" | awk 'BEGIN{RS="\n"} NR==2{print; exit}')
      if [ -z "$exe" ]; then
        echo inconclusive
        return
      fi
      found=0
      for link in /proc/[0-9]*/exe; do
        [ -e "$link" ] || continue
        resolved=$(readlink -f "$link" 2>/dev/null || readlink "$link" 2>/dev/null) || continue
        resolved=${resolved%% ' (deleted)'}
        if [ "$resolved" != "$exe" ]; then
          continue
        fi
        pid=${link#/proc/}
        pid=${pid%/exe}
        if [ -n "$disc" ]; then
          cwd=$(readlink -f "/proc/$pid/cwd" 2>/dev/null || true)
          cmd=$(tr '\0' ' ' < "/proc/$pid/cmdline" 2>/dev/null || true)
          case "$cwd $cmd" in
            *"$disc"*) found=1; break ;;
          esac
        else
          found=1
          break
        fi
      done
      if [ "$found" = 1 ]; then
        echo up
      else
        echo down
      fi
      ;;
    *)
      echo inconclusive
      ;;
  esac
}

# Deploy-time self check: probe one config file and print its state.
if [ -n "${PC_WATCH_PROBE:-}" ]; then
  reset_conf
  # shellcheck disable=SC1090
  if ! . "$PC_WATCH_PROBE" 2>/dev/null; then
    echo inconclusive
    exit 0
  fi
  probe_state "$KIND" "$TARGET" "${SCOPE:-}"
  exit 0
fi

# Deploy-time connectivity test against a config that is not installed yet.
if [ -n "${PC_WATCH_TEST:-}" ]; then
  load_conf "$PC_WATCH_TEST" || exit 1
  send_dingtalk "Project Console 测试" '### Project Console 测试\n\n看守已安装，本条为连通性测试。'
  exit $?
fi

if command -v flock >/dev/null 2>&1; then
  exec 9>"$WATCH_DIR/.lockfile"
  flock -n 9 || exit 0
else
  # A crashed run leaves the directory behind; treat a very old one as stale.
  if [ -d "$WATCH_DIR/.lock" ] && [ -n "$(find "$WATCH_DIR/.lock" -maxdepth 0 -mmin +10 2>/dev/null)" ]; then
    rmdir "$WATCH_DIR/.lock" 2>/dev/null || true
  fi
  mkdir "$WATCH_DIR/.lock" 2>/dev/null || exit 0
  trap 'rmdir "$WATCH_DIR/.lock"' EXIT INT TERM
fi

uptime_s=$(cut -d. -f1 /proc/uptime 2>/dev/null || echo 9999)
grace=0
if [ -n "$uptime_s" ] && [ "$uptime_s" -lt 180 ] 2>/dev/null; then
  grace=1
fi

now=$(date +%s 2>/dev/null || echo 0)

for conf in "$WATCH_DIR"/*.conf; do
  [ -f "$conf" ] || continue
  load_conf "$conf" || continue
  current=$(probe_state "$KIND" "$TARGET" "${SCOPE:-}")
  state_file="${conf%.conf}.state"
  last=unknown
  last_sent=0
  if [ -f "$state_file" ]; then
    last=$(awk 'NR==1{print; exit}' "$state_file")
    last_sent=$(awk 'NR==2{print; exit}' "$state_file")
    [ -n "$last_sent" ] || last_sent=0
  fi
  if [ "$current" = "inconclusive" ]; then
    continue
  fi
  if [ "$current" = "up" ]; then
    printf 'up\n%s\n' "$last_sent" > "$state_file"
    continue
  fi
  if [ "$grace" = 1 ]; then
    continue
  fi
  if [ "$last" != "up" ]; then
    printf 'down\n%s\n' "$last_sent" > "$state_file"
    continue
  fi
  if [ "$now" -gt 0 ] && [ "$last_sent" -gt 0 ] 2>/dev/null; then
    delta=$((now - last_sent))
    if [ "$delta" -lt 600 ]; then
      continue
    fi
  fi
  when=$(date -Iseconds 2>/dev/null || date)
  text=$(printf '### Project Console 进程告警\\n\\n- 主机: %s (%s)\\n- 目标: %s\\n- 原因: 已停止或异常\\n- 时间: %s' \
    "$(json_escape "${HOST_NAME:-?}")" "$(json_escape "${HOST_ADDR:-?}")" \
    "$(json_escape "${LABEL:-$TARGET}")" "$(json_escape "$when")")
  if send_dingtalk "Project Console 进程告警" "$text"; then
    printf 'down\n%s\n' "$now" > "$state_file"
  fi
done

#!/bin/sh
# Gauge OS ゲスト用: greetd ログインセッション セットアップ §18
#
# 使い方（ゲストの中で実行。SSH越しでも可）:
#   scp guest-greetd-setup.sh tooru@<ゲストIP>:~/
#   ssh tooru@<ゲストIP> 'sh ~/guest-greetd-setup.sh'
#   確認だけ（何も変えない）: sh ~/guest-greetd-setup.sh --check
#
# やること（sudo が必要。パスワードを聞かれることがある）:
#   1. apt: greetd を入れ、tuigreet があれば一緒に入れる
#      （Ubuntu 24.04 には tuigreet パッケージが無い可能性が高い。
#        その場合は greetd 同梱の agreety を greeter にする）
#   2. ~/gauge-comp があれば /usr/local/bin/gauge-comp へ install
#      （どちらも無ければ、何も有効化せず中止する）
#   3. /usr/share/wayland-sessions/gauge.desktop を配置
#      （Exec=/usr/local/bin/gauge-comp、DesktopNames=Gauge）
#   4. /etc/greetd/config.toml を生成
#      （vt=1、default_session は tuigreet か agreety。
#        greeter ユーザーは実在するもの（_greetd 等）を自動検出）
#   5. systemctl enable greetd ＋ 既定ターゲットを graphical.target に
#      （Ubuntu Server は multi-user.target 既定で、そのままだと
#        greetd が起動しないため）
#
# 安全性:
#   - 即時 start / restart はしない。有効になるのは次回再起動から。
#   - 既存ファイルは上書き前に <file>.bak-gauge へ退避する
#     （退避済みなら残す）。何度実行しても壊れない（冪等）。
#   - 戻し方: sudo systemctl disable greetd
#             sudo systemctl set-default multi-user.target
#             （その後再起動すれば従来のTTYログインに戻る）
#   - 再起動後にログイン画面が出ない／固まったら Ctrl+Alt+F2 で
#     別VTへ逃げ、TTYログインして上の disable を実行する
#     （virt-manager では「キーの送信」から送るとゲストに届く）。
set -eu

MODE=setup
case "${1:-}" in
    --check) MODE=check ;;
    --help|-h)
        sed -n '2,40p' "$0"
        exit 0
        ;;
    "") ;;
    *)
        echo "使い方: sh $0 [--check]" >&2
        exit 2
        ;;
esac

SRC_BIN="$HOME/gauge-comp"
DST_BIN=/usr/local/bin/gauge-comp
DESKTOP=/usr/share/wayland-sessions/gauge.desktop
CONFIG=/etc/greetd/config.toml

diagnostics() {
    echo
    echo "=== 診断ここから（この下をそのまま貼り返してください） ==="
    echo "host: $(hostname) / user: $(id -un) / $(uname -srm)"
    if [ -r /etc/os-release ]; then
        # shellcheck disable=SC1091
        . /etc/os-release
        echo "os: ${PRETTY_NAME:-unknown}"
    fi
    for cmd in greetd tuigreet agreety; do
        printf '%s: ' "$cmd"
        command -v "$cmd" || echo "NOT FOUND"
    done
    if command -v dpkg-query >/dev/null 2>&1; then
        dpkg-query -W -f='${Package} ${Version}\n' greetd tuigreet 2>&1 || true
    fi
    for u in _greetd greeter _greeter; do
        if id "$u" >/dev/null 2>&1; then
            echo "greeter user: $u ($(id "$u"))"
        fi
    done
    ls -l "$SRC_BIN" "$DST_BIN" "$DESKTOP" "$CONFIG" 2>&1 || true
    echo "--- $DESKTOP ---"
    cat "$DESKTOP" 2>&1 || true
    echo "--- $CONFIG ---"
    cat "$CONFIG" 2>&1 || true
    echo "--- systemd ---"
    printf 'default target: '
    systemctl get-default 2>&1 || true
    printf 'greetd is-enabled: '
    systemctl is-enabled greetd 2>&1 || true
    printf 'greetd is-active: '
    systemctl is-active greetd 2>&1 || true
    echo "=== 診断ここまで ==="
}

if [ "$MODE" = check ]; then
    echo "=== Gauge OS greetd setup (--check: 何も変更しません) ==="
    diagnostics
    echo
    echo "セットアップするなら: sh $0"
    exit 0
fi

echo "=== Gauge OS greetd setup ==="
echo "host: $(hostname) / user: $(id -un) / $(uname -srm)"
echo "これから: greetd(+tuigreet)導入 / gauge-comp配置 /"
echo "  セッションファイルとconfig生成 / greetd有効化（次回再起動から）"
echo "即時起動はしません。戻し方は最後に表示します。"
df -h / | tail -n 1

# ---------- 0. gauge-comp の有無（無ければ何も変えず中止） ----------
if [ -x "$SRC_BIN" ]; then
    echo "gauge-comp: $SRC_BIN を $DST_BIN へ install します"
elif [ -x "$DST_BIN" ]; then
    echo "警告: $SRC_BIN がありません。既存の $DST_BIN をそのまま使います"
    ls -l "$DST_BIN"
else
    echo "中止: $SRC_BIN も $DST_BIN もありません。" >&2
    echo "先にアーティファクトを ~/gauge-comp へコピーしてください" >&2
    echo "（greetd は有効化していません。再起動しても従来通りです）" >&2
    exit 1
fi

if ! command -v sudo >/dev/null 2>&1; then
    echo "中止: sudo がありません。このスクリプトは sudo 前提です" >&2
    exit 1
fi
if ! command -v apt-get >/dev/null 2>&1; then
    echo "中止: apt-get がありません（Ubuntu/Debian 前提）" >&2
    exit 1
fi
if ! command -v systemctl >/dev/null 2>&1; then
    echo "中止: systemctl がありません" >&2
    exit 1
fi

# ---------- 1. packages ----------
echo "--- apt install ---"
sudo apt-get update -qq

has_candidate() {
    # apt-cache policy の Candidate が (none) でなければ有り
    cand="$(apt-cache policy "$1" 2>/dev/null | sed -n 's/^[[:space:]]*Candidate:[[:space:]]*//p')"
    [ -n "$cand" ] && [ "$cand" != "(none)" ]
}

if ! has_candidate greetd; then
    echo "中止: greetd パッケージがこの apt リポジトリにありません。" >&2
    echo "universe リポジトリが有効か確認してください" >&2
    echo "（何も有効化していません。再起動しても従来通りです）" >&2
    exit 1
fi

if has_candidate tuigreet; then
    echo "tuigreet パッケージあり: greetd と一緒に入れます"
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y \
        --no-install-recommends greetd tuigreet
else
    echo "tuigreet パッケージなし（Ubuntu 24.04 では想定内）:"
    echo "greetd だけ入れ、同梱の agreety を greeter にします"
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y \
        --no-install-recommends greetd
fi

# greeter の実体と実行ユーザーを確定する。どちらも無ければ
# config を書く前に止める（ログイン不能な状態を作らない）。
GREETER_CMD=""
if command -v tuigreet >/dev/null 2>&1; then
    GREETER_CMD="$(command -v tuigreet) --time --remember --remember-session --asterisks --sessions /usr/share/wayland-sessions --cmd $DST_BIN"
elif command -v agreety >/dev/null 2>&1; then
    GREETER_CMD="$(command -v agreety) --cmd $DST_BIN"
else
    echo "中止: tuigreet も agreety も見つかりません。" >&2
    echo "greetd は入れましたが有効化していません" >&2
    echo "（再起動しても従来通りです）" >&2
    exit 1
fi
echo "greeter: $GREETER_CMD"

GREETER_USER=""
for u in _greetd greeter _greeter; do
    if id "$u" >/dev/null 2>&1; then
        GREETER_USER="$u"
        break
    fi
done
if [ -z "$GREETER_USER" ]; then
    echo "中止: greeter 用ユーザー（_greetd / greeter）がいません。" >&2
    echo "greetd パッケージがユーザーを作らなかった可能性があります。" >&2
    echo "有効化はしていません（再起動しても従来通りです）" >&2
    exit 1
fi
echo "greeter user: $GREETER_USER"

# tuigreet の --remember はキャッシュに書く。無ければ用意する。
if command -v tuigreet >/dev/null 2>&1; then
    sudo install -d -o "$GREETER_USER" -g "$(id -gn "$GREETER_USER")" \
        -m 0755 /var/cache/tuigreet
fi

# ---------- 2. gauge-comp ----------
if [ -x "$SRC_BIN" ]; then
    sudo install -m 0755 "$SRC_BIN" "$DST_BIN"
    echo "installed: $DST_BIN"
    ls -l "$DST_BIN"
fi

# ---------- 3/4. config files ----------
write_root_config() {
    # write_root_config <path> ; stdin = content
    path="$1"
    tmp="$(mktemp)"
    cat > "$tmp"
    if [ -f "$path" ] && cmp -s "$tmp" "$path"; then
        echo "unchanged: $path"
        rm -f "$tmp"
        return
    fi
    sudo install -d -m 0755 "$(dirname "$path")"
    if [ -f "$path" ] && [ ! -f "$path.bak-gauge" ]; then
        sudo cp -a "$path" "$path.bak-gauge"
        echo "backup: $path.bak-gauge"
    fi
    sudo install -m 0644 "$tmp" "$path"
    rm -f "$tmp"
    echo "wrote: $path"
}

write_root_config "$DESKTOP" <<EOF
[Desktop Entry]
Name=Gauge OS
Comment=Railway-themed Wayland desktop environment
Exec=$DST_BIN
TryExec=$DST_BIN
Type=Application
DesktopNames=Gauge
EOF

write_root_config "$CONFIG" <<EOF
# Gauge OS: guest-greetd-setup.sh が生成（§18）
# 元の設定は config.toml.bak-gauge（あれば）
[terminal]
vt = 1

[default_session]
command = "$GREETER_CMD"
user = "$GREETER_USER"
EOF

# ---------- 5. enable（start はしない） ----------
echo "--- systemctl enable ---"
PREV_DEFAULT="$(systemctl get-default 2>/dev/null || echo unknown)"
echo "現在の既定ターゲット: $PREV_DEFAULT"
sudo systemctl enable greetd
# VT1 の getty と tuigreet が同じ画面を取り合うと文字が重なるため止める
sudo systemctl mask getty@tty1.service
if [ "$PREV_DEFAULT" != "graphical.target" ]; then
    # greetd.service は graphical.target で起動する想定。
    # Ubuntu Server 既定の multi-user.target のままだと
    # enable しても再起動時に上がってこない。
    sudo systemctl set-default graphical.target
    echo "既定ターゲットを graphical.target に変更しました"
    echo "（戻すとき: sudo systemctl set-default $PREV_DEFAULT）"
fi

# ---------- 6. diagnostics ----------
diagnostics
echo
echo "次回再起動で起きること:"
echo "  VT1 にログイン画面（tuigreet なら F3 でセッション選択、"
echo "  agreety なら agetty 風の文字画面）が出ます。"
echo "  ユーザー名とパスワードを入れると Gauge OS が起動します。"
echo "  gauge-comp を Super+Shift+Q で終了するとログイン画面に戻ります。"
echo
echo "逃げ道（ログイン画面が出ない／固まったとき）:"
echo "  Ctrl+Alt+F2 で別VTへ → TTYログイン →"
echo "    sudo systemctl disable greetd"
echo "    sudo systemctl unmask getty@tty1.service"
echo "    sudo systemctl set-default multi-user.target"
echo "  して再起動すれば従来のTTYログインに戻ります。"
echo "  ログ確認: journalctl -b -u greetd"
echo
echo "準備ができたら再起動してください: sudo reboot"
echo "（このスクリプトは greetd を即時起動していません）"

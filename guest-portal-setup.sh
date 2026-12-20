#!/bin/sh
# Gauge OS ゲスト用: 画面共有（xdg-desktop-portal）セットアップ §17
#
# 使い方（ゲストの中で実行。SSH越しでも可）:
#   scp guest-portal-setup.sh tooru@<ゲストIP>:~/
#   ssh tooru@<ゲストIP> 'sh ~/guest-portal-setup.sh'
#
# やること:
#   1. apt: xdg-desktop-portal / xdg-desktop-portal-wlr /
#      pipewire / wireplumber / pipewire-pulse を入れる
#   2. ~/.config/xdg-desktop-portal/gauge-portals.conf と
#      portals.conf（ScreenCast/Screenshot -> wlr）
#   3. ~/.config/xdg-desktop-portal-wlr/config
#      （chooser_type=none。単一出力なので選択不要）
#   4. PipeWire/WirePlumber のユーザーサービスを enable
#   5. 診断ブロックを表示（そのまま貼り返せる形）
#
# 何度実行しても壊れない（冪等）。既存の設定ファイルは
# 上書き前に <file>.bak-gauge へ退避する（退避済みなら残す）。
# gauge-comp 自体の再起動が最後に必要（環境変数の export と
# linux-dmabuf グローバルは起動時に行うため）。
set -eu

echo "=== Gauge OS portal setup ==="
echo "host: $(hostname) / user: $(id -un) / $(uname -srm)"
df -h / | tail -n 1

# ---------- 1. packages ----------
if command -v apt-get >/dev/null 2>&1; then
    echo "--- apt install ---"
    sudo apt-get update -qq
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        xdg-desktop-portal xdg-desktop-portal-wlr \
        pipewire wireplumber pipewire-pulse
else
    echo "apt-get がありません。手動で xdg-desktop-portal / xdg-desktop-portal-wlr / pipewire / wireplumber を入れてください"
fi

# ---------- 2/3. config files ----------
write_config() {
    # write_config <path> ; stdin = content
    path="$1"
    mkdir -p "$(dirname "$path")"
    tmp="$(mktemp)"
    cat > "$tmp"
    if [ -f "$path" ] && cmp -s "$tmp" "$path"; then
        echo "unchanged: $path"
        rm -f "$tmp"
        return
    fi
    if [ -f "$path" ] && [ ! -f "$path.bak-gauge" ]; then
        cp -a "$path" "$path.bak-gauge"
        echo "backup: $path.bak-gauge"
    fi
    mv "$tmp" "$path"
    echo "wrote: $path"
}

# XDG_CURRENT_DESKTOP=Gauge のとき gauge-portals.conf が読まれる。
# portals.conf は環境変数が届かなかった場合の保険（wlr は sway
# でも正しいバックエンドなので共存しても問題ない）。
for name in gauge-portals.conf portals.conf; do
    write_config "$HOME/.config/xdg-desktop-portal/$name" <<'EOF'
[preferred]
default=gtk
org.freedesktop.impl.portal.Screenshot=wlr
org.freedesktop.impl.portal.ScreenCast=wlr
EOF
done

write_config "$HOME/.config/xdg-desktop-portal-wlr/config" <<'EOF'
[screencast]
max_fps=30
chooser_type=none
EOF

# ---------- 4. user services ----------
echo "--- systemd --user ---"
if command -v systemctl >/dev/null 2>&1; then
    # socket activation が基本。enable だけして、起動は
    # 次のログイン／gauge-comp 起動時の graphical-session に任せる。
    systemctl --user enable pipewire.socket pipewire-pulse.socket wireplumber.service \
        2>&1 || echo "enable に失敗（ユーザーセッション外？）。ログイン後に再実行してください"
    # 古い設定で動いている portal があれば読み直させる。
    systemctl --user restart xdg-desktop-portal.service xdg-desktop-portal-wlr.service \
        2>/dev/null || echo "portal サービスは未起動（D-Bus activation で必要時に起動します）"
else
    echo "systemctl がありません"
fi

# ---------- 5. diagnostics ----------
echo
echo "=== 診断ここから（この下をそのまま貼り返してください） ==="
for cmd in xdg-desktop-portal xdg-desktop-portal-wlr pipewire wireplumber wpctl; do
    printf '%s: ' "$cmd"
    command -v "$cmd" || echo "NOT FOUND"
done
# バージョン表示は標準エラーに出るものもあるので両方拾う。
for bin in /usr/libexec/xdg-desktop-portal xdg-desktop-portal-wlr pipewire; do
    if command -v "$bin" >/dev/null 2>&1; then
        "$bin" --version 2>&1 | head -n 1 || true
    fi
done
echo "--- gauge-portals.conf ---"
cat "$HOME/.config/xdg-desktop-portal/gauge-portals.conf"
echo "--- xdg-desktop-portal-wlr/config ---"
cat "$HOME/.config/xdg-desktop-portal-wlr/config"
echo "--- user services ---"
systemctl --user is-enabled pipewire.socket wireplumber.service 2>&1 || true
systemctl --user is-active pipewire.service wireplumber.service \
    xdg-desktop-portal.service xdg-desktop-portal-wlr.service 2>&1 || true
echo "XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-(空)} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-(空)}"
echo "=== 診断ここまで ==="
echo
echo "次: gauge-comp を再起動して（TTYから直接起動）、VM-CHECKLIST.md §17 の確認へ。"
echo "起動ログに 'linux-dmabuf global' と 'portal session environment exported' が出るはずです。"

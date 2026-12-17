#!/bin/sh
# Gauge OS ゲスト用: foot / xterm / fontconfig のフォント設定をまとめて直す。
# 2026-12-17 に VM で起きた「foot の英字が全角」「xterm の日本語が豆腐」
# 「ランチャーに xclock が出ない」への対処を1回で適用し、診断結果を表示する。
# 何度実行しても同じ結果になる（既存ファイルは .bak-gauge に退避）。
set -eu

backup() {
    # すでにこのスクリプトの設定が入っている場合は退避しない
    if [ -f "$1" ] && grep -q 'DejaVu Sans Mono' "$1"; then
        return
    fi
    if [ -f "$1" ] && [ ! -f "$1.bak-gauge" ]; then
        cp "$1" "$1.bak-gauge"
        echo "backup: $1 -> $1.bak-gauge"
    fi
}

# 1. fontconfig: 等幅は DejaVu Sans Mono、日本語は IPAexGothic。
#    XML宣言は付けない（壊れた宣言があると設定全体が無視される）。
mkdir -p "$HOME/.config/fontconfig"
backup "$HOME/.config/fontconfig/fonts.conf"
cat > "$HOME/.config/fontconfig/fonts.conf" <<'EOF'
<fontconfig>
  <alias>
    <family>monospace</family>
    <prefer>
      <family>DejaVu Sans Mono</family>
      <family>IPAexGothic</family>
    </prefer>
  </alias>
</fontconfig>
EOF

# 2. foot: 主フォントを DejaVu Sans Mono に固定し、日本語は IPAexGothic へ
#    フォールバックさせる（fontconfig の monospace 解決に依存しない）。
mkdir -p "$HOME/.config/foot"
backup "$HOME/.config/foot/foot.ini"
cat > "$HOME/.config/foot/foot.ini" <<'EOF'
[main]
font=DejaVu Sans Mono:size=11, IPAexGothic:size=11
EOF

# 3. xterm: 通常フォントと全角フォントは別々に指定する。
backup "$HOME/.Xresources"
cat > "$HOME/.Xresources" <<'EOF'
XTerm*faceName: DejaVu Sans Mono
XTerm*faceNameDoublesize: IPAexGothic
XTerm*faceSize: 12
EOF

# 4. xclock: x11-apps には .desktop が無いので、ランチャー用に作る。
mkdir -p "$HOME/.local/share/applications"
cat > "$HOME/.local/share/applications/xclock.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=xclock
Name[ja]=時計
Exec=xclock
Categories=Utility;
EOF

echo "--- diagnostics ---"
echo "locale: $(locale 2>/dev/null | head -n 1)"
printf 'fc-match monospace: '
fc-match monospace 2>&1 || true
printf 'fc-match "DejaVu Sans Mono": '
fc-match "DejaVu Sans Mono" 2>&1 || true
printf 'fc-match IPAexGothic: '
fc-match IPAexGothic 2>&1 || true
echo "foot.ini:"
cat "$HOME/.config/foot/foot.ini"
echo ".Xresources:"
cat "$HOME/.Xresources"
echo "xclock.desktop: $HOME/.local/share/applications/xclock.desktop"
echo "--- done ---"
echo "foot と xterm を開き直して確認してください。ランチャーは開き直すと xclock が出ます。"

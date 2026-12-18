#!/bin/sh
# Gauge OS ゲスト用: スクリーンショット確認を1回でまとめる。
# 使い方:
#   1. 新しい gauge-comp を TTY から起動する
#   2. Super+Shift+S（または PrintScreen）を1回押す
#   3. foot で  sh ~/guest-screenshot-check.sh  を実行し、出力を貼り返す
# 何度実行しても壊れない（grim が入っていれば grim-check.png を上書きするだけ）。
set -u

PIC_DIR="${1:-$HOME/Pictures}"
echo "=== Gauge OS screenshot check ==="
echo "pictures dir: $PIC_DIR"

# 1. 組み込み撮影: 最新の gauge-*.png
latest=""
for f in "$PIC_DIR"/gauge-*.png; do
    [ -f "$f" ] || continue
    if [ -z "$latest" ] || [ "$f" -nt "$latest" ]; then
        latest="$f"
    fi
done

if [ -n "$latest" ]; then
    echo "[OK] built-in screenshot: $latest"
    ls -l "$latest"
    # PNG ヘッダ（IHDR）から寸法だけ読む。上下反転・色化けは目視が必要。
    if command -v python3 >/dev/null 2>&1; then
        python3 - "$latest" <<'PY'
import struct, sys
with open(sys.argv[1], "rb") as fh:
    head = fh.read(33)
if head[:8] != b"\x89PNG\r\n\x1a\n":
    print("[NG] not a PNG file")
else:
    w, h = struct.unpack(">II", head[16:24])
    print(f"[OK] PNG size: {w}x{h}, bit_depth={head[24]}, color_type={head[25]}")
PY
    elif command -v file >/dev/null 2>&1; then
        file "$latest"
    fi
    echo "     -> この PNG を開いて、上下反転・色化けがないか目視してください"
else
    echo "[NG] $PIC_DIR に gauge-*.png がありません"
    echo "     Super+Shift+S を押してから、もう一度実行してください"
    echo "     （PrintScreen がホストに取られている可能性もあります）"
fi

# 2. grim（wlr-screencopy）
if command -v grim >/dev/null 2>&1; then
    if grim "$PIC_DIR/grim-check.png" 2>/tmp/gauge-grim.err; then
        echo "[OK] grim: $PIC_DIR/grim-check.png"
        ls -l "$PIC_DIR/grim-check.png"
    else
        echo "[NG] grim failed:"
        cat /tmp/gauge-grim.err
    fi
else
    echo "[--] grim 未インストール（任意）: sudo apt install -y --no-install-recommends grim"
fi

# 3. xrdb 自動実行: .Xresources が読み込まれているか
if [ -f "$HOME/.Xresources" ]; then
    echo "[OK] ~/.Xresources あり"
else
    echo "[NG] ~/.Xresources がありません（guest-font-setup.sh を先に実行）"
fi
if command -v xrdb >/dev/null 2>&1; then
    echo "xrdb -query (faceName):"
    xrdb -query 2>/dev/null | grep -i 'faceName' || echo "  (なし: xrdb 自動実行が効いていない可能性)"
else
    echo "[NG] xrdb がありません: sudo apt install -y --no-install-recommends x11-xserver-utils"
fi
echo "     -> xterm を開いて、手動 xrdb なしで日本語が表示されるか目視してください"
echo "=== done: この出力をそのまま貼り返してください ==="

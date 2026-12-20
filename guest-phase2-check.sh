#!/bin/sh
# Gauge OS ゲスト用: Phase 2 確認待ち3件（スクリーンショット §11 /
# 編成表 §12 / 車内放送 §13）を1回のVM起動でまとめて確認する。
#
# 使い方:
#   1. 最新アーティファクトの gauge-comp を TTY から起動する
#   2. foot で  sh ~/guest-phase2-check.sh  を実行する
#   3. 画面の指示どおりキー操作し、y / n / s（スキップ）で答える
#   4. 最後の「=== 結果ここから ===」以降をそのまま貼り返す
#
# 何度実行しても壊れない。通知を数件送り、grim があれば
# ~/Pictures/grim-check.png を上書きするだけ。
# ロック（入庫 §14）は未pushのため対象外。push後に別途確認する。
set -u

PIC_DIR="${1:-$HOME/Pictures}"
RESULTS=""

record() {
    # record <項目> <y|n|s> <補足>
    case "$2" in
        y) mark="OK" ;;
        n) mark="NG" ;;
        *) mark="--" ;;
    esac
    RESULTS="$RESULTS
[$mark] $1 $3"
}

ask() {
    # ask <質問> -> y/n/s を REPLY に入れる
    while :; do
        printf '%s [y/n/s] ' "$1"
        IFS= read -r REPLY || REPLY=s
        case "$REPLY" in
            y|Y) REPLY=y; return ;;
            n|N) REPLY=n; return ;;
            s|S|"") REPLY=s; return ;;
            *) echo "y / n / s で答えてください" ;;
        esac
    done
}

pause() {
    printf '%s（終わったら Enter）' "$1"
    IFS= read -r _dummy || true
}

echo "=== Gauge OS Phase 2 まとめて確認 ==="
echo "前提: 最新 gauge-comp が TTY 起動済みで、この foot がその中で開いていること"
echo "環境: $(uname -srm) / Pictures=$PIC_DIR"
if [ -f "$HOME/gauge-comp" ]; then
    ls -l "$HOME/gauge-comp"
fi
echo "DBUS_SESSION_BUS_ADDRESS=${DBUS_SESSION_BUS_ADDRESS:-(空)}"
echo "XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-(空)}"
echo

# ---------- §11 スクリーンショット ----------
echo "--- §11 スクリーンショット ---"
pause "Super+Shift+S を1回押してください"
latest=""
for f in "$PIC_DIR"/gauge-*.png; do
    [ -f "$f" ] || continue
    if [ -z "$latest" ] || [ "$f" -nt "$latest" ]; then
        latest="$f"
    fi
done
if [ -n "$latest" ]; then
    echo "最新の撮影: $latest"
    ls -l "$latest"
    if command -v python3 >/dev/null 2>&1; then
        python3 - "$latest" <<'PY'
import struct, sys
with open(sys.argv[1], "rb") as fh:
    head = fh.read(33)
if head[:8] != b"\x89PNG\r\n\x1a\n":
    print("[NG] PNGではありません")
else:
    w, h = struct.unpack(">II", head[16:24])
    print(f"PNG寸法: {w}x{h}")
PY
    fi
    ask "そのPNGを開いて、上下・左右反転や色化けが無く文字が読めますか？"
    record "§11 組み込み撮影（向き・色）" "$REPLY" "($latest)"
else
    echo "$PIC_DIR に gauge-*.png がありません"
    record "§11 組み込み撮影" n "(gauge-*.png なし。設定 screenshot_key / ログ screenshot requested を確認)"
fi

if command -v grim >/dev/null 2>&1; then
    mkdir -p "$PIC_DIR"
    if grim "$PIC_DIR/grim-check.png" 2>/tmp/gauge-grim.err; then
        echo "grim 撮影OK: $PIC_DIR/grim-check.png"
        ls -l "$PIC_DIR/grim-check.png"
        record "§11 grim（wlr-screencopy）" y ""
    else
        echo "grim 失敗:"; cat /tmp/gauge-grim.err
        record "§11 grim（wlr-screencopy）" n "($(cat /tmp/gauge-grim.err))"
    fi
else
    echo "grim 未インストール（任意）: sudo apt install -y --no-install-recommends grim"
    record "§11 grim（wlr-screencopy）" s "(未インストール)"
fi
echo

# ---------- §12 編成表 ----------
echo "--- §12 編成表（オーバービュー） ---"
echo "準備: Super+Return で foot、Super+2 → Super+Return で2番線にも foot、"
echo "      Super+1 で1番線へ戻ってください（3番線は空のまま）"
pause "準備できたら"
pause "Super+O を押して編成表を開いてください"
ask "1〜9番線の見出し・現在番線の印・ウィンドウ行・空番線の（空車）が出ていますか？"
record "§12 編成表の表示" "$REPLY" ""
ask "上下キーで選択が動き、見出しを飛ばして端で回り込みますか？"
record "§12 編成表のキー選択" "$REPLY" ""
pause "2番線の foot を選んで Enter してください"
ask "編成表が閉じ、2番線へ転線してその foot に文字が打てますか？"
record "§12 Enterで転線＋フォーカス" "$REPLY" ""
pause "Super+O で開き、Esc で閉じてください"
ask "Esc で閉じて元のウィンドウにフォーカスが戻りましたか？"
record "§12 Escで閉じる" "$REPLY" ""
if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -f "$XDG_RUNTIME_DIR/gauge/state.json" ]; then
    echo "state.json あり: $XDG_RUNTIME_DIR/gauge/state.json"
    record "§12 state.json" y ""
else
    record "§12 state.json" n "(見つからない)"
fi
echo

# ---------- §13 車内放送 ----------
echo "--- §13 車内放送（通知） ---"
if command -v notify-send >/dev/null 2>&1; then
    notify-send 'まもなく発車します' '3番線から特急が発車します' 2>/tmp/gauge-notify.err \
        || { echo "notify-send 失敗:"; cat /tmp/gauge-notify.err; }
    ask "右上に黒地・LED橙のカードが出ましたか？（約5秒で消えます）"
    record "§13 通常通知" "$REPLY" ""

    notify-send -u critical -t 0 '緊急停止' '運転を見合わせています' 2>/dev/null
    ask "赤枠・常時表示のカードが出ましたか？ クリックで閉じられますか？"
    record "§13 critical通知＋クリックで閉じる" "$REPLY" ""

    i=1
    while [ "$i" -le 6 ]; do
        notify-send "放送 $i" 2>/dev/null
        i=$((i + 1))
    done
    ask "最大4件＋「ほか2件 待機中」になり、消えるたび繰り上がりますか？"
    record "§13 キュー（6件）" "$REPLY" ""

    id=$(notify-send -p -t 0 '進捗 10%' 2>/dev/null || echo "")
    if [ -n "$id" ]; then
        notify-send -r "$id" -t 0 '進捗 90%' 2>/dev/null
        ask "同じカードが「進捗 90%」に書き換わりましたか？（増えていない）"
        record "§13 置換（replaces_id）" "$REPLY" ""
        pause "残ったカードはクリックで閉じてください"
    else
        record "§13 置換（replaces_id）" s "(notify-send -p がIDを返さなかった)"
    fi
else
    echo "notify-send がありません: sudo apt install -y --no-install-recommends libnotify-bin"
    record "§13 車内放送" s "(notify-send 未インストール)"
fi
echo
echo "=== 結果ここから（この下をそのまま貼り返してください） ==="
printf '%s\n' "$RESULTS"
echo "=== 結果ここまで ==="
echo "NG があった項目は、gauge-comp のログ末尾（screenshot / overview / 車内放送 の行）も添えてください。"

#!/bin/sh
# Gauge OS ゲスト用: gauge-comp アーティファクト更新（両パスを揃える）
#
# 背景: greetd は /usr/local/bin/gauge-comp、TTY直接起動は
# ~/gauge-comp を使う。片方だけ更新すると古いバイナリが起動して
# 「新しい機能（運転台など）が無い」状態になるため、両方を
# 同じ候補で一度に更新して、ハッシュ一致まで確認する。
#
# 使い方（ゲストの中で実行。SSH越しでも可）:
#   # ホストからアーティファクト zip をゲストのホームへ送る
#   scp gauge-comp.zip tooru@<ゲストIP>:~/
#   scp guest-update.sh tooru@<ゲストIP>:~/
#   # ゲストで1コマンド（~/gauge-comp.zip を自動で使う）
#   sh ~/guest-update.sh
#
#   sh ~/guest-update.sh [アーティファクトzip または gauge-comp のパス]
#   引数なし: ~/gauge-comp.zip があればそれ、無ければ ~/gauge-comp
#             （無ければ /usr/local/bin/gauge-comp）を候補にして
#             両パスを揃える。
#   確認だけ（何も変えない）: sh ~/guest-update.sh --check
#
# やること:
#   1. 候補を一時ファイルへ取り出す（zip は unzip、無ければ
#      python3 zipfile。zip 内の gauge-comp はネストしていても可。
#      絶対パスや ../ を含むエントリは使わない）
#   2. 置き換える前に候補へ --help を実行し、成功して出力に
#      gauge-comp が含まれることを確認する。失敗したら
#      何も変更せず中止する
#   3. 既存の ~/gauge-comp と /usr/local/bin/gauge-comp を
#      .bak-gauge へ退避してから（退避済みなら時刻付きで追加退避し、
#      古い退避は上書きしない）、install -m 755 で両方へ配置する
#      （/usr/local/bin 側は sudo。sudo が使えない場合はホーム側
#        だけ更新し、手動コマンドを表示する。全体は失敗扱いにしない）
#   4. 両パスの sha256 一致と両方 --help が通ることを確認し、
#      help 内の目印（animations / formation / settings）の有無と
#      あわせて1ブロックで表示する（そのまま貼り返せる形）
#
# 安全性:
#   - 実行中セッションは再起動（ログアウト→ログイン）で反映される。
#     即時再起動はしない。配置は一時ファイル経由の rename なので、
#     実行中の gauge-comp 自体は壊れない。
#   - 戻し方は退避ファイルの場所とあわせて最後に表示する。
#   - 何度実行しても壊れない（冪等）。既に候補と同一のパスは
#     退避も上書きもしない。
#
# テスト用（通常利用では不要。設定しなくてよい）:
#   GAUGE_HOME_BIN / GAUGE_SYSTEM_BIN … 宛先パスの上書き
#   GAUGE_NO_SUDO=1 … sudo を使わない（書ける宛先なら直接配置、
#                      書けなければホーム側だけの部分更新になる）
#   GAUGE_NO_UNZIP=1 … unzip を使わず python3 zipfile 経路を試す
set -eu

HOME_BIN="${GAUGE_HOME_BIN:-$HOME/gauge-comp}"
SYSTEM_BIN="${GAUGE_SYSTEM_BIN:-/usr/local/bin/gauge-comp}"
NO_SUDO="${GAUGE_NO_SUDO:-}"
NO_UNZIP="${GAUGE_NO_UNZIP:-}"

usage() {
    sed -n '2,50p' "$0"
}

die() {
    echo "中止: $1" >&2
    echo "（何も変更していません）" >&2
    exit 1
}

# ---------- 共通: ハッシュ / --help / 目印 ----------

hash_of() {
    # hash_of <path> → sha256 を表示。道具が無ければ空。
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" 2>/dev/null | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" 2>/dev/null | awk '{print $1}'
    fi
}

help_output() {
    # help_output <path> → --help の出力を表示し、終了コードを返す。
    # 候補が固まっても止まらないよう timeout があれば使う。
    if command -v timeout >/dev/null 2>&1; then
        timeout 5 "$1" --help 2>&1
    else
        "$1" --help 2>&1
    fi
}

marker_line() {
    # marker_line <help出力> → 最新機能の目印の有無を1行で表示。
    out="$1"
    line="目印:"
    for m in animations formation settings; do
        case "$out" in
            *"$m"*) line="$line $m=あり" ;;
            *) line="$line $m=なし" ;;
        esac
    done
    echo "$line"
}

# describe_one が設定する結果（呼び出し側で読む）
D_EXISTS=0
D_HELP_OK=0
D_HASH=""

describe_one() {
    # describe_one <ラベル> <path>
    label="$1"
    path="$2"
    D_EXISTS=0
    D_HELP_OK=0
    D_HASH=""
    echo "$label: $path"
    if [ ! -f "$path" ]; then
        echo "  ありません"
        echo "  --help: 未実行"
        marker_line "" | sed 's/^/  /'
        return
    fi
    D_EXISTS=1
    ls -l "$path" 2>&1 | sed 's/^/  /'
    D_HASH="$(hash_of "$path")"
    if [ -n "$D_HASH" ]; then
        echo "  sha256: $D_HASH"
    else
        echo "  sha256: （sha256sum が無いため cmp で判定）"
    fi
    if [ ! -x "$path" ]; then
        echo "  --help: NG（実行可能でない）"
        marker_line "" | sed 's/^/  /'
        return
    fi
    out=""
    status=0
    out="$(help_output "$path")" || status=$?
    case "$out" in
        *gauge-comp*)
            if [ "$status" -eq 0 ]; then
                D_HELP_OK=1
                echo "  --help: OK"
            else
                echo "  --help: NG（終了コード $status）"
            fi
            ;;
        *)
            echo "  --help: NG（出力に gauge-comp が無い、終了コード $status）"
            ;;
    esac
    marker_line "$out" | sed 's/^/  /'
}

REPORT_OK=0

report_block() {
    # 両パスの有無・ハッシュ一致・help目印を1ブロックで表示する。
    # 両方あり・一致・両方 --help OK なら REPORT_OK=1。
    echo "=== 診断ここから（この下をそのまま貼り返してください） ==="
    describe_one "ホーム側" "$HOME_BIN"
    home_exists="$D_EXISTS"
    home_help="$D_HELP_OK"
    home_hash="$D_HASH"
    describe_one "greetd側" "$SYSTEM_BIN"
    sys_exists="$D_EXISTS"
    sys_help="$D_HELP_OK"
    sys_hash="$D_HASH"
    REPORT_OK=0
    if [ "$home_exists" -eq 1 ] && [ "$sys_exists" -eq 1 ]; then
        if [ -n "$home_hash" ] && [ -n "$sys_hash" ]; then
            if [ "$home_hash" = "$sys_hash" ]; then
                echo "一致: はい（sha256 が同じ）"
                match=1
            else
                echo "一致: いいえ（sha256 が違う。片方が古い可能性）"
                match=0
            fi
        elif cmp -s "$HOME_BIN" "$SYSTEM_BIN"; then
            echo "一致: はい（cmp で同じ）"
            match=1
        else
            echo "一致: いいえ（cmp で違う。片方が古い可能性）"
            match=0
        fi
        if [ "$match" -eq 1 ] && [ "$home_help" -eq 1 ] && [ "$sys_help" -eq 1 ]; then
            REPORT_OK=1
        fi
    else
        echo "一致: 判定不可（どちらかが無い）"
    fi
    echo "=== 診断ここまで ==="
}

# ---------- 引数 ----------

MODE=update
SRC=""
case "${1:-}" in
    --check)
        MODE=check
        if [ $# -gt 1 ]; then
            echo "使い方: sh $0 [--check | アーティファクトzip または gauge-comp のパス]" >&2
            exit 2
        fi
        ;;
    --help|-h)
        usage
        exit 0
        ;;
    "")
        if [ $# -gt 0 ]; then
            echo "使い方: sh $0 [--check | アーティファクトzip または gauge-comp のパス]" >&2
            exit 2
        fi
        ;;
    -*)
        echo "使い方: sh $0 [--check | アーティファクトzip または gauge-comp のパス]" >&2
        exit 2
        ;;
    *)
        if [ $# -gt 1 ]; then
            echo "使い方: sh $0 [--check | アーティファクトzip または gauge-comp のパス]" >&2
            exit 2
        fi
        SRC="$1"
        ;;
esac

if [ "$MODE" = check ]; then
    echo "=== Gauge OS guest-update (--check: 何も変更しません) ==="
    report_block
    if [ "$REPORT_OK" -eq 1 ]; then
        echo "両パスは揃っています。"
        exit 0
    fi
    echo "両パスは揃っていません。更新するなら: sh $0"
    echo "（アーティファクト zip を ~/gauge-comp.zip に置いてから実行）"
    exit 1
fi

# ---------- 候補の決定 ----------

if [ -z "$SRC" ]; then
    default_zip="$(dirname "$HOME_BIN")/gauge-comp.zip"
    if [ -f "$default_zip" ]; then
        SRC="$default_zip"
    elif [ -f "$HOME_BIN" ]; then
        SRC="$HOME_BIN"
    elif [ -f "$SYSTEM_BIN" ]; then
        SRC="$SYSTEM_BIN"
    else
        die "候補がありません。アーティファクト zip を ~/gauge-comp.zip へコピーするか、パスを引数で渡してください"
    fi
fi

if [ ! -f "$SRC" ]; then
    die "候補ファイルがありません: $SRC"
fi
if [ ! -r "$SRC" ]; then
    die "候補ファイルが読めません: $SRC"
fi

echo "=== Gauge OS guest-update ==="
echo "host: $(hostname) / user: $(id -un) / $(uname -srm)"
echo "候補: $SRC"
echo "宛先: $HOME_BIN と $SYSTEM_BIN"

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
STAGED="$WORK_DIR/gauge-comp"

# ---------- zip 展開（安全に gauge-comp だけ取り出す） ----------

extract_zip_unzip() {
    # extract_zip_unzip <zip> <出力先>。失敗したら理由を表示して 1。
    zip="$1"
    dest="$2"
    entries=""
    if ! entries="$(unzip -Z1 "$zip" 2>/dev/null)"; then
        echo "unzip で zip の中身を読めませんでした: $zip" >&2
        return 1
    fi
    chosen=""
    chosen_len=0
    while IFS= read -r entry; do
        case "$entry" in
            */) continue ;; # ディレクトリ
        esac
        base="${entry##*/}"
        if [ "$base" != "gauge-comp" ]; then
            continue
        fi
        # 絶対パス・親参照を含むエントリは使わない（パストラバーサル対策）
        case "/$entry/" in
            */../*)
                echo "zip内の危険なエントリを無視します: $entry" >&2
                continue
                ;;
        esac
        case "$entry" in
            /*|*\\*)
                echo "zip内の危険なエントリを無視します: $entry" >&2
                continue
                ;;
        esac
        # unzip のパターンとして解釈される文字を含む名前は扱わない
        case "$entry" in
            *'['*|*']'*|*'*'*|*'?'*)
                echo "zip内の扱えないエントリ名を無視します: $entry" >&2
                continue
                ;;
        esac
        len="${#entry}"
        if [ -z "$chosen" ] || [ "$len" -lt "$chosen_len" ]; then
            chosen="$entry"
            chosen_len="$len"
        fi
    done <<EOF
$entries
EOF
    if [ -z "$chosen" ]; then
        echo "zip の中に gauge-comp がありません: $zip" >&2
        echo "中身（先頭20件）:" >&2
        printf '%s\n' "$entries" | head -n 20 >&2
        return 1
    fi
    echo "zip内: $chosen を取り出します（unzip）"
    # 標準出力へ展開して自分で決めた出力先へ書くので、
    # エントリ名がそのままパスになることはない。
    if ! unzip -p "$zip" "$chosen" > "$dest"; then
        echo "unzip での展開に失敗しました: $zip" >&2
        return 1
    fi
    if [ ! -s "$dest" ]; then
        echo "展開結果が空です: $zip 内の $chosen" >&2
        return 1
    fi
    return 0
}

extract_zip_python() {
    # extract_zip_python <zip> <出力先>。失敗したら理由を表示して 1。
    zip="$1"
    dest="$2"
    python3 - "$zip" "$dest" <<'PYEOF'
import shutil
import sys
import zipfile
from pathlib import PurePosixPath

zip_path, dest = sys.argv[1], sys.argv[2]
try:
    archive = zipfile.ZipFile(zip_path)
except Exception as exc:
    print(f"python3 で zip を開けませんでした: {zip_path} ({exc})", file=sys.stderr)
    sys.exit(1)

candidates = []
for info in archive.infolist():
    name = info.filename
    if name.endswith("/"):
        continue
    path = PurePosixPath(name)
    if path.name != "gauge-comp":
        continue
    # 絶対パス・親参照・ドライブ指定は使わない（パストラバーサル対策）
    if path.is_absolute() or ".." in path.parts or "\\" in name or ":" in path.parts[0]:
        print(f"zip内の危険なエントリを無視します: {name}", file=sys.stderr)
        continue
    # シンボリックリンクのエントリは実体でないので使わない
    if (info.external_attr >> 16) & 0o170000 == 0o120000:
        print(f"zip内のシンボリックリンクを無視します: {name}", file=sys.stderr)
        continue
    candidates.append(info)

if not candidates:
    print(f"zip の中に gauge-comp がありません: {zip_path}", file=sys.stderr)
    print("中身（先頭20件）:", file=sys.stderr)
    for info in archive.infolist()[:20]:
        print(info.filename, file=sys.stderr)
    sys.exit(1)

# ネストしていても可。いちばん浅いものを選ぶ。
chosen = min(candidates, key=lambda i: (len(PurePosixPath(i.filename).parts), len(i.filename)))
print(f"zip内: {chosen.filename} を取り出します（python3 zipfile）")
try:
    with archive.open(chosen) as src, open(dest, "wb") as out:
        shutil.copyfileobj(src, out)
except Exception as exc:
    print(f"python3 での展開に失敗しました: {zip_path} ({exc})", file=sys.stderr)
    sys.exit(1)
PYEOF
    status=$?
    if [ "$status" -ne 0 ]; then
        return 1
    fi
    if [ ! -s "$dest" ]; then
        echo "展開結果が空です: $zip" >&2
        return 1
    fi
    return 0
}

is_zip=0
case "$SRC" in
    *.zip|*.ZIP) is_zip=1 ;;
    *)
        magic="$(head -c 2 "$SRC" 2>/dev/null || true)"
        if [ "$magic" = "PK" ]; then
            is_zip=1
        fi
        ;;
esac

if [ "$is_zip" -eq 1 ]; then
    extracted=0
    if [ "$NO_UNZIP" != "1" ] && command -v unzip >/dev/null 2>&1; then
        if extract_zip_unzip "$SRC" "$STAGED"; then
            extracted=1
        elif command -v python3 >/dev/null 2>&1; then
            echo "unzip で取り出せなかったので python3 zipfile で試します"
        fi
    fi
    if [ "$extracted" -eq 0 ] && command -v python3 >/dev/null 2>&1; then
        if extract_zip_python "$SRC" "$STAGED"; then
            extracted=1
        fi
    fi
    if [ "$extracted" -eq 0 ]; then
        if [ "$NO_UNZIP" = "1" ] || ! command -v unzip >/dev/null 2>&1; then
            if ! command -v python3 >/dev/null 2>&1; then
                die "zip を展開する道具がありません。unzip か python3 を入れてください（例: sudo apt install -y unzip）"
            fi
        fi
        die "zip から gauge-comp を取り出せませんでした: $SRC"
    fi
else
    cp "$SRC" "$STAGED"
fi

# ---------- 候補の検証（失敗したら何も変更せず中止） ----------

chmod 755 "$STAGED"
cand_out=""
cand_status=0
cand_out="$(help_output "$STAGED")" || cand_status=$?
cand_ok=0
case "$cand_out" in
    *gauge-comp*)
        if [ "$cand_status" -eq 0 ]; then
            cand_ok=1
        fi
        ;;
esac
if [ "$cand_ok" -ne 1 ]; then
    echo "候補の検証に失敗しました: $SRC" >&2
    echo "（--help の終了コード $cand_status。出力の先頭:）" >&2
    printf '%s\n' "$cand_out" | head -n 10 >&2
    die "候補が gauge-comp として動かないため、置き換えません"
fi
echo "候補の検証: --help OK"
marker_line "$cand_out" | sed 's/^/  /'
cand_hash="$(hash_of "$STAGED")"
if [ -n "$cand_hash" ]; then
    echo "  sha256: $cand_hash"
fi

# ---------- 更新要否と sudo の可否 ----------

need_home=1
if [ -f "$HOME_BIN" ] && cmp -s "$STAGED" "$HOME_BIN"; then
    need_home=0
    echo "ホーム側は既に候補と同一です: $HOME_BIN"
fi
need_system=1
if [ -f "$SYSTEM_BIN" ] && cmp -s "$STAGED" "$SYSTEM_BIN"; then
    need_system=0
    echo "greetd側は既に候補と同一です: $SYSTEM_BIN"
fi

# system_mode: direct（そのまま書ける）/ sudo / none（部分更新）
system_mode=direct
partial=0
if [ "$need_system" -eq 1 ]; then
    system_dir="$(dirname "$SYSTEM_BIN")"
    if [ -d "$system_dir" ] && [ -w "$system_dir" ]; then
        system_mode=direct
    elif [ "$NO_SUDO" != "1" ] && command -v sudo >/dev/null 2>&1; then
        echo "greetd側の更新に sudo が必要です（パスワードを聞かれることがあります）"
        if sudo -v; then
            system_mode=sudo
        else
            system_mode=none
            partial=1
            echo "警告: sudo が使えません。ホーム側だけ更新します" >&2
        fi
    else
        system_mode=none
        partial=1
        echo "警告: sudo が使えないため、greetd側は更新できません。ホーム側だけ更新します" >&2
    fi
fi

# ---------- 退避 ----------

LAST_BACKUP=""

backup_one() {
    # backup_one <path> <sudoを使うか 0/1>
    # 既存があれば .bak-gauge へ退避する。退避済みがあれば
    # 時刻付きの名前で追加退避し、古い退避は上書きしない。
    path="$1"
    use_sudo="$2"
    LAST_BACKUP=""
    if [ ! -f "$path" ]; then
        return 0
    fi
    backup="$path.bak-gauge"
    if [ -e "$backup" ]; then
        stamp="$(date +%Y%m%d-%H%M%S)"
        backup="$path.bak-gauge.$stamp"
        n=1
        while [ -e "$backup" ]; do
            backup="$path.bak-gauge.$stamp.$n"
            n=$((n + 1))
        done
    fi
    if [ "$use_sudo" -eq 1 ]; then
        sudo cp -a "$path" "$backup"
    else
        cp -a "$path" "$backup"
    fi
    LAST_BACKUP="$backup"
    echo "退避: $path -> $backup"
}

home_backup=""
system_backup=""
if [ "$need_home" -eq 1 ]; then
    backup_one "$HOME_BIN" 0
    home_backup="$LAST_BACKUP"
fi
if [ "$need_system" -eq 1 ] && [ "$system_mode" != "none" ]; then
    if [ "$system_mode" = "sudo" ]; then
        backup_one "$SYSTEM_BIN" 1
    else
        backup_one "$SYSTEM_BIN" 0
    fi
    system_backup="$LAST_BACKUP"
fi

# ---------- 配置（install -m 755、一時ファイル経由 rename） ----------

install_one() {
    # install_one <候補> <宛先> <sudoを使うか 0/1>
    # 実行中のバイナリを直接上書きしないよう、同じディレクトリの
    # 一時ファイルへ install してから rename する。
    src="$1"
    dest="$2"
    use_sudo="$3"
    dest_dir="$(dirname "$dest")"
    tmp="$dest_dir/.gauge-comp.tmp.$$"
    if [ "$use_sudo" -eq 1 ]; then
        sudo install -d -m 755 "$dest_dir"
        if ! sudo install -m 755 "$src" "$tmp"; then
            sudo rm -f "$tmp" 2>/dev/null || true
            return 1
        fi
        if ! sudo mv -f "$tmp" "$dest"; then
            sudo rm -f "$tmp" 2>/dev/null || true
            return 1
        fi
    else
        mkdir -p "$dest_dir"
        if ! install -m 755 "$src" "$tmp"; then
            rm -f "$tmp"
            return 1
        fi
        if ! mv -f "$tmp" "$dest"; then
            rm -f "$tmp"
            return 1
        fi
    fi
    echo "配置: $dest"
    ls -l "$dest"
}

if [ "$need_home" -eq 1 ]; then
    if ! install_one "$STAGED" "$HOME_BIN" 0; then
        echo "エラー: ホーム側への配置に失敗しました: $HOME_BIN" >&2
        if [ -n "$home_backup" ]; then
            echo "戻し方: cp -a $home_backup $HOME_BIN" >&2
        fi
        exit 1
    fi
fi

system_failed=0
if [ "$need_system" -eq 1 ] && [ "$system_mode" != "none" ]; then
    use_sudo=0
    if [ "$system_mode" = "sudo" ]; then
        use_sudo=1
    fi
    if ! install_one "$STAGED" "$SYSTEM_BIN" "$use_sudo"; then
        system_failed=1
        echo "エラー: greetd側への配置に失敗しました: $SYSTEM_BIN" >&2
        echo "ホーム側は更新済みです。手動で揃えるなら:" >&2
        echo "  sudo install -m 755 $HOME_BIN $SYSTEM_BIN" >&2
    fi
fi

# ---------- 確認と案内 ----------

echo
report_block
echo

if [ "$need_home" -eq 0 ] && [ "$need_system" -eq 0 ]; then
    echo "両パスとも既に候補と同一でした。変更はありません。"
elif [ "$partial" -eq 1 ]; then
    echo "注意: ホーム側だけ更新しました。greetd側は古いままです。"
    echo "greetd（ログイン画面）から起動すると古いバイナリになります。"
    echo "sudo が使える状態で、手動で揃えてください:"
    if [ -f "$SYSTEM_BIN" ]; then
        echo "  sudo cp -a $SYSTEM_BIN $SYSTEM_BIN.bak-gauge"
    fi
    echo "  sudo install -m 755 $HOME_BIN $SYSTEM_BIN"
    echo "  sh $0 --check"
elif [ "$system_failed" -eq 1 ]; then
    echo "注意: greetd側の更新に失敗しました。上の手動コマンドで揃えてください。"
elif [ "$REPORT_OK" -eq 1 ]; then
    echo "更新完了: 両パスが同じ gauge-comp になりました。"
else
    echo "注意: 配置後の確認で一致・--help のどちらかが NG でした。"
    echo "上の診断ブロックをそのまま貼り返してください。"
fi

if [ -n "$home_backup" ] || [ -n "$system_backup" ]; then
    echo
    echo "戻し方（退避した旧バイナリへ）:"
    if [ -n "$home_backup" ]; then
        echo "  cp -a $home_backup $HOME_BIN"
    fi
    if [ -n "$system_backup" ]; then
        if [ "$system_mode" = "sudo" ]; then
            echo "  sudo cp -a $system_backup $SYSTEM_BIN"
        else
            echo "  cp -a $system_backup $SYSTEM_BIN"
        fi
    fi
fi

echo
echo "反映は次回ログインからです（ログアウト→ログイン、または再起動）。"
echo "実行中のセッションはそのまま動き続けます。即時再起動はしていません。"

if [ "$system_failed" -eq 1 ]; then
    exit 1
fi
if [ "$partial" -eq 1 ]; then
    # sudo が使えない部分更新は、全体の失敗扱いにしない。
    exit 0
fi
if [ "$REPORT_OK" -ne 1 ]; then
    exit 1
fi
exit 0

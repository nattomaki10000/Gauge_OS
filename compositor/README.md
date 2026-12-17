# gauge-comp — Gauge OS コンポジタ

**Gauge OS**（鉄道コンセプトのオリジナルデスクトップ環境）のコンポジタ。
名前の由来と命名対応表は [`../CONCEPT.md`](../CONCEPT.md)、全体設計は
[`../DESIGN.md`](../DESIGN.md) を参照。

- セッション名: Gauge OS（将来 `gauge.desktop`）
- コンポジタ: `gauge-comp`（このクレート）／シェル: `gauge-shell`（未着手、別プロセス）
- 設定ディレクトリ: `~/.config/gauge/`（`config.toml`）
- 環境変数: `XDG_CURRENT_DESKTOP=Gauge`、`XDG_SESSION_DESKTOP=gauge`（セッション統合時に設定）

## 現在の状態（Phase 0 スパイク、2026-12-17）

Smithay のサンプルコンポジタ **smallvil**（MIT、`LICENSE-smithay.txt` 参照）を土台に、
最小限の骨格を作った段階。

できること（コード上）:

- winit バックエンドで、既存の Wayland/X11 セッションの中にネストして起動
- xdg-shell ウィンドウの表示、移動・リサイズ（グラブ）、クリックでフォーカス
- クリップボード／D&D（data-device）、ポップアップ
- `Super+Return`: ターミナル起動（設定 `terminal` → `$TERMINAL` → foot → weston-terminal）
- `Super+Shift+Q`: コンポジタ終了
- `-c <cmd> [args...]`: 起動時に任意のクライアントを1つ起動（省略時はターミナル）
- 設定スタブ: `~/.config/gauge/config.toml` の `terminal` と `default_layout`
  （`floating` / `tiling` / `fullscreen`）を読む。ファイルが無くてもデフォルトで動く

まだ無いもの: udev/DRM バックエンド（TTYから直接起動）、ワークスペース（番線）、
タイル配置、layer-shell（バー等のシェル接続）、日本語入力（fcitx5）、XWayland、
セッションファイル／greetd 統合。

設計原則（[`../CONCEPT.md`](../CONCEPT.md)）: ウィンドウ操作はフローティング／
タイル／全画面・集中／バックグラウンド／最小化の**混在**で、車両（ウィンドウ）ごと・
番線（ワークスペース）ごとに選べるようにする。機能は原則として設定で
ON/OFF・方式選択できる形で足す。レイアウトは `LayoutMode` enum として
プロパティ化してあり、全体一律の前提にはしていない。

## ピン留めバージョン

| もの | バージョン | 理由 |
|---|---|---|
| Smithay | git rev `82b88fd40dfe0c15bf2823d20964082911909d1c`（2026-12-16、master） | crates.io の 0.7.0（2025-06）より master が大きく進んでおり、土台にした smallvil のコードも master 前提。コードを取った rev に固定し、追従は意図的に行う |
| Rust | stable 1.100.1（rustup、minimal profile）で確認 | Smithay master は edition 2024 / rust-version 1.88 |
| 依存クレート全体 | `Cargo.lock` で固定 | 再現性のため lock ファイルをコミット対象にする |

Smithay の feature は最小限: `backend_winit`、`wayland_frontend`、`desktop`
（`default-features = false`）。udev バックエンド追加時に feature を足す。

## ビルド依存（Ubuntu Server）

Ubuntu **24.04 LTS で確認済み**。26.04 LTS でも同名パッケージで揃う想定だが、
26.04 での apt 確認は未実施（`apt-cache policy <pkg>` で候補が出るか見てほしい）。

```sh
sudo apt update
sudo apt install -y build-essential pkg-config clang \
  libwayland-dev libxkbcommon-dev libudev-dev libinput-dev \
  libgbm-dev libegl1-mesa-dev libseat-dev libdrm-dev \
  libpixman-1-dev libdisplay-info-dev
```

`libdisplay-info-dev` は 24.04（noble）にも存在する（0.1.1）ことを確認済み。
現時点の winit バックエンドだけなら全部は要らないが、次段の udev バックエンドで
使うものまで含めた一覧。

Rust は rustup で:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
. "$HOME/.cargo/env"
```

## ビルド

```sh
cd compositor
cargo build          # target/debug/gauge-comp ができる
```

### 低スペックVM（2 vCPU / メモリ4GB）でのビルド

ホストが 4コア/8GB でゲストが 2vCPU/4GB 程度なら、VM設定は
[`../VM-SETUP.md`](../VM-SETUP.md) の低スペック構成を参照。ビルドは:

```sh
CARGO_BUILD_JOBS=1 cargo build   # 並列を絞ってメモリ不足（OOM）を避ける
```

- debug ビルドを使う（release は最適化でメモリと時間を多く食う）
- ゲストに swap を 2〜4GB 用意しておくと安心（Ubuntu Server のデフォルト swapfile でも可）
- 初回ビルドは依存クレートの取得とコンパイルで時間がかかる。2回目以降は差分のみ

### ゲストでコンパイルしない選択肢（ビルド済みバイナリ）

このバイナリは Ubuntu 24.04（glibc 2.39）でビルドしており、**24.04 以降の
x86_64 Ubuntu（26.04 含む）でそのまま動く**見込み（glibc は後方互換。
24.04 より古い環境では動かない）。動的リンクは最小限で、`ldd` は
`libxkbcommon.so.0` と `libc.so.6` のみ。ただし実行時には winit/Smithay が
Wayland/EGL まわりを動的に使うため、ゲスト側に通常のグラフィックス土台
（Mesa、`libwayland-client0`、`libwayland-egl1`、`libegl1`、`libxkbcommon0`）と、ネスト先の
セッション（下記）が必要。release バイナリは約11MB（strip で約7MB）、
debug バイナリは約145MB（strip で約17MB）。

つまり「こちらでビルドした gauge-comp をゲストへコピーして試す」運用が可能で、
ゲスト内コンパイルは必須ではない。

## GitHub Actions でビルドする（推奨フロー）

低スペックVMでコンパイルしないための本命フロー。ワークフローは
[`../.github/workflows/build.yml`](../.github/workflows/build.yml)
（リポジトリのルートが `wayland-desktop/` である前提。リポジトリ作成は
別ステップで、push は都度承認を得てから）。

1. 承認を得て GitHub へ push する（リポジトリ名候補: `gauge-os`）
2. GitHub Actions（ubuntu-24.04 ランナー）が apt 依存を入れて
   `cargo check` / `clippy` / `test` / `cargo build --release` を実行
3. ワークフロー実行結果から artifact **gauge-comp** をダウンロード
4. QEMUゲストへコピーして実行（ゲスト内コンパイル不要）

ゲスト側に必要な実行時パッケージ（ネスト先セッションとターミナル含む）:

```sh
sudo apt install -y sway foot libxkbcommon0 libwayland-client0 libwayland-egl1 libegl1 mesa-utils
chmod +x gauge-comp
# sway セッションの中のターミナルで:
./gauge-comp
```

## VMで試す（ネスト実行）

動作確認はVMが基本で、実機投入は完成後。VMの作り方は
[`../VM-SETUP.md`](../VM-SETUP.md)（QEMU/KVM + virtio-gpu 本命、VirtualBox 予備）。
ゲストは Ubuntu Server 26.04 LTS 推奨、24.04 LTS でも可。

現時点では gauge-comp は**既存セッションの中でネストして**動く。Ubuntu Server
素の状態にはセッションが無いので、ゲストに軽量なホスト側コンポジタと
ターミナルを入れて、その中で gauge-comp を起動する:

```sh
# ゲスト内（例: sway をホスト側セッションに使う場合）
sudo apt install -y sway foot mesa-utils
# TTYから sway を起動し、その中のターミナルで:
cd compositor
cargo run            # ネストした gauge-comp のウィンドウが開き、中で foot が起動する
```

- gauge-comp のウィンドウ内が「Gauge OS の画面」。中で開いた foot が
  gauge-comp のクライアント。`Super+Return` でターミナル追加、
  `Super+Shift+Q` で終了（ホスト側セッションのキーバインドと衝突する場合は
  ホスト側を変えるか、ウィンドウを閉じて終了）
- 任意クライアントで試す: `cargo run -- -c foot` / `./target/debug/gauge-comp -c weston-terminal`
- VirtualBox で描画が黒画面・クラッシュする場合は `LIBGL_ALWAYS_SOFTWARE=1` を
  付けてソフトウェア描画に落とす（詳細は VM-SETUP.md）
- udev バックエンドが入れば、TTYから直接 `gauge-comp` を起動する形になる（次段）

## 確認済み／未確認

確認済み（この開発VM: Ubuntu 24.04.5 LTS x86_64）:

- `cargo check` / `cargo clippy` / `cargo build` / `cargo build --release`
  すべて成功（警告なし）。`target/debug/gauge-comp` と
  `target/release/gauge-comp`（約11MB）生成
- 実行すると Wayland ソケットを作成するところまでは進み、ホスト側ディスプレイが
  無い環境では `neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set`
  で終了する（想定通り）

未確認:

- **VM内での実描画・入力**（この開発VMにはディスプレイ/GPUが無いため未検証。
  西村さんのVMでのネスト実行が最初の実地確認になる）
- Ubuntu 26.04 での apt パッケージ名とビルド
- 実機GPU（Intel/AMD/NVIDIA）での動作。VM確認済みと実機未確認は分けて記録する

## 次のステップ

1. VMでネスト実行し、foot の表示・移動・リサイズ・フォーカス・キーバインドを確認
2. udev バックエンド（DRM/KMS + libinput + libseat）で TTY 直接起動
3. ワークスペース（番線）とレイアウト混在（`LayoutMode` を番線ごとの状態に）
4. layer-shell 対応と `gauge-shell`（発車標バー／ランチャー、別プロセス）
5. text-input-v3 / input-method-v2 で fcitx5 + Mozc（日本語入力は必須要件）
6. 設定の本実装（TOML パーサ、キーバインド設定）、セッションファイルと greetd 統合

## ライセンス

土台にした Smithay smallvil は MIT License（`LICENSE-smithay.txt`）。
このプロジェクト自体のライセンスは未決定。

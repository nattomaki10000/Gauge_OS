# Gauge OS 設計メモ（Ubuntu Server + Wayland オリジナルデスクトップ環境）

名前は Gauge OS、コンセプトは鉄道（電車・汽車・貨物列車・特急）。
命名対応表とビジュアル方向は CONCEPT.md を参照。

作成: 2026-12-17
状態: 案A「Rust + Smithay」を2026-12-17に決定。名前は Gauge OS（CONCEPT.md）。
Phase 0スパイク実施済み（下記「Phase 0 結果」）。次はVMでのネスト実行確認と
udevバックエンド

## 0. 結論（推奨構成）

「1からオリジナル」を、WaylandプロトコルやDRMドライバまで自作することとは定義しない。
核になるコンポジタとシェル（バー／ランチャー／概要画面）を自作し、その下の
カーネル・Mesa・libinput・PipeWireなどは既存の土台を使う。これが現実的で、
個性を出せる部分に労力を集中できる。

推奨は次の2案のどちらか。目的で選ぶ。

| 案 | 構成 | 向いている目的 |
|---|---|---|
| A（推奨・長期） | Rust + Smithay でコンポジタ自作、シェルは別プロセス | 長く育てる、安全性、独自のウィンドウ操作を作り込む |
| B（最速で実用） | C + wlroots でコンポジタ自作、シェルは別プロセス | 早く日常使いできる互換性を得る、既存ツール（grim、xdg-desktop-portal-wlr等）をそのまま使う |

どちらでも「デスクトップ環境」としての構成（セッション、シェル、通知、設定、
ポータル、IME、音、ネットワーク等）はほぼ共通。違いはコンポジタ基盤だけ。

Qt Wayland Compositor + QML は見た目を作る速度は最速だが、後述の理由で
汎用デスクトップの本命にはしない。Weston/libweston はキオスク・組み込み寄り。
libwayland だけでゼロから書くのは、DRM/KMS・GBM/EGL・libinput・xkb・
linux-dmabuf・同期まわりを全部自前で抱えることになり、非推奨。

## 1. 前提と未確定事項

- ベース: Ubuntu Server（LTS想定。26.04 LTSなら wlroots は 0.19.2 系が
  apt にある。24.04 LTS は 0.17.1 系で古い）。
- 実行環境: 動作確認は基本VM、完成したら最後に実機へ入れる（2026-12-17決定）。
  VMなら virtio-gpu（virgl）有効化が描画性能を左右する。VMの種類は未確認。
  実機移行時にGPU固有の問題が出る前提で、VMで通ったことと実機で未確認なことを
  分けて記録する。
- GPU: Intel/AMD（Mesa）は素直。NVIDIAはドライバとexplicit syncまわりで
  追加の注意がいる。最初は Intel/AMD か VM で固めるのが安全。
- 日本語入力は必須要件として扱う（fcitx5 + Mozc）。
- 最初から全部作らない。MVP → 日常使い → 個性の順に積む。

## 2. 全体アーキテクチャ

```
[ greetd + greeter ]            ログイン（PAM認証、セッション起動）
        |
[ session launcher ]            環境変数、systemd --user、D-Bus、graphical-session.target
        |
[ compositor ]  <-- 自作の核    DRM/KMS、libinput、ウィンドウ配置、描画、フォーカス
   |        \
   |         [ XWayland ]       X11アプリ互換
   |
   +-- layer-shell --> [ shell ]        バー、ランチャー、概要、壁紙（自作、別プロセス）
   +-- layer-shell --> [ notifications ] 通知（最初は mako 等、後で自作可）
   +-- ext-session-lock -> [ lock ]     ロック画面（最初は swaylock 等）
   +-- text-input/input-method -> [ fcitx5 ]  日本語入力
   +-- screencopy 等 --> [ xdg-desktop-portal ] 画面共有・ファイル選択
   |
[ system services ]  PipeWire/WirePlumber（音）、NetworkManager、BlueZ、
                     UPower、polkit、udisks2/gvfs、gnome-keyring 等
```

設計原則:

1. **コンポジタとシェルを分ける。** シェルが落ちてもウィンドウと作業は生き残り、
   シェルだけ再起動できる。バーやランチャーの見た目変更でコンポジタを
   再起動しなくて済む。接続は wlr-layer-shell（画面端への固定、排他領域）と、
   ウィンドウ一覧用の foreign-toplevel 系プロトコル、独自操作用の小さなIPC
   （Unixソケット + JSON か D-Bus）で行う。
2. **既存の標準に寄せる。** 設定は `~/.config/<name>/`、自動起動は XDG autostart、
   セッション定義は `/usr/share/wayland-sessions/*.desktop`、アプリ情報は
   `.desktop` ファイル。独自形式を増やすほど既存アプリとの摩擦が増える。
3. **systemd user session に統合する。** コンポジタ起動後に
   `WAYLAND_DISPLAY` 等を systemd --user と D-Bus activation environment に
   import し、`graphical-session.target` を上げる。ポータルや PipeWire が
   正しく起動する条件になる。
4. **プロトコルは必要順に足す。** 最初から全部実装しない（下記リスト参照）。

## 3. コンポジタ基盤の比較

### A. Smithay（Rust）

- Rust製コンポジタ用ライブラリ。COSMIC（Pop!_OS）と niri が実績。
  サンプルとして smallvil（最小）と anvil（機能多め）がある。
- 開発時は winit バックエンドで既存デスクトップの中にネストして動かせるので、
  実機のVTを奪わずに反復できる。実機では udev/DRM バックエンド。
- メモリ安全性、型で状態を守れる。Swift経験者には比較的入りやすい言語感。
- 注意: APIは安定保証がなく、リリース版（0.7.0, 2025-06）より master が
  大きく進んでいる。実プロジェクト（niri等）は git rev を固定して追従している。
  こちらも **rev固定 + 定期的な追従** を前提にする。
- text-input-v3 / input-method-v2 対応があり、fcitx5 が使える。
- 自分で書く量は wlroots より多い（プロトコルハンドラを trait 実装で足していく）。

### B. wlroots（C）

- Sway / labwc / Hyprland 等の土台。プロトコル実装の網羅と成熟度は最上位。
  scene graph、DRM/libinput/X11/Wayland/headless バックエンド、XWayland統合込み。
- tinywl という最小サンプル（約1000行）から始められる。
- grim（スクショ）、wf-recorder、xdg-desktop-portal-wlr、waybar 等の
  wlroots前提ツールがそのまま動く。画面共有まわりの手間が最小。
- 注意: Cなのでメモリ管理は自己責任。マイナーバージョンごとにAPIが壊れる。
  Ubuntu LTS の apt 版は古いことがある（24.04: 0.17.1、26.04: 0.19.2）ので、
  「apt版に固定」か「wlrootsを自前ビルドして同梱」かを最初に決める。
  自前ビルド同梱が将来の追従コストを下げやすい。

### C. Qt Wayland Compositor + QML

- QMLでシェルとウィンドウ表示を一体で書ける。アニメーションや見た目の
  作り込みは最速。SwiftUI的な宣言的UIに近い感覚。
- 弱点: 汎用デスクトップに必要な wlr系プロトコル（layer-shellサーバ側、
  foreign-toplevel、screencopy、gamma、output管理等）のカバーが薄く、
  既存シェル部品やポータルとの連携で詰まりやすい。ライセンスは GPLv3 か商用。
- 「見た目が主役の専用機・キオスク・実験作」なら有力。日常用DEの本命にはしない。

### D. その他

- Weston/libweston: Wayland公式リファレンス。キオスクや車載寄りで、
  デスクトップ向けエコシステム連携は弱い。
- Mir（Canonical）: Ubuntu親和性はあるが、事例と部品の厚みは wlroots/Smithay に劣る。
- libwayland のみでゼロから: 学習目的以外では非推奨。描画・入力・同期の
  低レベル問題に数か月単位で吸われる。

## 4. シェル（見た目と操作）の技術選定

シェルは layer-shell クライアントとして別プロセスで作る。候補:

| 候補 | 特徴 |
|---|---|
| Rust + iced（+ layer-shell対応クレート） | コンポジタ案Aと言語統一。COSMICの libcosmic も iced 系。独自描画で個性を出しやすい |
| GTK4 + gtk4-layer-shell | ウィジェットとCSSが成熟。設定画面やファイル選択との見た目統一が楽。C/Rust（gtk4-rs）どちらでも |
| Qt Quick / QML（クライアントとして） | アニメーション最強。ただしコンポジタとは別プロセスの通常クライアントとして使う |
| Slint | 軽量で宣言的。layer-shell統合は自前確認が必要 |

推奨: 案Aなら **Rust + iced**、案Bなら **GTK4** か **Rust + iced**。
最初はバー（時計・ワークスペース・音量・ネットワーク）とランチャーだけ。
通知・壁紙・ロックは既存品（mako、swaybg、swaylock等）で代替し、後で置き換える。

## 5. 必要なWaylandプロトコル（優先順）

MVP必須:
- wl_compositor / wl_shm / wl_seat / wl_output / wl_data_device（クリップボード・D&D）
- xdg-shell（通常ウィンドウ）、linux-dmabuf（GPUバッファ共有）
- xdg-decoration（タイトルバーを誰が描くか）、xdg-activation（フォーカス要求）
- wlr-layer-shell（バー・ランチャー・壁紙・通知）
- text-input-v3 + input-method-v2（fcitx5 / 日本語入力）
- fractional-scale / viewporter（HiDPI）、cursor-shape

日常使いで必要:
- foreign-toplevel 系（タスクバー／概要画面のウィンドウ一覧）
- ext-session-lock + ext-idle-notify（ロック・自動消灯）
- wlr-screencopy か ext-image-copy-capture（スクショ・画面共有 → ポータル）
- output管理系（解像度・配置・夜間モード gamma）
- primary-selection、data-control（クリップボード履歴）
- pointer-constraints / relative-pointer（ゲーム・マウス操作）
- tablet、touch は用途次第

## 6. Ubuntu Server側に追加する土台

- 描画・入力: Mesa（libgl1-mesa-dri、mesa-vulkan-drivers）、libinput、libseat/seatd
  （または systemd-logind 経由）、xkbcommon、フォント（Noto CJK等）、アイコンテーマ
- セッション: greetd（+ tuigreet か自作greeter）、dbus-user-session、polkit
- 音: PipeWire + WirePlumber（+ pipewire-pulse）
- ネットワーク/Bluetooth/電源: NetworkManager、BlueZ、UPower、power-profiles-daemon
- デスクトップ連携: xdg-desktop-portal（+ wlr/gtk バックエンド）、
  xdg-user-dirs、udisks2、gvfs、gnome-keyring（秘密情報）
- 互換: XWayland
- 日本語: fcitx5 + fcitx5-mozc、環境変数（GTK_IM_MODULE 等の要否は構成で調整）
- 基本アプリ: ターミナル（foot等）、ファイルマネージャ、ブラウザは後から

注意: Ubuntu Server は netplan/systemd-networkd 前提のことがある。
NetworkManager を入れる場合は競合しないよう管理範囲を決める。

## 7. 開発の進め方（フェーズ）

- **Phase 0: スパイク（数日）**
  VM（virtio-gpu）かネスト環境で、選んだ基盤のサンプル（smallvil / tinywl）を
  起動し、ターミナルが開くところまで確認。ここで案A/Bを最終決定する。
- **Phase 1: MVPコンポジタ**
  ウィンドウ表示・移動・リサイズ・最大化・閉じる、フォーカス、キー操作、
  ワークスペース、マルチモニタ最低限、XWayland、fcitx5で日本語入力。
  バーは最小（時計とワークスペース表示）、ランチャーは既存品でも可。
- **Phase 2: 日常使い**
  自作シェル（バー・ランチャー・概要）、通知、ロック、スクショ、画面共有
  （ポータル）、音量・輝度・ネットワーク表示、設定ファイル、自動起動、
  greetdからログインしてセッションが立ち上がる一式。
- **Phase 3: 個性**
  ここで初めて「ちょっと変わった操作感」を入れる。例: スクロール型タイル、
  空間キャンバス、ジェスチャ、独自アニメーション、テーマ。
  基盤が安定してからでないと、個性とバグの切り分けができなくなる。
- **Phase 4: 配布**
  .deb 化（またはPPA）、セッションファイル、設定のデフォルト、
  アップデート時の基盤追従手順。

テスト方針:
- ビルドは GitHub Actions（ubuntu-24.04 ランナー）でも行い、バイナリを
  アーティファクトとして配る。ホストが低スペック（4コア/8GB）でも
  ゲストVMでは実行だけすればよい形にする。24.04でビルドしたバイナリは
  26.04でも通常動く。pushは都度西村さんの承認を得る。
- ネスト（winit / Waylandバックエンド）と headless で自動テスト・CIビルド。
- 実機確認はVT切り替えで。落ちても別VTから戻れる状態を保つ。
- コンポジタが落ちると全アプリが道連れになるため、クラッシュ時の
  ログ取得と、シェル分離による被害限定を最初から入れる。

## 8. 主なリスク

- 基盤APIの破壊的変更（Smithay / wlroots 共通）→ バージョン固定と追従の定例化。
- NVIDIA + Wayland の相性 → 対応GPUを明示し、最初は Intel/AMD/VM で固める。
- 日本語入力・画面共有・ファイル選択など「地味だが必須」の連携 →
  Phase 1〜2 の受け入れ条件に入れ、後回しにしない。
- スコープ膨張（設定画面、独自アプリ群）→ 既存品で代替し、自作は
  コンポジタとシェルの核に絞る。

## 9. 次に決めること

1. 案A（Rust + Smithay）か案B（C + wlroots）か。迷うなら Phase 0 で両方の
   サンプルを触ってから決める。
2. 実行環境: 実機（GPU種別）／VM（何の上か）／リモートサーバ。
3. ウィンドウ操作の方向: フローティング中心か、タイル中心か、混在か。
4. 名前。セッション名・設定ディレクトリ・リポジトリ名に効くので早めに。

## Phase 0 結果（2026-12-17）

- コンポジタ `gauge-comp` を `compositor/` に作成。Smithay smallvil（MIT）を土台に、
  winitバックエンドでネスト起動する骨格。xdg-shellウィンドウの表示・移動・
  リサイズ・フォーカス、Super+Returnでターミナル起動、Super+Shift+Qで終了、
  `~/.config/gauge/config.toml` の設定スタブ（terminal / default_layout）入り。
  レイアウトは `LayoutMode` enum でプロパティ化（混在・選べることの原則）。
- Smithay は git rev `82b88fd40dfe0c15bf2823d20964082911909d1c`
  （2026-12-16 master）に固定。crates.io 0.7.0 は古く、smallvil が master 前提のため。
  依存全体は Cargo.lock で固定。Rust stable 1.100.1 で確認。
- 開発VM（Ubuntu 24.04.5 LTS）で `cargo check` / `cargo build` 成功（警告なし）。
  libdisplay-info-dev は noble に存在（0.1.1）。ビルド依存の一覧は
  `compositor/README.md`。
- 未確認: VM内での実描画・入力（開発VMにディスプレイ/GPUなし）、
  Ubuntu 26.04 での apt パッケージ名、実機GPU。
- バイナリは glibc 2.39（24.04）ビルドで、24.04以降の x86_64 Ubuntu で
  動く見込み。低スペックVM（2vCPU/4GB）ではゲスト内コンパイルを避けて
  ビルド済みバイナリを持ち込む運用も可能（詳細は README）。

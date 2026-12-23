# gauge-comp — Gauge OS コンポジタ

**Gauge OS**（鉄道コンセプトのオリジナルデスクトップ環境）のコンポジタ。
名前の由来と命名対応表は [`../CONCEPT.md`](../CONCEPT.md)、全体設計は
[`../DESIGN.md`](../DESIGN.md) を参照。

- セッション名: Gauge OS（将来 `gauge.desktop`）
- コンポジタ: `gauge-comp`（このクレート）／シェル: 別プロセス
  （当面は同一バイナリの `gauge-comp shell` サブコマンド。配布を単一
  アーティファクトに保つため）
- 設定ディレクトリ: `~/.config/gauge/`（`config.toml`）
- 環境変数: `XDG_CURRENT_DESKTOP=Gauge`、`XDG_SESSION_DESKTOP=gauge`、`XDG_SESSION_TYPE=wayland`（起動時に子プロセスへ設定。udev では systemd --user / D-Bus activation へも export）

## 現在の状態（Phase 1 完了、Phase 2 進行中、2026-12-17）

Smithay のサンプルコンポジタ **smallvil** と **anvil**（MIT、
`LICENSE-smithay.txt` 参照）を土台にした骨格。Phase 0（winit ネスト）は
QEMU VM の sway 内で foot 表示まで実地確認済み。Phase 1 の第一歩として
udev/DRM バックエンドを実装し、VM で TTY 直接起動・foot 表示・キー入力・
カーソル正常まで実地確認済み。続いて番線（ワークスペース）と
混在レイアウトの基礎を実装し、VM で実地確認済み。さらに layer-shell
対応と最小の発車標バーを実装し、VM で実地確認済み。続いて日本語入力
（text-input-v3 + input-method-v2 + virtual-keyboard-v1、fcitx5 自動起動）
を実装し、VM で実地確認済み。さらに XWayland（X11 アプリ互換）を
実装し、VM で実地確認済み（xterm で日本語入力・クリップボード連携）。
これで Phase 1（MVP コンポジタ）は完了。Phase 2 の最初として
ランチャー（発車）を実装し、VM で実地確認済み。続いて
スクリーンショット（組み込み撮影＋wlr-screencopy）を実装した
（VM 実地確認はこれから）。さらにオーバービュー（編成表）を
先行実装した（こちらも VM 実地確認はこれから）。さらに通知
（車内放送）をローカルで先行実装した（未push、VM 実地確認は
これから）。

できること:

- **バックエンド選択**: `--backend auto|winit|udev`（デフォルト `auto`）。
  `auto` はホストセッションがあれば（`WAYLAND_DISPLAY` / `DISPLAY` 設定時）
  winit ネスト、無ければ udev/DRM。設定ファイルの `backend` でも選べ、
  CLI が優先。つまり TTY で素の `gauge-comp` と打てば DRM バックエンド、
  sway の中で打てばネストになる
- winit バックエンド: 既存の Wayland/X11 セッションの中にネストして起動
- udev バックエンド: libseat セッション + DRM/KMS + GBM/EGL（GLES）+
  libinput。TTY から直接起動し、単一出力（まず virtio-gpu 前提）に表示。
  カーソルは DRM カーソルプレーンを使わずソフトウェア描画
  （virtio-gpu でカーソルが逆さまになる問題の回避）。直接スキャンアウトは
  使わず全画面コンポジット。`Ctrl+Alt+F1..F12` で VT 切替
  （libseat の pause/activate で libinput と DRM を suspend/resume）
- xdg-shell ウィンドウの表示、移動・リサイズ（グラブ）、クリックでフォーカス、
  新規ウィンドウへの自動フォーカス
- クリップボード／D&D（data-device）、ポップアップ
- `Super+Return`: ターミナル起動（設定 `terminal` → `$TERMINAL` → foot → weston-terminal）
- `Super+Shift+Q`: コンポジタ終了（udev では TTY に戻る）
- **番線（ワークスペース）**: デフォルト9番線（設定 `workspaces = N`、
  1..=16 にクランプ）。表示・入力対象は現在の番線のウィンドウのみ
  - `Super+1`..`Super+9`（`Super+0` は10番線）: 転線（番線切替）。
    切替先で最後にフォーカスしていたウィンドウへフォーカス
  - `Super+Shift+1`..`Super+Shift+9`: 入換（フォーカス中ウィンドウを
    その番線へ移動。表示は現在の番線のまま）
  - 新規ウィンドウは現在の番線に開く
- **混在レイアウト**: 番線ごとに `LayoutMode` を持ち、初期値は設定
  `default_layout`。`Super+T` で現在の番線を
  普通（フローティング）→ 編成（タイル）→ 連結 → 特急（全画面）→ 普通 と循環
  （設定 `layout_cycle_key = false` で無効化、`formation_in_cycle = false`
  で連結を飛ばせる）
  - 編成（タイル）: ウィンドウを出力全体に隙間なく等分割配置
    （行分割、縦横はウィンドウ数とアスペクトで決定）。
    開閉・入換・モード切替で再配置。タイル中はドラッグ移動・
    リサイズ要求を無視する（普通に戻せば自由に動かせる）
  - 連結（編成レイアウト）: ウィンドウを車両のように横一列に連結し、
    各車両は画面幅の `formation_width_ratio`（既定0.5）×全高。
    画面幅を超えたら横スクロールし、`Super+←→` のフォーカス移動
    （設定 `formation_focus_key`）・新規追加（末尾に増結）・クリック・
    編成表選択に追従する。閉じたら詰まる。ドラッグ移動・リサイズは無視
  - 特急（全画面）: フォーカス中ウィンドウ（無ければ最前面）を
    出力全体に表示し xdg-shell の fullscreen 状態を通知。他は隠す。
    クライアントからの fullscreen 要求でもその番線が特急になる
  - 普通へ戻ると、タイル／全画面前の位置・サイズに復帰する
    （タイル中に開いたウィンドウはタイル時のサイズが初期値）
  - アニメーション（動き）: 連結スクロールはイージング
    （ease-out cubic）で滑らかに動き、転線時は進行方向から
    スライドインし、レイアウト切替・ウィンドウ開閉では位置
    だけを補間する（サイズは即時適用）。設定
    `animations = false` または `animation_ms = 0`（既定220、
    0..=1000）で即時切替に戻せる。両バックエンドが毎フレーム
    呼ぶ refresh で進めるため追加タイマーは無く、アニメーション
    中以外は何もしない。運転台でも変更できる（再起動後反映）
- **layer-shell**（wlr-layer-shell）: background/bottom/top/overlay の
  順序、anchor、margin、exclusive zone を尊重する。タイル（編成）・
  全画面（特急）の配置領域は exclusive zone を除いた範囲になる。
  keyboard interactivity は none（フォーカスを奪わない）/ exclusive
  （top・overlay のみ、生きている間キーボードフォーカスを保持）/
  on-demand（クリックでフォーカス）に対応。出力リサイズ時に再配置
- **発車標バー**（シェル）: コンポジタ起動時に子プロセスとして自動起動
  （`gauge-comp shell`。落ちてもコンポジタは継続し、再起動はしない）。
  黒地にLED橙で、番線番号1..N（現在を強調、ウィンドウのある番線に
  ドット）、現在の番線のレイアウト記号（□普通／田編成／▭▭連結／■特急）、
  時計（HH:MM）を内蔵ビットマップで描画。フォントファイル不要
  - 状態受け渡しは当面 `$XDG_RUNTIME_DIR/gauge/state.json`
    （コンポジタが転線・入換・モード切替・ウィンドウ開閉時に書き、
    シェルがポーリングで読む）。将来プロトコル化する
- **日本語入力**（fcitx5 + Mozc）: text-input-v3（アプリ側）と
  input-method-v2（fcitx5側）に対応し、候補ウィンドウ（input popup
  surface）はテキストカーソル矩形の位置に表示される（両バックエンド共通の
  ウィンドウ描画経路に乗る）。fcitx5 が処理しなかったキーは
  virtual-keyboard-v1 経由でフォーカス中アプリへ転送される
  （キーボードグラブをバイパスするのでループしない）
  - コンポジタのキーバインド（Super+Return / Super+数字 / Super+T /
    Super+Shift+Q / VT切替）は、キーが fcitx5 のグラブへ渡る前に
    判定されるので、IME 有効中でも優先される
  - フォーカス移動・転線（番線切替）では text-input の enter/leave と
    input-method の activate/deactivate が追従する
  - fcitx5 はコンポジタ起動時に子プロセスとして自動起動する
    （落ちてもコンポジタは継続し、再起動はしない。コンポジタ終了時に
    SIGTERM で止める）。fcitx5 が入っていない環境では警告ログのみで
    正常起動する。設定 `input_method = false` で無効化、
    `input_method_command` でコマンド差し替え（空白区切り、クォート非対応）
  - 子プロセスへ渡す環境変数は `XMODIFIERS=@im=fcitx` のみ（既に設定
    されていれば尊重する）。Wayland ネイティブのアプリ（foot、GTK4、Qt）
    は text-input-v3 で直接つながるため環境変数は不要で、
    `GTK_IM_MODULE` / `QT_IM_MODULE` を強制すると旧来の IM モジュール
    経由になってしまうので設定しない。`XMODIFIERS` は X11/XWayland
    アプリ向け
  - ゲスト側のパッケージと fcitx5 初期設定は
    [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §8 参照
- **XWayland**（X11 アプリ互換）: コンポジタ起動時に XWayland を
  子プロセスとして起動し、空いている X ディスプレイ番号を選んで
  `DISPLAY=:<n>` を子プロセス（シェル、fcitx5、ターミナル）へ渡す。
  X11 ウィンドウは xdg-shell ウィンドウと同じく現在の番線に開き、
  普通／編成／特急のレイアウト、転線・入換、フォーカス、ドラッグ
  移動・リサイズ（普通モード時）に統合される。fullscreen /
  maximize 要求、override-redirect ウィンドウ（メニュー等。クライアント
  指定位置に最前面で表示し、レイアウトとフォーカスの対象外）にも対応
  - クリップボードとプライマリセレクションは Wayland ⇄ X11 双方向に
    連携する（primary-selection プロトコルも追加）。X11 側の
    セレクション読み取りは X11 ウィンドウにフォーカスがある時だけ許可
  - 設定 `xwayland = false` で無効化できる。`Xwayland` バイナリが
    無い環境では警告ログのみで正常起動し、`DISPLAY` は消す
    （ネスト実行時にホストセッションの X サーバーへ子プロセスが
    つながらないようにするため。無効化時も同様）。XWayland が
    落ちてもコンポジタは継続し、再起動はしない
  - Smithay の `xwayland` feature は純 Rust 依存（x11rb 等）なので、
    ビルド時のシステムライブラリ追加は不要（CI の apt 依存は従来通り）。
    ゲスト側は実行時に `xwayland` パッケージが必要
    （手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §9）
  - XWayland 起動後、`~/.Xresources` があれば
    `xrdb -merge ~/.Xresources` を自動実行する（xterm の全角フォント
    指定等を毎回手で読み込まなくて済むように。設定
    `xresources = false` で無効化可。`xrdb` が無い環境では警告ログ
    のみ。ゲスト側は `x11-xserver-utils` パッケージ）
- **ランチャー（発車）**: `Super+D` で発車標風オーバーレイ
  （overlay レイヤー、exclusive キーボードフォーカス）を開閉する。
  黒地・LED橙のパネルに検索欄とアプリ一覧（最大10件、選択行を強調、
  右に Comment）を表示する。文字入力で絞り込み（名前・Exec・Comment
  への部分一致、大小文字無視、前方一致を優先）、Backspace、
  上下キー／Ctrl+N・Ctrl+P／Tab で選択、Enter で起動して閉じる、
  Esc で閉じる。マウスでもホバー選択・クリック起動・パネル外
  クリックで閉じることができる。キーリピート対応
  - アプリ一覧は開くたびに `$XDG_DATA_HOME/applications` と
    `$XDG_DATA_DIRS/applications` の `.desktop` を再走査する
    （`Name[ja]` 優先、`Type=Application` のみ、`NoDisplay` / `Hidden` /
    `OnlyShowIn` / `NotShowIn` / `TryExec` を尊重、ID 重複は優先度順）。
    Exec のフィールドコード（`%f` `%u` 等）は除去し、
    `Terminal=true` は設定 `terminal` のターミナル経由で起動する。
    `.desktop` が1つも無い最小構成では、PATH 上の既知コマンド
    （foot / xterm / xclock / weston-terminal）を代わりに出す
  - テキスト描画はシステムフォント（IPAexGothic / Noto CJK / DejaVu 等を
    既知パス＋フォントツリー検索で探す。`$GAUGE_FONT` で上書き可）を
    fontdue（純 Rust、CI の apt 依存追加なし）でラスタライズする。
    フォントが無ければ内蔵ビットマップにフォールバックする
    （日本語は□表示になる）
  - Super+D はコンポジタが state.json の `launcher_toggle` カウンタを
    増やしてシェルへ伝える（将来プロトコル化する前提の暫定方式）。
    設定 `launcher_key = false` で無効化できる。転線すると
    ランチャーは閉じる。検索の日本語入力（IME）は未対応で、
    英字検索のみ（将来課題）
  - ゲスト側の確認手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §10
- **スクリーンショット**: `PrintScreen` または `Super+Shift+S` で
  現在の番線全体（ウィンドウ＋発車標バー等の layer-shell 面。
  カーソルは含めない）を PNG で `~/Pictures/gauge-YYYYMMDD-HHMMSS.png`
  に保存する（ディレクトリは無ければ作成。同秒の撮影は `-1` 等の
  接尾辞で上書き回避）。両バックエンド対応（オフスクリーンに
  再描画して読み戻す）。設定 `screenshot_key = false` でキー無効化、
  `screenshot_dir = "..."` で保存先変更（`~/` 展開可）
  - **wlr-screencopy-unstable-v1** にも対応し、grim 等の外部ツール
    からも撮影できる（`grim`、`grim -g "x,y wxh"` の範囲指定可）。
    Smithay 固定 rev に screencopy ハンドラが無いため、
    wayland-protocols-wlr のサーバーバインディングで直接実装した。
    wl_shm（Xrgb8888）に加え、linux-dmabuf グローバルが有効で
    設定 `portal` が on のときは v3 の `linux_dmabuf` イベントで
    dmabuf バッファ（Xrgb8888・linear のみ）も受け付ける
    （xdg-desktop-portal-wlr の画面共有経路。grim は shm を使う）。
    `overlay_cursor` は受け付けるがカーソルは
    合成しない。`copy_with_damage` は次フレームで全体を damage と
    して返す簡易対応
  - PNG エンコードは `png` クレート（純 Rust、CI の apt 依存追加なし）
  - ゲスト側の確認手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §11
- **オーバービュー（編成表）**: `Super+O` で発車標風オーバーレイ
  （overlay レイヤー、exclusive キーボードフォーカス）を開閉する。
  全番線の見出し（番線番号・普通/編成/特急・両数、現在の番線に
  「▶ 現在」）と、その下に号車ごとのウィンドウ行（タイトル、
  右に app_id、フォーカス中は「● フォーカス中」）を一覧表示する。
  空の番線は「（空車）」行で表示され、選ぶとその番線へ転線する。
  上下キー／Tab・Shift+Tab／Ctrl+N・Ctrl+P で選択（見出しは飛ばし、
  端で回る）、左右キーで番線単位に移動、Enter で選んだウィンドウの
  番線へ転線してフォーカス（特急モードの番線ではそのウィンドウを
  全画面対象にする）、Esc / Super+O で閉じる。マウスでもホバー選択・
  クリック決定・パネル外クリックで閉じることができる。
  キーリピート対応。初期選択はフォーカス中のウィンドウ
  - ランチャーとは同時表示しない（片方を開くともう片方は閉じる）。
    転線（Super+数字）でも閉じる。開いている間にタイトル変更や
    ウィンドウ開閉があれば一覧は追従し、選択は同じウィンドウに残る
  - ウィンドウ一覧は state.json の各番線 `windows`
    （`id` / `title` / `app_id` / `focused`）で渡す。タイトルは
    xdg-shell の title/app_id、X11 は WM_NAME/WM_CLASS（無ければ
    instance）から取る。文字列は JSON エスケープして渡し、
    引用符・改行・日本語を含むタイトルでも壊れない。
    タイトル変更は毎フレームの state 比較で拾うほか、xdg-shell の
    `title_changed` / `app_id_changed`、X11 の `property_notify`
    でも即時 publish する
  - 選択結果はシェルが `$XDG_RUNTIME_DIR/gauge/command.json` に
    `{"seq":...,"action":"focus_window","workspace":N,"window_id":M}`
    （空番線は `"switch_workspace"`）を原子的に書き、コンポジタが
    毎フレーム確認して実行する。`seq` は単調増加（Unix ナノ秒）で、
    コンポジタは実行済み seq 以下を無視し、起動時に既存ファイルの
    seq を記録するので、古いコマンドが再実行されることはない。
    ウィンドウは ID で全番線から引き直すので、入換・クローズ済みでも
    安全（無ければログのみ）。Super+O 自体はランチャーと同じく
    state.json の `overview_toggle` カウンタで伝える。
    設定 `overview_key = false` で無効化できる
  - ゲスト側の確認手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §12
- **運転台（設定画面）**: `Super+,`（カンマ）でオーバーレイ
  （overlay レイヤー、exclusive キーボードフォーカス）を開閉する。
  安全に編集できる26項目（塗装テーマ、発車標バーの位置/高さ/
  インジケーター、車内放送、番線数、初期レイアウト、バックエンド、
  各種キー・機能のON/OFF）を日本語ラベル＋キー名＋現在値で一覧表示し、
  上下/Tab・Ctrl+N/P・マウスホバーで選択、←→/Enter・値エリアの
  クリックで変更する。変更はその場で
  `~/.config/gauge/config.toml` へ保存される（既存行を置換して
  行末コメントは保持、無ければ追記、他の行はそのまま。書き込みは
  一時ファイル＋rename）。塗装テーマはシェル（バー・ランチャー・
  編成表・車内放送・運転台）に即時反映され、それ以外は再起動後に
  反映される旨を画面下部に表示する。コマンド/パス系キー
  （`terminal`、`shell_command`、`input_method_command`、
  `screenshot_dir`、`lock_command`）は運転台では編集できず、
  ファイルを直接編集する。開くたびに設定ファイルを読み直すので
  手編集も反映される。ランチャー・編成表とは同時表示せず、
  転線でも閉じる。Esc / Super+, / パネル外クリックで閉じる。
  Super+, は state.json の `settings_toggle` カウンタで伝える。
  設定 `settings_key = false` で無効化できる（運転台自身でも
  OFFにできるが、その場合はファイル編集で戻す）
  - ゲスト側の確認手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §20
- **通知（車内放送）**: シェルが `org.freedesktop.Notifications`
  D-Bus サービス（`Notify` / `CloseNotification` /
  `GetCapabilities` / `GetServerInformation` /
  `NotificationClosed` シグナル）を受け、画面右上（バーの下）に
  黒地・LED橙のカードを最大4件スタック表示する。5件目以降は
  キューで待ち「ほか N件 待機中」を出し、空きが出たら繰り上がる
  （表示時間のカウントは表示開始から）。urgency で色分け
  （low は暗め、critical は赤枠＋「緊急」）、`expire_timeout` は
  -1 でデフォルト5秒・0 で常時表示・正の値はそのミリ秒、
  下端のバーで残り時間を表示する。クリックで閉じる。
  `replaces_id` は同じ位置で書き換え（未知の ID は新規扱い）。
  本文の HTML タグは除去して表示する（`body-markup` は広告しない。
  アクション・アイコンは受け取って無視し、`actions` も広告しない）
  - カードは overlay レイヤーで特急（全画面）の上にも出るが、
    keyboard interactivity は none なので、ランチャー／編成表や
    フォーカス中ウィンドウの操作を奪わない。サーフェスは
    カードの大きさちょうどなので、カード外のクリックは下へ届く
  - D-Bus は zbus（純 Rust、blocking API）で、CI の apt 依存追加は
    なし。名前取得は `DoNotQueue` のみで明示的に行い、他デーモンが
    既に `org.freedesktop.Notifications` を持つ場合や
    セッションバスに届かない場合は警告ログのみでシェルは継続する
    （名前を奪わない）。設定 `notifications = false` で無効化できる。
    外部シェル（`shell_command`）に差し替えた場合は車内放送も
    そのシェルの担当になる
  - ゲスト側の確認手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §13
- **ロック（入庫）**: Super+L で ext-session-lock 対応の
  swaylock を黒地・LED橙で起動。ロック中は通常ウィンドウ・
  バー・通知を出さず入力もロック画面だけへ渡し、終了・撮影・
  転線等のキーバインドと screencopy を無効化する。設定
  `lock_key = false` / `lock_command` で選択可（手順は
  [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §14）
- **自動起動（出庫）**: XDG autostart 対応。起動時に
  `~/.config/autostart` と `/etc/xdg/autostart` の .desktop を
  実行する（同名はユーザー側優先、`Hidden=true` で無効化可。
  `OnlyShowIn` / `NotShowIn` は Gauge で判定、`TryExec` /
  `Terminal` / `X-GNOME-Autostart-enabled` / `-Delay` 対応、
  `NoDisplay=true` では止めない）。コンポジタ起動済みの
  入力メソッド（fcitx5）のエントリは二重起動しない。
  設定 `autostart = false` で無効化できる（手順は
  [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §15）
- **音量・輝度・ネットワーク表示＋メディアキー**: 発車標バーの
  時計左に `VOL 65%` / `BRI 80%` / `NET 192.168.122.26` を
  LED橙で表示する（ミュート・切断は暗く表示）。音量は
  `wpctl get-volume`（WirePlumber）→ `pactl`（PulseAudio）の順で
  読み、輝度は `/sys/class/backlight`、ネットワークは
  `/sys/class/net` の operstate と IPv4 アドレス。取れない項目は
  隠れる（音声サーバーやバックライトの無いVMではネットワーク
  だけ出る）。シェルが別スレッドで1.5秒ごとにポーリングする。
  音量・輝度キー（XF86AudioRaise/Lower/Mute、
  XF86MonBrightnessUp/Down）はコンポジタが処理し、5%刻みで
  wpctl/pactl、brightnessctl（無ければ sysfs 書込を試行）で
  変更する。入庫（ロック）中もメディアキーは有効。設定
  `bar_indicators = false` で表示を、`media_keys = false` で
  キー処理を無効化できる（手順は
  [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §16）。ゲスト側は
  音量に wireplumber（wpctl）か pulseaudio-utils（pactl）、
  輝度に brightnessctl があると確実（無くても表示の一部は出る）
- **画面共有（portal）**: xdg-desktop-portal +
  xdg-desktop-portal-wlr + PipeWire 経由で Firefox / Chromium /
  OBS がモニタ全体を共有できる配線。コンポジタ側は
  linux-dmabuf-v1 グローバル（linear modifier のみ広告、
  dmabuf feedback 付き。両バックエンド。レンダラが implicit
  modifier（`Modifier::Invalid`）しか報告しない fourcc は
  linear 版を合成して広告する——virtio-gpu/Mesa で dmabuf
  グローバル自体が出ず portal-wlr が落ちる対策。linear も
  implicit も無ければ作らず shm のみ）、screencopy の dmabuf
  バッファ書き込み、セッション環境変数の systemd --user /
  D-Bus activation への export＋graphical-session.target 起動＋
  portal サービスの reset-failed／再起動（古い環境や `failed`
  状態の portal を残さない。udev のみ。ネスト時はホスト
  セッションを汚さないため export も再起動もしない。
  終了時に解除）を行う。起動ログにレンダラ報告と広告
  フォーマットの要約（`renderer dmabuf formats:`）を出す。
  ゲスト側のパッケージ
  （xdg-desktop-portal / -wlr / pipewire / wireplumber）と
  設定（`gauge-portals.conf` で ScreenCast/Screenshot → wlr、
  wlr バックエンドは `chooser_type=none`）はリポジトリ直下の
  `guest-portal-setup.sh` が冪等に用意する。モニタ全体のみで
  カーソルは写らず、入庫中は共有にも一切渡さない。
  ウィンドウ単位共有は未対応（ext-image-copy-capture と
  新しい portal-wlr が必要）。設定 `portal = false` で
  export と screencopy の dmabuf 提供を止められる
  （grim の shm 撮影とクライアントの dmabuf バッファは残る）。
  セッションファイル等のテンプレートは `../session/`
  （手順は [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §17）
- `-c <cmd> [args...]`: 起動時に任意のクライアントを1つ起動（省略時はターミナル）
- 設定スタブ: `~/.config/gauge/config.toml` の `terminal`、`default_layout`
  （`floating` / `tiling` / `formation` / `fullscreen`）、`backend`、
  `formation_width_ratio` / `formation_in_cycle` / `formation_focus_key`、`animations` / `animation_ms`
  （`auto` / `winit` / `udev`）、`workspaces`（番線数、デフォルト9）、
  `layout_cycle_key`（Super+T の有効/無効、デフォルト有効）、
  `shell`（バーの自動起動、デフォルト有効）、`shell_command`
  （外部シェルへの差し替え。空白区切りで分割、クォート非対応）、
  `bar_height`（デフォルト32、16..=128にクランプ）、
  `bar_position`（`top` / `bottom`、デフォルト `top`）、
  `input_method`（fcitx5 の自動起動、デフォルト有効）、
  `input_method_command`（デフォルト `"fcitx5"`）、
  `xwayland`（XWayland の自動起動、デフォルト有効）、
  `launcher_key`（Super+D ランチャー、デフォルト有効）、
  `overview_key`（Super+O オーバービュー、デフォルト有効）、
  `screenshot_key`（PrintScreen / Super+Shift+S、デフォルト有効）、
  `screenshot_dir`（保存先、デフォルト `~/Pictures`）、
  `xresources`（xrdb 自動実行、デフォルト有効）、
  `notifications`（車内放送 D-Bus サービス、デフォルト有効）、
  `lock_key`（Super+L ロック、デフォルト有効）、
  `lock_command`（デフォルトは swaylock 黒地・LED橙）、
  `autostart`（XDG autostart、デフォルト有効）、
  `bar_indicators`（音量・輝度・ネットワーク表示、デフォルト有効）、
  `media_keys`（音量・輝度キー処理、デフォルト有効）、
  `portal`（画面共有連携、デフォルト有効）、
  `theme`（塗装テーマ、デフォルト `led`）、
  `settings_key`（Super+, 運転台、デフォルト有効）を読む。
  ファイルが無くてもデフォルトで動く
- 環境変数 `GAUGE_DRM_DEVICE=/dev/dri/cardN` で GPU を明示指定できる
  （通常は libseat のシートから自動選択）

まだ無いもの: 複数出力・ホットプラグ再構成、
tiled modifier の dmabuf（linear のみ広告）、ウィンドウ単位の
画面共有、greetd 統合（セッションファイルは `../session/` に
テンプレートのみ）等のシェル拡充。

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

Smithay の feature: `backend_winit`、`backend_udev`、`backend_drm`、
`backend_gbm`、`backend_egl`、`backend_libinput`、`backend_session_libseat`、
`wayland_frontend`、`desktop`、`xwayland`（`default-features = false`）。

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
udev バックエンドのビルドには `libudev-dev` / `libinput-dev` / `libgbm-dev` /
`libseat-dev` / `libdrm-dev` が必要（GitHub Actions の apt 依存にも含まれている）。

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

udev バックエンド追加後のバイナリは `libgbm.so.1` / `libseat.so.1` /
`libinput.so.10` / `libudev.so.1` / `libdrm.so.2` / `libxkbcommon.so.0` に
動的リンクする（release 約13MB）。ゲスト側ランタイムパッケージは下記参照。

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

ゲスト側に必要な実行時パッケージ（ターミナル含む）:

```sh
sudo apt install -y --no-install-recommends foot fonts-dejavu-core \
  libseat1 libinput10 libgbm1 libdrm2 libegl1 \
  libwayland-client0 libwayland-egl1 libxkbcommon0
chmod +x gauge-comp
```

ネスト実行（sway の中）では追加で sway が必要。TTY 直接起動では sway は不要で、
libseat は logind バックエンドを使うため seatd のインストールも通常は不要
（Ubuntu Server の logind で足りる想定。未確認）。

## VMで試す

動作確認はVMが基本で、実機投入は完成後。VMの作り方は
[`../VM-SETUP.md`](../VM-SETUP.md)（QEMU/KVM + virtio-gpu 本命、VirtualBox 予備）、
手順チェックリストは [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md)。
ゲストは Ubuntu Server 24.04 LTS（CI と同じ版が一番確実）。

### TTYから直接起動（udev/DRM バックエンド）

VMコンソールのTTYでログインし（SSH越しでは起動できない）、
アーティファクトを置いた場所で:

```sh
chmod +x ~/gauge-comp
~/gauge-comp            # auto: TTYなので udev/DRM バックエンドになる
# 明示するなら: ~/gauge-comp --backend udev
```

- 画面全体が Gauge OS の画面になり、foot が開いてそのまま文字が打てるはず
- `Super+Return` でターミナル追加、`Super+Shift+Q` で終了してTTYに戻る
- `Ctrl+Alt+F2` 等で別VTへ切り替え、`Ctrl+Alt+F1`（起動したVT）で戻れるはず。
  固まらないことが確認ポイント
- マウスカーソルはソフトウェア描画なので、向きが正しいはず
  （逆さまなら記録してほしい。切り分け欄は VM-CHECKLIST.md）
- 起動に失敗したら、TTYに出たエラーメッセージをそのまま記録する。
  GPU選択がおかしい場合は `GAUGE_DRM_DEVICE=/dev/dri/card0 ~/gauge-comp`

### ネスト実行（winit バックエンド、従来通り）

sway の中のターミナルで:

```sh
~/gauge-comp            # auto: ホストセッションがあるので winit ネスト
# 明示するなら: ~/gauge-comp --backend winit
```

- gauge-comp のウィンドウ内が「Gauge OS の画面」。中で開いた foot が
  gauge-comp のクライアント。`Super+Return` / `Super+Shift+Q` は
  ホスト側セッションのキーバインドと衝突する場合がある
  （その場合はウィンドウを閉じるか Ctrl+C で終了）
- 任意クライアントで試す: `~/gauge-comp -c foot`
- VirtualBox で描画が黒画面・クラッシュする場合は `LIBGL_ALWAYS_SOFTWARE=1` を
  付けてソフトウェア描画に落とす（詳細は VM-SETUP.md）

### 番線・混在レイアウトを試す

TTY 直接起動でも sway ネストでも同じ操作（ネストでは Super キーが
ホスト側に取られる場合があるので、TTY 直接起動が確実）:

1. `Super+Return` を2回押して foot を2つ開く
2. `Super+T` で編成（タイル）: 2つが左右に隙間なく並ぶはず。
   もう1つ開くと再配置される。タイル中はドラッグで動かない
3. `Super+T` で特急（全画面）: フォーカス中の foot だけが画面全体に
4. `Super+T` で普通に戻る: 元の位置・サイズに復帰するはず
5. `Super+2` で2番線へ転線: 空の画面になる。`Super+Return` で foot を開く
6. `Super+1` で1番線へ戻る: 元のウィンドウが表示され、フォーカスも戻る
7. `Super+Shift+2` でフォーカス中ウィンドウを2番線へ入換:
   表示は1番線のまま、そのウィンドウだけ消える。`Super+2` で確認
8. 発車標バー: 画面上部に黒地・LED橙のバーが出て、番線番号（現在が
   強調、ウィンドウのある番線にドット）、レイアウト記号、時計が
   表示される。転線・Super+T で表示が追従する。編成・特急でも
   ウィンドウがバーの下に潜らない（exclusive zone）
9. 日本語入力: ゲストに fcitx5 + fcitx5-mozc + 日本語フォントを入れ、
   fcitx5 の初期設定をしてから起動する（手順は
   [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §8）。foot で Ctrl+Space
   を押して `nihongo` と打つと変換候補が出て、Space で変換、Enter で
   確定できるはず。IME 有効中でも Super+2 等の転線が効くこと
10. XWayland: ゲストに `xwayland` と確認用 X11 アプリ（x11-apps の
    xclock、xterm）を入れて起動する（手順は
    [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §9）。foot で
    `echo $DISPLAY` が `:<n>` を示し、`xclock &` で時計ウィンドウが
    現在の番線に開くはず。Super+T の編成・特急、Super+数字の転線にも
    X11 ウィンドウが追従すること
11. ランチャー（発車）: `Super+D` で発車標風オーバーレイが開き、
    アプリ一覧が表示されること。文字入力で絞り込み、上下キーで
    選択、Enter で起動、Esc で閉じること（手順は
    [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §10）
12. スクリーンショット: `PrintScreen` / `Super+Shift+S` で
    `~/Pictures/gauge-*.png` が保存され、上下反転や色化けなく
    バーとウィンドウが写ること。`grim` でも撮れること（手順は
    [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §11）
13. 通知（車内放送）: `notify-send` で右上にカードが出て約5秒で
    消えること、`-u critical -t 0` は赤枠で常時表示されクリックで
    閉じること、ランチャー表示中でも操作を奪わないこと
    （手順は VM-CHECKLIST.md §13）
14. オーバービュー（編成表）: ウィンドウを複数番線に散らして
    `Super+O` で全番線・全ウィンドウの一覧が出ること。上下/左右/Tab
    で選んで Enter すると、その番線へ転線してそのウィンドウに
    フォーカスすること。空の番線も表示されること（手順は
    [`../VM-CHECKLIST.md`](../VM-CHECKLIST.md) §12）

設定例（`~/.config/gauge/config.toml`）:

```toml
workspaces = 4
default_layout = "tiling"
layout_cycle_key = true
shell = true
bar_height = 32
bar_position = "top"
# shell_command = "my-shell --flag"  # 外部シェルに差し替える場合
input_method = true
# input_method_command = "fcitx5"    # 入力メソッドを差し替える場合
xwayland = true
launcher_key = true
overview_key = true
screenshot_key = true
# screenshot_dir = "~/Pictures"      # 保存先を変える場合
xresources = true
notifications = true
lock_key = true
# lock_command = "swaylock -c 000000"  # ロックコマンドを差し替える場合
autostart = true
portal = true
theme = "led"
settings_key = true
```

## 確認済み／未確認

確認済み:

- Phase 0: 西村さんの QEMU VM（virtio-gpu、Ubuntu Server 24.04）で sway 内に
  ネスト起動し、foot 表示を実地確認済み（2026-12-17。実行時に
  `libwayland-egl1` が必要だった）
- udev/DRM バックエンド: 西村さんの QEMU VM で TTY 直接起動し、
  foot 表示・キー入力・ウィンドウ表示・ソフトウェアカーソルの向き正常を
  実地確認済み（2026-12-17。VT 切替はホスト側にキーが取られるため未確認）
- 番線・混在レイアウト: 西村さんの QEMU VM で実地確認済み（2026-12-17）
- 発車標バー: 西村さんの QEMU VM で実地確認済み（2026-12-17）
- 日本語入力: 西村さんの QEMU VM で実地確認済み（2026-12-17。
  当初 fcitx5 の profile に mozc が無く打てなかったが、設定ファイル
  作成で解決）
- XWayland: 西村さんの QEMU VM で実地確認済み（2026-12-17。
  xterm で Ctrl+Space 日本語入力、クリップボード連携を確認。
  xterm の日本語表示は `.Xresources` の全角フォント指定＋
  `xrdb -merge` で解決）。これで Phase 1 完了
- ランチャー（発車）: 西村さんの QEMU VM で実地確認済み
  （2026-12-17。一覧表示・絞り込み・Enter 起動・フォーカス復帰。
  foot 英字の全角化と xterm の日本語豆腐はゲスト側フォント設定で解決）
- この開発VM（Ubuntu 24.04.5 LTS x86_64、GPU/ディスプレイ無し）で
  `cargo fmt --check` / `cargo check` /
  `cargo clippy --all-targets -- -D warnings` /
  `cargo test`（84件: 番線数クランプ、レイアウト循環、キー割当、
  タイル分割、状態ファイルの読み書き、バー描画レイアウト、
  日本語入力・XWayland・ランチャー・オーバービュー・
  スクリーンショットの設定パース、
  .desktop パース・絞り込み・Exec フィールドコード除去、
  ランチャー描画レイアウト、スクリーンショットの行反転・範囲
  クランプ・BGRA 変換・保存先解決・PNG 書き出し、
  編成表の行構築・選択移動・番線ジャンプ・ライブ更新、
  車内放送のキュー・置換・期限・タグ除去・設定パース・
  カード描画レイアウト、
  タイトル（引用符・改行・日本語）の JSON エスケープ往復、
  command.json の直列化・seq 単調増加等）/
  `cargo build --release` すべて成功（警告なし）
- ヘッドレス環境での起動: `auto` は udev を選び「no GPU found」で、
  `--backend winit` は従来通りホストセッション無しエラーで、
  どちらもパニックせず終了する。`--help` と不正な `--backend` 値の
  エラーも確認済み
- ランチャーの描画: 開発VMで `draw_launcher` の出力を画像化し、
  発車標パネル・検索欄・選択行強調・日本語アプリ名（Noto Sans CJK）
  の表示を目視確認済み（テストの `GAUGE_RENDER_DUMP` 環境変数で
  PPM を書き出せる）
- 通知（車内放送）の D-Bus サービス: 開発VMで私設セッションバス
  （`dbus-run-session`）に対して ignored テストを実行し、
  Notify（urgency ヒント・タグ除去）/ GetCapabilities /
  GetServerInformation / CloseNotification /
  NotificationClosed シグナル受信、名前が既に取られている場合に
  失敗して奪わないことを確認済み
  （`cargo test dbus_service_round_trip -- --ignored`）
- 通知（車内放送）の描画: 開発VMで `draw_notifications` の出力を
  画像化し、通常／緊急（常時）／low のカード、残り時間バー、
  「ほか N件 待機中」、バー下・右上の配置を目視確認済み
  （テストの `GAUGE_RENDER_DUMP_NOTIFICATIONS` 環境変数で
  PPM を書き出せる）
- オーバービュー（編成表）の描画: 開発VMで `draw_overview` の出力を
  画像化し、番線見出し（現在マーカー付き）・号車行・選択行強調・
  フォーカス中表示・空車行・日本語タイトルの表示を目視確認済み
  （テストの `GAUGE_RENDER_DUMP_OVERVIEW` 環境変数で PPM を書き出せる）

未確認（VM実地確認が必要）:

- **通知（車内放送）の実表示・操作**: `notify-send` で右上に
  カードが出ること、期限・クリック・置換・キュー、ランチャー／
  編成表表示中に操作を奪わないこと、特急の上に出ること、
  セッションバス名の取得（手順は VM-CHECKLIST.md §13）。
  ローカル実装のみで未push。両バックエンドとも未確認
- **オーバービュー（編成表）の実表示・操作**: Super+O で一覧が
  出ること、タイトル/app_id/フォーカス表示、上下/左右/Tab・
  クリック選択、Enter で転線＋フォーカス（特急モード含む）、
  Esc/Super+O で閉じること、ランチャーとの排他、タイトル変更の
  追従（手順は VM-CHECKLIST.md §12）。両バックエンドとも未確認
- **スクリーンショットの実撮影**: PrintScreen / Super+Shift+S で
  PNG が保存されること、画像が上下反転・左右反転・色化けしていない
  こと（読み戻しの行反転は理屈上正しいはずだが実地未確認）、
  grim で全画面・範囲指定が撮れること、xrdb 自動実行で xterm の
  日本語表示が手動 xrdb なしで直ること（手順は
  VM-CHECKLIST.md §11）。両バックエンド（udev / winit ネスト）とも未確認
- VT切替で固まらないこと（ホスト側にキーが取られる場合は
  virt-manager の「キーの送信」から送る）
- Ubuntu 26.04 での apt パッケージ名とビルド
- 実機GPU（Intel/AMD/NVIDIA）での動作。VM確認済みと実機未確認は分けて記録する

## 次のステップ

1. VMでスクリーンショットを確認する（VM-CHECKLIST.md §11）。
   あわせてオーバービュー（編成表）も確認する（§12）
2. Phase 2 の続き: ロック（入庫）、
   画面共有（portal）、音量・輝度・ネットワーク、自動起動、
   greetd ログインセッション
3. linux-dmabuf、複数出力・ホットプラグ、設定の本実装
   （TOML パーサ、キーバインド設定）

## ライセンス

土台にした Smithay smallvil / anvil は MIT License（`LICENSE-smithay.txt`）。
このプロジェクト自体のライセンスは未決定。

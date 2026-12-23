# Gauge OS 進捗

最終更新: 2026-12-22

全体像は「Ubuntu Server の上で動く、鉄道コンセプトの自作デスクトップ環境」。
作っている部品は主に2つ。

- `gauge-comp`: コンポジタ（画面描画とウィンドウ管理の核）
- `gauge-shell`: シェル（発車標バーなど。別プロセス。当面は同一バイナリの
  `gauge-comp shell` サブコマンドとして配布）

## フェーズ

### Phase 0: スパイク — 完了 ✅

- [x] Rust + Smithay でコンポジタ骨格（winit ネスト）
- [x] xdg-shell ウィンドウの表示・移動・リサイズ・フォーカス
- [x] GitHub Actions でビルドしてバイナリ配布
- [x] QEMU VM の sway 内で foot 表示を実地確認（2026-12-17）

### Phase 1: MVP コンポジタ — 完了 ✅

- [x] udev/DRM バックエンド実装（TTY 直接起動、バックエンド選択、ソフトウェアカーソル、VT 切替対応）
- [x] CI ビルド成功（Build #3、commit 9386b30）
- [x] VM で TTY 直接起動の実地確認（2026-12-17: foot 表示・キー入力・
      ウィンドウ表示・カーソルの向き正常を確認。VT 切替はホスト側に
      キーが取られるため未確認）
- [x] 番線（ワークスペース）実装（デフォルト9番線、Super+1..9 転線、
      Super+Shift+1..9 入換、番線ごとに最後のフォーカスを記憶）
- [x] 混在レイアウト実装（番線ごとに普通／編成／特急、Super+T で循環、
      フローティング位置・サイズの復帰付き）
- [x] 番線・混在レイアウトの VM 実地確認（2026-12-17 西村さん確認）
- [x] layer-shell 対応（anchor/margin/exclusive zone、keyboard
      interactivity none/exclusive/on-demand、タイル・全画面は
      exclusive zone を除いた領域に配置）
- [x] 最小の発車標バー（`gauge-comp shell` を別プロセスで自動起動。
      番線番号・占有ドット・レイアウト記号・時計。設定 `shell` /
      `shell_command` / `bar_height` / `bar_position` で選択可。
      状態受け渡しは当面 `$XDG_RUNTIME_DIR/gauge/state.json`）
- [x] 発車標バーの VM 実地確認（2026-12-17 西村さん確認）
- [x] 日本語入力対応の実装（text-input-v3 + input-method-v2 +
      virtual-keyboard-v1、候補ウィンドウ表示、Super系キーバインド優先、
      fcitx5 自動起動。設定 `input_method` / `input_method_command` で選択可。
      ゲスト側手順は VM-CHECKLIST.md §8）
- [x] 日本語入力の VM 実地確認（2026-12-17 西村さん確認。fcitx5 の
      profile に mozc が無く当初打てなかったが、設定ファイル作成で解決）
- [x] XWayland 対応の実装（X11 ウィンドウを番線・混在レイアウト・
      フォーカス・移動/リサイズに統合、override-redirect 対応、
      クリップボード／プライマリセレクション連携、DISPLAY 自動設定。
      設定 `xwayland = false` で無効化可。ゲスト側手順は
      VM-CHECKLIST.md §9）
- [x] XWayland の VM 実地確認（2026-12-17 西村さん確認。xterm で
      Ctrl+Space 日本語入力、クリップボード連携を確認。xterm の
      日本語表示は LANG=C.UTF-8 と日本語フォント指定が必要）

### Phase 2: 日常使用 — 進行中 🚧

- [x] ランチャー（発車）実装（Super+D で発車標風オーバーレイ、検索＋
      .desktop アプリ一覧、Enter で起動・Esc で閉じる。設定
      `launcher_key = false` で無効化可。ゲスト側手順は
      VM-CHECKLIST.md §10）
- [x] ランチャーの VM 実地確認（2026-12-17 西村さん確認。
      foot 英字の全角化は foot.ini のフォント固定、xterm の日本語豆腐は
      .Xresources の全角フォント指定＋xrdb -merge で解決）
- [x] スクリーンショット実装（PrintScreen / Super+Shift+S で全画面を
      `~/Pictures/gauge-YYYYMMDD-HHMMSS.png` に保存、wlr-screencopy
      対応で grim からも撮影可。設定 `screenshot_key` /
      `screenshot_dir`。あわせて XWayland 起動後の
      `xrdb -merge ~/.Xresources` 自動実行を追加、設定
      `xresources`。ゲスト側手順は VM-CHECKLIST.md §11）
- [x] スクリーンショットの VM 再確認（2026-12-20 西村さん確認。
      上下反転修正後、問題なし）
- [x] オーバービュー（編成表）実装（Super+O で全番線のウィンドウを
      番線ごとに一覧表示、上下/左右/Tab・クリックで選択、Enter で
      その番線へ転線してフォーカス、Esc/Super+O で閉じる。空の番線も
      表示し選択で転線可。ランチャーとは同時表示しない。設定
      `overview_key = false` で無効化可。state.json にウィンドウ一覧
      （タイトル・app_id・フォーカス・ID）を追加し、選択結果は
      command.json 経由でコンポジタへ返す。ゲスト側手順は
      VM-CHECKLIST.md §12。2026-12-18 push、commit `07edbbc`・
      Build #10 Success）
- [x] オーバービュー（編成表）の VM 実地確認（2026-12-20 西村さん確認。
      Super+O は数字の0ではなくアルファベットのO）
- [x] 通知（車内放送）実装（シェルが
      `org.freedesktop.Notifications` D-Bus サービスを受け、右上に
      カードを最大4件スタック表示＋キュー、urgency 色分け、
      expire_timeout 尊重、クリックで閉じる、replaces_id 置換、
      HTML タグ除去。キーボードフォーカスは奪わない。設定
      `notifications = false` で無効化可。D-Bus は純 Rust の zbus
      で CI の apt 依存追加なし。他デーモンが名前を持つ場合は
      ログのみでシェル継続。ゲスト側手順は VM-CHECKLIST.md §13。
      2026-12-18 push、commit `ebc54bc`・Build #11 Success）
- [x] 通知（車内放送）の VM 実地確認（2026-12-20 西村さん確認。
      notify-send でカード表示。libnotify-bin が必要）
- [x] ロック（入庫）実装（ext-session-lock 対応。Super+L で
      swaylock を黒地・LED橙の見た目で起動、ロック中はロック画面
      のみ描画し通常ウィンドウ・発車標バー・ランチャー・通知を
      出さず、入力もロック画面だけへ渡す。終了・スクショ・転線等の
      キーバインドはロック中無効（VT切替と Super+L のみ有効）、
      screencopy／スクショも拒否。ロッククライアントが落ちたら
      安全側で黒画面のまま入庫を維持し、Super+L で再起動して
      引き継げる。設定 `lock_key = false` でキー無効化、
      `lock_command` でコマンド差し替え可。winit／udev 両描画
      経路対応。ゲスト側手順は VM-CHECKLIST.md §14。
      スクリーンショット上下反転修正とまとめて2026-12-20 push、
      commit `2295f06`・Build #12 Success）
- [x] ロック（入庫）の VM 実地確認（2026-12-20 西村さん確認。
      Super+L でロックできた）
- [x] 自動起動（出庫）実装（XDG autostart 対応。
      `~/.config/autostart` と `/etc/xdg/autostart` の .desktop を
      起動時に実行し、同名ファイルはユーザー側が優先
      （`Hidden=true` でシステム側を無効化可）。`OnlyShowIn` /
      `NotShowIn`（Gauge 判定）、`TryExec`、`Terminal`、
      `X-GNOME-Autostart-enabled` / `-Delay` に対応し、
      `NoDisplay=true` では止めない。コンポジタが起動済みの
      入力メソッド（fcitx5）の autostart は二重起動しない。
      設定 `autostart = false` で無効化可。ゲスト側手順は
      VM-CHECKLIST.md §15。2026-12-20 push、commit `876f3a0`・
      Build #13 Success）
- [x] 自動起動（出庫）の VM 実地確認（2026-12-20 西村さん確認。
      ~/.config/autostart の xclock が自動起動）
- [x] 音量・輝度・ネットワーク表示＋メディアキー実装（発車標バーの
      時計左に `VOL 65%` / `BRI 80%` / `NET <IP>` を表示。音量は
      wpctl→pactl、輝度は `/sys/class/backlight`、ネットワークは
      `/sys/class/net` の operstate＋IPv4。取れない項目は隠れるので
      音声・バックライトの無いVMではネットワークだけ出る想定。
      シェルが別スレッドで1.5秒ごとにポーリング。音量・輝度キーは
      コンポジタが処理し（wpctl/pactl、brightnessctl→sysfs書込、
      5%刻み、入庫中も有効）、設定 `bar_indicators = false` /
      `media_keys = false` で無効化可。ゲスト側手順は
      VM-CHECKLIST.md §16。2026-12-20 push、commit `dc96163`・
      Build #14 Success）
- [x] 音量・輝度・ネットワーク表示の VM 実地確認（2026-12-20
      西村さん確認。NET の IP 表示が出た。VOL/BRI/メディアキーは
      音声・バックライトのある環境で未確認）
- [x] 画面共有（portal）実装（linux-dmabuf-v1 グローバル追加
      （linear modifier のみ広告、feedback 付き、両バックエンド）、
      wlr-screencopy の v3 linux_dmabuf 提供＋dmabuf バッファへの
      書き込み（xdg-desktop-portal-wlr の PipeWire 経路用）、
      セッション環境変数（XDG_CURRENT_DESKTOP=Gauge 等）の
      systemd --user / D-Bus activation への export＋
      graphical-session.target 起動（udev のみ、終了時に解除）、
      ゲスト用 `guest-portal-setup.sh`（portal/wlr/PipeWire 導入と
      gauge-portals.conf・chooser_type=none 設定、冪等）と
      `session/` テンプレート。モニタ全体のみ・カーソルなし。
      設定 `portal = false` で連携を無効化可。ゲスト側手順は
      VM-CHECKLIST.md §17。2026-12-20 push、commit `4ffa0c7`・
      Build #15 Success）
- [ ] 画面共有（portal）の VM 実地確認（§17。2026-12-20 の
      Build #15 アーティファクトでは xdg-desktop-portal-wlr が
      「Compositor supports neither ext_image_copy_capture or
      wlr_screencopy!」で起動失敗し ScreenCast が出ていない。
      systemd 側の環境（WAYLAND_DISPLAY=wayland-1 /
      XDG_CURRENT_DESKTOP=Gauge）とソケットは正しいことを確認済み。
      wayland-info の interface 一覧（screencopy / dmabuf の有無）は
      西村さん確認待ち。有力仮説は、レンダラが linear modifier を
      報告せず dmabuf グローバル自体が出ていないこと
      （portal-wlr は dmabuf が無くても同じ文面で落ちる）。
      対策として、implicit modifier（`Modifier::Invalid`）のみ
      報告された fourcc に linear 版を合成して広告する修正＋
      起動ログのフォーマット要約＋環境変数 export 後の portal
      reset-failed／再起動を実装し、設定点検とまとめて
      2026-12-21 push（commit `3c6d7df`・Build #16 Successを
      同日確認）。仮説が当たっているかと、実際に写るかは
      VM 実地確認が残る。確認用に `guest-portal-check.sh` を
      用意し、2026-12-22 に greetd とまとめて push
      （commit `06612c8`・Build #17 Success）。2026-12-22に西村さんが
      portalは「多分できた」と述べたが、`u 1` 等の確証は未取得）
- [x] 設定ファイル整備（`gauge-comp --check-config` で全24キーの
      実効設定と警告を表示、通常起動時も警告をログへ、
      `session/config.toml.example` 追加。2026-12-21 push、
      commit `3c6d7df`・Build #16 Success。VMでの表示確認は残る）
- [x] greetd ログインセッション（2026-12-22 push、
      commit `06612c8`・Build #17 Success。2026-12-22 VM確認済み: getty@tty1 と競合して文字が重なったため mask が必要で、mask 後 tuigreet からログインして Gauge 起動を確認。スクリプトへの mask 追加は2026-12-22 push済み（commit `570d6e7`・Build #19 Success）。ゲストはUbuntu 26.04.1でtuigreetあり（greetd 0.10.3 / tuigreet 0.9.1）。ゲスト用 `guest-greetd-setup.sh`（冪等、
      `--check` 付き）で greetd（＋あれば tuigreet、無ければ
      同梱 agreety。Ubuntu 24.04 には tuigreet が無い可能性が
      高い）を導入し、`~/gauge-comp` を
      `/usr/local/bin/gauge-comp` へ install、
      `/usr/share/wayland-sessions/gauge.desktop` と
      `/etc/greetd/config.toml`（vt=1、greeter ユーザー自動
      検出、既存は `.bak-gauge` 退避）を生成、
      `systemctl enable greetd`＋既定ターゲット
      graphical.target 化まで行う。即時起動はせず次回再起動
      から有効。戻し方は disable＋multi-user.target。
      ゲスト側手順は VM-CHECKLIST.md §18。終了後にログイン画面へ
      戻るかと、再起動直後からログイン画面が出るかは未確認）

### Phase 3: 独自性 — 進行中 🚧

- [x] 塗装テーマ（2026-12-22 push、commit `198490f`・Build #18 Success。VMでテーマが変わることを確認済み。設定
      `theme` で内蔵シェルの色を切替: `led`（発車標LED、既定・
      従来の黒地・LED橙のまま）/ `tokkyu`（国鉄特急色）/
      `kamotsu`（貨物更新色）/ `sl`（蒸気機関車）/
      `shinkansen`（新幹線）。発車標バー・ランチャー（発車）・
      編成表・車内放送に適用し、外部シェルには効かない。
      `session/config.toml.example` と `--check-config`
      （全25キー）にも追加。ゲスト側手順は VM-CHECKLIST.md §19。
      明るいテーマの読みやすさなど細部の見え方は未確認）
- [x] 運転台（設定画面）push済み・VM確認済み
      （2026-12-22 commit `56b1ade`・Build #20 Success。2026-12-23 VMで表示とテーマ即時反映を確認。greetd経由では `/usr/local/bin/gauge-comp` の更新も必要だった。Super+, で開閉するオーバーレイ。安全に編集できる
      21項目（塗装テーマ、バー位置/高さ、番線数、初期レイアウト、
      バックエンド、各種ON/OFF）を一覧表示し、←→/Enter・マウスで
      変更して `~/.config/gauge/config.toml` へ即時保存（既存行置換・
      無ければ追記、他行・コメント保持）。塗装はシェルに即時反映、
      その他は再起動後反映と画面に明示。コマンド/パス系5キーは
      編集対象外（ファイル直接編集）。設定 `settings_key = false` で
      キー無効化（全26キー）。ランチャー・編成表とは排他、転線で閉じる。
      テスト145件通過。ゲスト側手順は VM-CHECKLIST.md §20）
- [x] 連結レイアウト（編成レイアウト、push済み・VM確認済み。
      2026-12-23 commit `2345b5d`・Build #21 Success、同日VMで動作確認。既存の編成=タイルと区別して「連結」と呼ぶ。
      ウィンドウを車両のように横一列に連結し、各車両は画面幅の
      `formation_width_ratio`（既定0.5、0.2..=1.0）×全高。画面幅を
      超えたら横スクロールし、Super+←→フォーカス移動・新規追加
      （編成末尾）・クリック・編成表選択で追従、閉じたら詰める。
      Super+T循環は普通→編成→連結→特急（設定
      `formation_in_cycle = false` で連結を飛ばせる）、
      `formation_focus_key = false` で←→無効化。運転台にも3項目追加
      （全29キー、編集24項目）。バーの記号は連結=▭▭、編成表見出しも対応。
      テスト149件通過。ゲスト側手順は VM-CHECKLIST.md §21）
- [ ] アニメーション（動き）ローカル実装済み・未push・VM未確認
      （2026-12-23。連結スクロールがイージングで滑らかに動き、
      転線時は進行方向からスライドイン、レイアウト切替・
      ウィンドウ開閉では位置だけを補間（サイズは即時適用で
      クライアントにリサイズ連打を送らない）。設定
      `animations = false` または `animation_ms = 0` で即時切替に
      戻せる（既定 220ms、0..=1000 にクランプ、全31キー）。
      運転台にも2項目追加（編集26項目）。両バックエンドが毎
      フレーム呼ぶ refresh で進めるため追加タイマーは無く、
      アニメーション中以外は何もしない。テスト155件通過。
      ゲスト側手順は VM-CHECKLIST.md §22）
- [ ] 鉄道らしい操作（ジェスチャなど）

### Phase 4: 配布 — 未着手

- [ ] .deb パッケージ、セッションファイル、更新手順。最後に実機へ

## 既知の問題

- ~~VM 内でマウスカーソルが逆さま~~ → TTY 直接起動（ソフトウェアカーソル）で
  正常表示を確認（2026-12-17）。sway ネスト時のハードウェアカーソル経路の問題だった
- Ctrl+Alt+F2 がホスト側に取られてホストのログイン画面が出ることがある
  （virt-manager の「キーの送信」メニューから送るとゲストに届く）

## 進め方

- 実装とコンパイル確認は Muse 側、実描画確認は西村さんの QEMU VM
  （2vCPU / 4GB / 15GB、ゲスト内ビルドはせず Actions アーティファクト実行）
- 確認待ちで1時間ほど返事がなければ、確認結果に依存しない作業を先に進める
- GitHub への push はその都度承認をもらう

# Gauge OS VM作業チェックリスト（Linux + QEMU/KVM、15GB構成）

作成: 2026-12-17
前提: ホスト4コア/メモリ8GB、ゲスト2vCPU/メモリ4GB/ディスク15GB。
ゲストではビルドせず、GitHub Actionsのアーティファクト `gauge-comp` を実行するだけ。

## 1. ホスト側（Linux）

- [ ] QEMU一式を入れる。3D（virgl）とUEFIに必要なものも明示しておく
      （通常はRecommendsで入るが、入っていない環境だと3D有効化やUEFI選択で止まる）

  ```sh
  sudo apt update
  sudo apt install -y qemu-system-x86 qemu-utils qemu-system-gui \
    libvirt-daemon-system libvirt-clients virt-manager ovmf libvirglrenderer1
  sudo usermod -aG kvm,libvirt "$USER"
  ```

- [ ] 一度ログアウトして入り直す（グループ反映のため）
- [ ] `virsh list --all` がエラーなく動く。`/dev/kvm` がある

## 2. VM作成（virt-manager）

- [ ] ISO: Ubuntu Server 24.04 LTS（CIでビルド確認したのと同じ版が一番確実）
- [ ] メモリ 4096MB / CPU 2 / ディスク 15GB / 名前 `gauge-os`
- [ ] 「インストール前に設定をカスタマイズする」にチェック
  - [ ] 概要: チップセット Q35、ファームウェア UEFI
  - [ ] CPU: host-passthrough
  - [ ] ディスク: バス VirtIO、破棄モード unmap
  - [ ] NIC: virtio（NATで可）
  - [ ] ビデオ: Virtio ＋「3Dアクセラレーション」ON
  - [ ] ディスプレイ: Spice、OpenGL ON、リッスンタイプ「なし」

## 3. ゲストOSインストール

- [ ] インストールタイプ: **Ubuntu Server (minimized)**
- [ ] ストレージ: 「ディスク全体を使用する」。**LVMのチェックは外す**
      （付けるとルートが約半分の7.5GBになり、15GB構成では詰む）
- [ ] SSH設定: 「OpenSSHサーバーをインストールする」にチェック
- [ ] 完了後再起動し、TTYログイン画面が出る

## 4. ゲスト側の実行環境

VMの画面（コンソール）のTTYでログインして実行する。
**SSH越しに sway は起動できない**（座席＝seatが無いため）。SSHはファイル転送とログ確認用。

```sh
sudo apt update
sudo apt install -y --no-install-recommends sway foot fonts-dejavu-core \
  libseat1 libinput10 libgbm1 libdrm2 libegl1 \
  libwayland-client0 libwayland-egl1 libxkbcommon0
ls /dev/dri/
hostname -I
df -h /
```

- [ ] `/dev/dri/` に `card0` と `renderD128` がある（仮想GPUが使えている）
- [ ] `df -h /` で空きが数GB残っている

## 5. gauge-compを持ち込む

- [ ] ホストで Actions 実行ページからアーティファクト `gauge-comp` をダウンロードして展開
- [ ] ゲストへコピー（IPは上の `hostname -I` の値）

  ```sh
  scp gauge-comp ユーザー名@ゲストのIP:~/
  ```

アーティファクト更新は `guest-update.sh` で両パスを一度に揃える
（`~/gauge-comp` だけ差し替えると、greetd の
`/usr/local/bin/gauge-comp` が古いまま起動して新機能が無い状態になる）。
ホストから zip とスクリプトを送り、ゲストで1コマンド:

```sh
# ホストから（zip は Actions からダウンロードしたもの）
scp gauge-comp.zip guest-update.sh ユーザー名@ゲストのIP:~/
# ゲストで（SSHでもfootでも。sudo のパスワードを聞かれることがある）
sh ~/guest-update.sh
sh ~/guest-update.sh --check   # 確認だけ（両パスの一致・help目印）
```

候補の `--help` 検証を通らない場合は何も変更せず中止し、旧バイナリは
`.bak-gauge` へ退避される。最後の診断ブロック（sha256 一致と
animations / formation / settings の目印）を確認する。
反映はログアウト→ログイン（または再起動）から。

## 6. 起動して試す

ゲストのTTYで:

```sh
sway
```

swayの画面が出たら `Super+Return` でfootを開く（Ubuntuのsway既定設定は
ターミナルがfootなので、そのまま開くはず）。footの中で:

```sh
chmod +x ~/gauge-comp
~/gauge-comp
```

成功の目安:

- [ ] gauge-compのウィンドウが開き、その中でfootが表示される
- [ ] 中のfootに文字が打てる
- [ ] gauge-compウィンドウのドラッグ移動・リサイズができる

終了はfootで `Ctrl+C`（gauge-comp側の `Super+Return` / `Super+Shift+Q` は
外側のswayが先にキーを取るため、ネスト中は効かない場合がある）。
sway自体の終了は `Super+Shift+E`。

Superキーがホスト側に取られてゲストに届かない場合は、virt-managerの
「キー送信」メニューを使うか、VM画面をフルスクリーンにすると届きやすい。

## 7. TTYから直接起動（udev/DRM バックエンド、Phase 1）

sway を起動していない素のTTYでログインし、アーティファクトを
新しいものに差し替えてから:

```sh
chmod +x ~/gauge-comp
~/gauge-comp
```

TTYでは `auto` 判定で udev/DRM バックエンドになる
（ログに `gauge-comp: backend = udev` と出る）。
明示するなら `~/gauge-comp --backend udev`。

成功の目安:

- [ ] 画面全体が切り替わり、foot が開いてそのまま文字が打てる
- [ ] マウスカーソルが表示され、向きが正しい（逆さまでない）
- [ ] マウス移動・クリックでフォーカスが移る
- [ ] `Super+Return` で foot がもう1つ開く
- [ ] ウィンドウのドラッグ移動・リサイズができる
- [ ] `Ctrl+Alt+F2` で別VTに切り替わり、`Ctrl+Alt+F1`
      （起動したVT。TTY2から起動した場合はF2）で戻ってきて固まらない
- [ ] `Super+Shift+Q` で終了し、TTYのプロンプトに戻る

うまくいかない場合:

- 起動直後にTTYへ戻る／エラーが出る: 出た文字をそのまま記録する
  （`failed to create libseat session` なら seat まわり、
  `no GPU found` なら `GAUGE_DRM_DEVICE=/dev/dri/card0 ~/gauge-comp` を試す）
- 黒画面のまま: `Ctrl+Alt+F2` で別VTへ逃げられるか試す。
  逃げられたら、そちらで `journalctl -b -n 100` と gauge-comp の
  ログ（起動したTTYに残っている）を確認する
- foot が開かない／文字が打てない: クリックしてから打てるか試す

### 逆さまカーソルの切り分け記録

Phase 0（sway内ネスト）でマウスカーソルが逆さまだった件の記録欄。
当てはまるものにチェックし、結果をそのまま送ってほしい。

- [ ] sway の画面でもカーソルは逆さまだった
      （→ virtio-gpu ハードウェアカーソル経路の疑いが強い。
      `WLR_NO_HARDWARE_CURSORS=1 sway` で直るかも試す）
- [ ] sway では正常で、gauge-comp のウィンドウ内だけ逆さまだった
- [ ] TTY直接起動（udev、ソフトウェアカーソル）では正常だった
- [ ] TTY直接起動でも逆さまだった（→ gauge-comp 側を調べる）

記録: （日付・どの画面で・どう見えたか）

## 8. 日本語入力（fcitx5 + Mozc、Phase 1）

gauge-comp は text-input-v3 + input-method-v2 に対応し、起動時に fcitx5 を
子プロセスとして自動起動する（設定 `input_method = false` で無効化可）。
ゲスト側はパッケージと fcitx5 の初期設定だけ用意すればよい。

### パッケージ（最小構成、15GB制約向け）

```sh
sudo apt update
sudo apt install -y --no-install-recommends fcitx5 fcitx5-mozc fonts-ipaexfont-gothic dbus-user-session
df -h /
```

- `fcitx5`: 本体。Wayland モジュール（fcitx5-module-wayland）は依存の
  `fcitx5-modules` に含まれる。`--no-install-recommends` で Qt の設定画面
  （fcitx5-config-qt）等は入れない（設定は下記のファイルで直接行う）
- `fcitx5-mozc`: Mozc エンジン（mozc-server 含む、約20MB）
- `fonts-ipaexfont-gothic`: 日本語フォント（約6MB）。foot と候補ウィンドウの
  日本語表示用。`fonts-noto-cjk` は約91MBあるので15GB構成ではこちらが軽い
- `dbus-user-session`: fcitx5 が使うセッションバス（小さい）。sway 導入時に
  入っている場合もあるが、最小構成のゲストでは明示しておく

### fcitx5 の初期設定（コピペで作成）

Mozc を有効化するプロファイルと、切替キー（Ctrl+Space / 半角全角）の設定:

```sh
mkdir -p ~/.config/fcitx5
cat > ~/.config/fcitx5/profile <<'EOF'
[Groups/0]
Name=Default
Default Layout=us
DefaultIM=mozc

[Groups/0/Items/0]
Name=keyboard-us
Layout=

[Groups/0/Items/1]
Name=mozc
Layout=

[GroupOrder]
0=Default
EOF
cat > ~/.config/fcitx5/config <<'EOF'
[Hotkey]
EnumerateWithTriggerKeys=True

[Hotkey/TriggerKeys]
0=Control+space
1=Zenkaku_Hankaku

[Hotkey/ActivateKeys]
0=Hangul_Hanja

[Hotkey/DeactivateKeys]
0=Hangul_Romaja

[Behavior]
ActiveByDefault=False
EOF
```

- キーボードが日本語配列の場合は profile の `Default Layout=us` を `jp` に、
  `Name=keyboard-us` を `Name=keyboard-jp` に変える
- 切替キーは fcitx5 のデフォルトでも Ctrl+Space だが、明示しておくと
  切り分けが楽になる

候補ウィンドウのフォントも日本語フォントにしておくと豆腐にならない:

```sh
mkdir -p ~/.config/fcitx5/conf
cat > ~/.config/fcitx5/conf/classicui.conf <<'EOF'
Font="IPAexGothic 12"
MenuFont="IPAexGothic 12"
EOF
```

### 試す

新しいアーティファクトに差し替えて、TTYから直接起動する（§7と同じ）:

```sh
chmod +x ~/gauge-comp
~/gauge-comp
```

起動ログに `gauge-comp: input method started: "fcitx5" (pid ...)` が出るはず。
foot が開いたら:

- [ ] foot で Ctrl+Space を押して `nihongo` と打つと、未確定文字列が表示される
- [ ] Space を押すと変換候補ウィンドウがカーソルの近くに出る
- [ ] Enter で確定し、「日本語」等が入力される
- [ ] Ctrl+Space で英字入力に戻り、普通に打てる（キーが二重に入らない）
- [ ] IME 有効中でも `Super+2`（転線）や `Super+Return` が効く
- [ ] 転線先や別の foot でも日本語入力が追従する
- [ ] 別TTY/SSHから `pkill fcitx5` してもコンポジタとウィンドウが残る
      （日本語入力だけ止まる）

うまくいかない場合:

- ログに `could not start input method` が出る: fcitx5 が入っていない。
  上のパッケージを入れる（入っていなくても gauge-comp 自体は正常起動する）
- ログに `input method exited` がすぐ出る: fcitx5 が起動直後に落ちている。
  `dbus-user-session` が入っているか、`echo $XDG_RUNTIME_DIR` が
  `/run/user/<uid>` を指しているかを確認し、ログをそのまま記録する
- Ctrl+Space で何も起きない: profile が読まれていない可能性。
  `cat ~/.config/fcitx5/profile` で内容を確認し、gauge-comp を再起動する
  （fcitx5 は gauge-comp 起動時に一緒に起動するので、設定変更後は再起動が必要）
- 候補は出るが文字が豆腐（□）: 日本語フォントが入っていない。
  `fc-list | grep -i ipaex` で確認する
- 英字が二重に入る／入らない: そのまま症状を記録してほしい
  （virtual keyboard 経由のキー転送まわりの切り分けが必要）

## 9. XWayland（X11アプリ互換、Phase 1 最後）

gauge-comp は起動時に XWayland を子プロセスとして自動起動し、
`DISPLAY=:<n>` を子プロセス（foot 等）へ渡す
（設定 `xwayland = false` で無効化可）。X11 ウィンドウは Wayland
ウィンドウと同じく現在の番線に開き、普通／編成／特急・転線・入換に
追従するはず。ゲスト側はパッケージだけ用意すればよい。

### パッケージ（最小構成、15GB制約向け）

```sh
sudo apt update
sudo apt install -y --no-install-recommends xwayland x11-apps xterm
df -h /
```

- `xwayland`: XWayland 本体（インストール後約2.3MB＋依存。libgbm1 /
  libdrm2 / libwayland-client0 等は既に入っているものが多い）
- `x11-apps`: 確認用 X11 アプリ集（約2.4MB＋依存）。`xclock`（時計）と
  `xeyes`（目玉）が入る。どちらも小さく、表示確認に十分
- `xterm`: X11 ターミナル（約2.4MB＋依存）。キー入力と
  クリップボード連携の確認用

### 試す

新しいアーティファクトに差し替えて、TTYから直接起動する（§7と同じ）:

```sh
chmod +x ~/gauge-comp
~/gauge-comp
```

起動ログに `gauge-comp: XWayland starting on DISPLAY=:<n>` と
`gauge-comp: XWayland ready` が出るはず。foot が開いたら:

- [ ] foot で `echo $DISPLAY` が `:<n>`（例: `:0`）と表示される
- [ ] foot で `xclock &` と打つと時計ウィンドウが現在の番線に開き、
      針が動く。クリックでフォーカスが移る
- [ ] `Super+T` で編成（タイル）にすると xclock も等分割配置に
      追従し、もう一度で特急（全画面）、もう一度で普通に戻る
- [ ] `Super+2` で転線すると xclock が隠れ、`Super+1` で戻る。
      `Super+Shift+2` で xclock を2番線へ入換できる
- [ ] foot で `xterm &` と打つと X11 ターミナルが開き、文字が打てる
- [ ] クリップボード連携: foot で文字列を選択してコピーし、xterm で
      貼り付けられる。逆に xterm で選択した文字列を foot に
      貼り付けられる（中クリックのプライマリセレクションも）
- [ ] xterm で日本語入力が効く（§8の fcitx5 設定済みの場合。
      Ctrl+Space で切り替わるか）
- [ ] 別TTY/SSHから `pkill Xwayland` してもコンポジタと foot が
      残る（X11 ウィンドウだけ消える）

うまくいかない場合:

- ログに `Xwayland not found` が出る: `xwayland` パッケージが
  入っていない。上のパッケージを入れる（入っていなくても
  gauge-comp 自体は正常起動し、`DISPLAY` は空になる）
- `echo $DISPLAY` が空: 設定で `xwayland = false` になっていないか、
  ログに `XWayland crashed on startup` が出ていないかを確認し、
  ログをそのまま記録する
- xclock が開かない／`Can't open display` と出る: `DISPLAY` の値と
  起動ログの `DISPLAY=:<n>` が一致しているかを確認する。
  gauge-comp 起動前から開いていた foot には `DISPLAY` が渡らない
  ので、`Super+Return` で新しい foot を開いて試す
- ウィンドウは出るが真っ黒／描画されない: そのまま症状とログを
  記録してほしい（描画経路の切り分けが必要）

## 10. ランチャー（発車、Phase 2）

`Super+D` で発車標風のランチャーが開き、`.desktop` アプリ一覧から
検索して起動できる。追加パッケージは不要（日本語アプリ名の表示には
§8 の `fonts-ipaexfont-gothic` があるとよい。無ければビットマップ
フォントで表示され、日本語は□になる）。

新しいアーティファクトに差し替えて、TTYから直接起動する（§7と同じ）:

```sh
chmod +x ~/gauge-comp
~/gauge-comp
```

foot が開いたら:

- [ ] `Super+D` で画面中央に黒地・LED橙の発車標パネルが開き、
      検索欄とアプリ一覧（最大10件）が表示される。もう一度
      `Super+D` で閉じる
- [ ] 一覧に foot / xterm / xclock 等が出る（ゲストに入っている
      アプリの `.desktop` 次第。下記の確認用 .desktop 参照）
- [ ] `foot` と打つと絞り込まれ、Backspace で戻る。上下キー
      （Ctrl+N / Ctrl+P でも可）で選択が移り、選択行が強調される
- [ ] Enter で選択中アプリが現在の番線に起動し、ランチャーが閉じる。
      閉じた後は元のウィンドウにフォーカスが戻る（文字が打てる）
- [ ] Esc で閉じる。パネルの外をクリックしても閉じる。
      行をクリックしても起動する
- [ ] 日本語名のアプリ（確認用 .desktop の「テキストエディタ」等）が
      文字化けせず表示される
- [ ] ランチャーを開いたまま `Super+2` で転線するとランチャーが
      閉じ、2番線にフォーカスが移る

ゲストは最小構成で `.desktop` が少ないことがある。その場合は確認用に
`.desktop` を作る（ランチャーは開くたびに再走査するので、作った直後に
開き直せば出る）:

```sh
mkdir -p ~/.local/share/applications
cat > ~/.local/share/applications/foot.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=foot
Name[ja]=ターミナル
Comment=Wayland terminal
Exec=foot
EOF
cat > ~/.local/share/applications/xterm.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=xterm
Comment=X11 terminal
Exec=xterm
EOF
cat > ~/.local/share/applications/xclock.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=xclock
Name[ja]=時計
Exec=xclock
EOF
cat > ~/.local/share/applications/editor.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Text Editor
Name[ja]=テキストエディタ
Comment=Edit text files
Exec=foot -e nano %f
Terminal=false
EOF
ls /usr/share/applications/ ~/.local/share/applications/
```

うまくいかない場合:

- `Super+D` で何も起きない: 設定で `launcher_key = false` に
  なっていないか、シェル（発車標バー）が出ているかを確認する。
  バーが出ていない場合はシェルが落ちているので、起動ログの
  `shell exited` を記録する。ログに `launcher toggle` が出るかも見る
- 一覧が空／少ない: `ls /usr/share/applications/` で `.desktop` の
  有無を確認し、上の確認用 .desktop を作る。`.desktop` が1つも無い
  場合は PATH 上の foot / xterm / xclock 等が代わりに出るはず
- 日本語が□になる: 日本語フォントが入っていない。
  `fc-list | grep -i ipaex` で確認し、§8 の
  `fonts-ipaexfont-gothic` を入れて gauge-comp を再起動する
- Enter で起動しない: ログの `gauge-shell: 発車 ...` /
  `failed to launch` を記録する
- 閉じた後に文字が打てない（フォーカスが戻らない）: そのまま
  症状を記録してほしい（フォーカス復帰まわりの切り分けが必要）

## 11. スクリーンショット（Phase 2）

`PrintScreen` または `Super+Shift+S` で画面全体を PNG 保存できる。
あわせて wlr-screencopy 対応で grim からも撮れるようになった。
追加パッケージは組み込み撮影には不要（grim 確認と xrdb 自動実行の
確認には下記参照）。

新しいアーティファクトに差し替えて、TTYから直接起動する（§7と同じ）:

```sh
chmod +x ~/gauge-comp
~/gauge-comp
```

foot が開いたら:

- [ ] `Super+Shift+S` を押す。ログに `screenshot requested` と
      `screenshot saved to /home/tooru/Pictures/gauge-....png` が出る
- [ ] `ls -l ~/Pictures/` で `gauge-YYYYMMDD-HHMMSS.png` ができている
      （`~/Pictures` が無ければ自動作成される）
- [ ] 画像を開いて確認する。画像ビューアが無ければホストへ scp して
      開く。**上下反転・左右反転・色化けが無いこと**、発車標バーと
      foot の文字が読めること（カーソルは写らないのが仕様）
- [ ] `PrintScreen` キーでも撮れる（ホスト側にキーが取られる場合は
      virt-manager の「キーの送信」から PrintScreen を送る）
- [ ] ランチャー（Super+D）を開いた状態で `Super+Shift+S` すると
      ランチャーのパネルも写る
- [ ] 続けて2回撮っても上書きされず、2枚目に `-1` が付く
      （同じ秒に撮った場合）

grim の確認（任意）:

```sh
sudo apt install -y --no-install-recommends grim
grim ~/grim-test.png
grim -g "0,0 400x300" ~/grim-region.png
ls -l ~/grim-test.png ~/grim-region.png
```

- [ ] `grim` で全画面が撮れ、画像が正しい向き・色で表示される
- [ ] `grim -g "0,0 400x300"` で左上 400x300 の範囲だけ撮れる

xrdb 自動実行の確認（xterm の日本語表示）:

- [ ] gauge-comp を再起動し、ログに `loaded /home/tooru/.Xresources
      via xrdb` が出る（`~/.Xresources` がある場合。`xrdb` が無い場合は
      `could not run xrdb` と出るので
      `sudo apt install -y --no-install-recommends x11-xserver-utils`）
- [ ] 手動で `xrdb -merge` しなくても、xterm で日本語が豆腐にならず
      表示される

うまくいかない場合:

- キーを押しても何も起きない: 設定で `screenshot_key = false` に
  なっていないか、ログに `screenshot requested` が出るかを確認する。
  PrintScreen はホストに取られていることがあるので
  `Super+Shift+S` でも試す
- `screenshot failed: ...` と出る: そのログ全文を記録する
  （オフスクリーン描画・読み戻しのどこで失敗したかが分かる）
- 画像が上下反転している／色がおかしい: その画像自体を送ってほしい
  （読み戻しの向き・チャンネル順の切り分けに使う）
- grim が `compositor doesn't support wlr-screencopy-unstable-v1` と
  言う: 古いアーティファクトのままになっていないか確認する
- grim が固まる／`failed` になる: grim の出力と gauge-comp のログを
  記録する

## 12. オーバービュー（編成表、Phase 2）

`Super+O` で「編成表」オーバービューが開き、全番線のウィンドウが
番線ごとに一覧表示される。選んだウィンドウの番線へ転線して
フォーカスする。追加パッケージは不要（ランチャーと同じシェル内UI。
日本語タイトル表示には §8 の日本語フォントがあるとよい）。

前提の準備（手貼りは最小）: 新しいアーティファクトに差し替えて
TTYから直接起動し（§7と同じ）、ウィンドウを複数番線に散らす。

- `Super+Return` で foot を開く（1番線）
- `Super+2` → `Super+Return` で2番線にも foot、`Super+3` で3番線は空のまま
- `Super+1` で1番線へ戻る

確認:

- [ ] `Super+O` で編成表が開く。ログに `overview toggle` と
      `overview open` が出る。1〜9番線の見出し（番線番号・普通/編成/
      特急・両数）が出て、現在の番線に「▶ 現在」が付く
- [ ] ウィンドウのある番線に号車ごとの行（タイトル、右に app_id）が出て、
      フォーカス中のウィンドウに「● フォーカス中」が付く。最初から
      フォーカス中の行が選択されている
- [ ] 空の番線に「（空車）」の行が出る
- [ ] 上下キー／Tab（Shift+Tab で逆）で選択が動き、見出し行は飛ばす。
      端まで行くと反対側へ回る。左右キーで番線単位に飛ぶ
- [ ] 2番線の foot を選んで Enter: 編成表が閉じ、2番線へ転線して
      その foot にフォーカスが移る（そのまま文字が打てる）。ログに
      `overview command` と「編成表から2番線の車両へ転線・フォーカス」
- [ ] 空の番線（3番線など）の「（空車）」を選んで Enter: その番線へ
      転線する
- [ ] `Esc` で閉じて元のウィンドウにフォーカスが戻る。`Super+O` でも
      開閉できる
- [ ] マウスでもホバーで選択、クリックで転線・フォーカス、パネル外
      クリックで閉じる
- [ ] ランチャー（Super+D）を開いた状態で `Super+O` を押すと
      ランチャーが閉じて編成表が開く（逆も同じ。同時には出ない）
- [ ] 編成表を開いたまま `Super+2` 等で転線すると編成表は閉じる
- [ ] タイトルが変わるアプリ（foot で `printf '\033]0;テスト"題\007'` 等）
      でも編成表の表示が追従し、壊れない。xterm / xclock（X11）の
      タイトル・クラスも出る
- [ ] 特急（Super+T で全画面）の番線で、隠れているウィンドウを
      編成表から選ぶと、そのウィンドウが全画面表示になって
      フォーカスする
- [ ] 設定 `overview_key = false`（`~/.config/gauge/config.toml`）で
      `Super+O` が効かなくなる（再起動後）

うまくいかない場合:

- `Super+O` で何も起きない: 発車標バー（シェル）が出ているか、設定
  `overview_key`、ログの `overview toggle` / `shell exited` を確認する
- Enter しても転線しない: ログの `overview command` と
  「編成表から〜」/ `unknown window id` の有無を記録する。
  `$XDG_RUNTIME_DIR/gauge/command.json` ができているかも見る
- タイトルが空・文字化けする: そのアプリ名と、表示された文字列を
  記録する（xdg-shell の title/app_id か X11 の WM_NAME/WM_CLASS を
  読んでいる）

## 13. 通知（車内放送、Phase 2）

シェルが `org.freedesktop.Notifications`（D-Bus）を受け、画面右上に
「車内放送」カードを積んで表示する。クリックで閉じ、キーボード
フォーカスは奪わない。確認用に `notify-send`（`libnotify-bin`）だけ
追加する（無ければ gdbus でも可）。

```sh
sudo apt install -y --no-install-recommends libnotify-bin
```

前提: 新しいアーティファクトで TTY から直接起動（§7と同じ）。
起動ログに `車内放送 (org.freedesktop.Notifications) ready` が出ること。
出ずに `notifications unavailable` なら、その行をそのまま記録する
（他デーモンが名前を持っている／セッションバスに届いていない等。
その場合もバー等は通常通り動くはず）。

確認（foot の中で実行）:

- [ ] `notify-send 'まもなく発車します' '3番線から特急が発車します'` で
      右上（バーの下）に黒地・LED橙のカードが出て、約5秒で消える。
      下端のバーが残り時間で縮む
- [ ] `notify-send -u critical -t 0 '緊急停止' '運転を見合わせています'`
      で赤枠・「緊急 ・常時」表示になり、消えない。カードを
      クリックすると閉じる
- [ ] `notify-send -u low '新着メール 1件'` は暗めの枠で出る
- [ ] 連続で6件送ると最大4件まで表示され、「ほか 2件 待機中」が出て、
      上が消えるたびに次が繰り上がる
      （`for i in 1 2 3 4 5 6; do notify-send "放送 $i"; done`）
- [ ] 置換: `id=$(notify-send -p -t 0 '進捗 10%')` のあと
      `notify-send -r "$id" -t 0 '進捗 90%'` で同じ位置のカードが
      書き換わる（増えない）
- [ ] `notify-send '件名' '<b>太字</b>と &amp; 記号'` でタグが
      そのまま表示されず「太字と & 記号」になる
- [ ] ランチャー（Super+D）や編成表（Super+O）を開いた状態で
      通知が来ても、文字入力・選択・Enter がそのまま効く
      （通知が操作を奪わない）。カード外のクリックも効く
- [ ] 特急（全画面）の番線でもカードが手前に出る
- [ ] 設定 `notifications = false`（`~/.config/gauge/config.toml`）で
      再起動すると `notifications disabled by config` と出て、
      `notify-send` してもカードが出ない（エラーになるか
      他デーモンへ行く）

うまくいかない場合:

- `notify-send` がエラー／何も出ない: 起動ログの `車内放送` の行と、
  foot で `echo $DBUS_SESSION_BUS_ADDRESS` を記録する。空なら
  `export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus`
  してから `notify-send` を再試行し、結果を記録する
- カードが出るが日本語が□になる: §8 の日本語フォントを確認する
  （ランチャーと同じフォント探索）
- カードがバーの上に重なる／位置がずれる: バー位置設定
  （`bar_position`）とあわせて画面の写真を記録する

## 14. ロック（入庫、Phase 2）

Super+L で画面をロックする。実体は ext-session-lock 対応の
swaylock を、黒地・LED橙の見た目で起動する形。ロック中は通常の
ウィンドウ・発車標バー・ランチャー・通知が一切見えず、入力も
ロック画面だけに渡る。解除はログインパスワード。

まず swaylock を入れる（PAM設定も一緒に入る）:

```sh
sudo apt install -y --no-install-recommends swaylock
which swaylock
```

前提: 新しいアーティファクトで TTY から直接起動（§7と同じ）。
**確認の前に逃げ道を把握しておくこと**（下の「詰まったとき」）。
パスワードはゲストのログインパスワード。日本語入力がONの
状態からでも打てるかも含めて見る。

確認:

- [ ] foot 等を開いた状態で Super+L → 画面全体が黒くなり、
      中央にLED橙のリング（インジケータ）が出る。通常ウィンドウ・
      発車標バー・通知カードが見えない
- [ ] キーを打つとリングにハイライトが入る。間違ったパスワードで
      Enter → リングが赤くなり「失敗回数」が出て、解除されない
- [ ] 正しいパスワードで Enter → 解除され、ロック前の番線・
      ウィンドウ・フォーカスに戻る。バーも戻る
- [ ] ロック中に Super+Shift+Q（終了）・Super+Return（ターミナル）・
      Super+1..9（転線）・Super+D / Super+O・PrintScreen /
      Super+Shift+S を押しても何も起きない（終了も撮影もされない）
- [ ] ロック中にマウスを動かす／クリックしても通常画面は出ず、
      クリックが下のウィンドウに届いていない（解除後に確認）
- [ ] ロック中に通知を送っても（別VTやSSHから `notify-send` 等）
      ロック画面の上に出ない。解除後に表示される／消えているのは
      どちらでも可、そのまま記録する
- [ ] 日本語入力ON（fcitx5で変換できる状態）で Super+L しても、
      パスワードがそのまま打てて解除できる。解除後も日本語入力が
      そのまま使える
- [ ] X11アプリ（xterm等）を開いた状態でロックしても解除でき、
      解除後に xterm がそのまま使える
- [ ] 設定 `lock_key = false`（`~/.config/gauge/config.toml`）で
      再起動すると Super+L でロックしない
- [ ] 設定 `lock_command = "swaylock -c 000000"` のように差し替える
      と、その見た目でロックする（色は `#` なしの rrggbb で書く。
      設定ファイルの `#` はコメント扱いのため）
- [ ] （任意・上級）ロック中に別VT（Ctrl+Alt+F2）へ切り替え、
      Ctrl+Alt+F1 等で戻るとロック画面のままである

詰まったときの逃げ道（重要）:

- パスワードが通らない／リングが出ず黒画面のまま:
  まず Super+L をもう一度押す（ロック画面の再起動・引き継ぎ。
  ロッククライアントが落ちていた場合はこれで復旧する設計）
- それでも駄目なら Ctrl+Alt+F2 で別VTへ逃げる。virt-manager では
  「キーの送信」メニューから送るとゲストに届く（ホストに取られる
  ことがある）。別VTでログインできれば `pkill swaylock` のあと
  元のVTに戻り、Super+L で再起動するか、gauge-comp 自体を
  終了して起動し直す
- 別VTにも行けない場合は VM を再起動する（作業中のアプリは
  落ちる）。その旨と、直前にやった操作・画面の写真を記録する
- swaylock が入っていない状態で Super+L を押した場合はロック
  されず、ログに `could not start lock command` と
  `session is NOT locked` が出るはず。出ていればその行を記録する

うまくいかない場合:

- Super+L で何も起きない: 起動ログの `入庫` の行（起動したか、
  `could not start lock command` か）と `which swaylock` を記録する。
  設定 `lock_key = false` になっていないかも確認する
- 黒画面のままリングが出ない: ログの `入庫完了 (session locked)` の
  有無を記録する。無ければロック確定前の問題、有れば swaylock の
  描画側の問題として切り分けられる
- 正しいはずのパスワードで解除できない: Caps Lock、キーボード
  レイアウト（日本語配列で記号がずれる等）、日本語入力ONのまま
  になっていないかを確認する。別VTで同じパスワードでログイン
  できるかも記録する
- 解除後にバーが出ない／フォーカスがおかしい: その状態の写真と
  ログ末尾を記録する（シェルはロック中も生きている想定）


## 15. 自動起動（出庫、Phase 2）

起動時に XDG autostart の .desktop を実行する。対象は
`~/.config/autostart/` と `/etc/xdg/autostart/`（同名なら
ユーザー側が優先）。設定 `autostart = false`
（`~/.config/gauge/config.toml`）で全体を止められる。

前提: 出庫入りの新しいアーティファクトで TTY から直接起動
（§7と同じ）。まず目印ファイルを作るエントリを置く。ゲストの
foot で1行ずつ実行する:

```sh
mkdir -p ~/.config/autostart
printf '[Desktop Entry]\nType=Application\nName=Gauge Test\nExec=sh -c "date >> $HOME/autostart-test.log"\n' > ~/.config/autostart/gauge-test.desktop
cat ~/.config/autostart/gauge-test.desktop
ls /etc/xdg/autostart/ 2>/dev/null
```

確認:

- [ ] gauge-comp を起動し直すと `~/autostart-test.log` に日時が
      1行増える。起動ログに `autostart （出庫）: Gauge Test` と
      `1 entr(ies) launched`（件数は環境による）が出る
- [ ] `Exec=xclock` のエントリ（`~/.config/autostart/xclock.desktop`）
      を置いて起動し直すと、操作しなくても xclock が開く
      （x11-apps が必要。XWayland 経由で日本語入力等は不要）
- [ ] `/etc/xdg/autostart/` に fcitx5 のエントリがある環境では、
      起動ログに `skipping ... already started by the compositor`
      が出て、fcitx5 が二重起動しない（日本語入力が通常通り使える）
- [ ] エントリに `Hidden=true` を足して起動し直すと実行されない。
      `OnlyShowIn=GNOME;` でも実行されず、`OnlyShowIn=Gauge;` なら
      実行される
- [ ] 設定 `autostart = false` で起動し直すと、どのエントリも
      実行されず、ログに `autostart （出庫） disabled by config` が出る
- [ ] 確認後、テスト用エントリ
      （`~/.config/autostart/gauge-test.desktop` 等）を消す

うまくいかない場合:

- 何も実行されない: 起動ログの `autostart` の行（件数・disabled・
  failed）と `ls ~/.config/autostart/ /etc/xdg/autostart/`、
  エントリの中身を記録する。`Exec` のプログラムが入っているか
  （`which xclock` 等）も見る
- 実行されるがすぐ落ちる: `Exec` を foot で直接実行してエラーを見る。
  環境変数（`WAYLAND_DISPLAY` / `DISPLAY`）は起動時のものが渡る想定


## 16. 音量・輝度・ネットワーク表示＋メディアキー（Phase 2）

発車標バーの時計左に `VOL 65%` / `BRI 80%` / `NET <IP>` が出る。
取れない項目は隠れるので、音声・バックライトの無いVMでは
ネットワークだけ出るのが正常。設定 `bar_indicators = false` で
表示を、`media_keys = false` で音量・輝度キー処理を止められる。

前提: 新しいアーティファクトで TTY から直接起動（§7と同じ）。
ゲストの foot で現在の環境を確認する:

```sh
ls /sys/class/net/ && cat /sys/class/net/*/operstate
ls /sys/class/backlight/ 2>/dev/null || echo "no backlight"
which wpctl pactl brightnessctl
hostname -I
```

確認:

- [ ] バーの時計左に `NET <hostname -I のIP>` が出る
      （切断時は暗い `NET --`）
- [ ] 音量: ゲストに音声がある場合のみ。`wpctl get-volume
      @DEFAULT_AUDIO_SINK@`（無ければ `pactl get-sink-volume
      @DEFAULT_SINK@`）の値とバーの `VOL` が一致し、ミュートで
      暗い `VOL MUTE` になる。音声が無いVMでは `VOL` が出ないのが
      正常。試すなら `sudo apt install -y --no-install-recommends
      wireplumber pipewire pipewire-pulse`（wpctl は wireplumber
      同梱）か `pulseaudio-utils`（pactl）
- [ ] 輝度: `/sys/class/backlight` がある場合のみ `BRI` が出て
      値が `brightness / max_brightness` と一致する。無いVMでは
      出ないのが正常
- [ ] メディアキー: 音量上げ下げ・ミュート、輝度上げ下げキーを
      押すと値が5%刻みで変わり、バー表示も追随する（最大1.5秒
      遅れ）。キーがホストに取られる場合は virt-manager の
      「キーの送信」や、foot で `wpctl set-volume
      @DEFAULT_AUDIO_SINK@ 5%+` して表示追随だけ見る
- [ ] 入庫（Super+L）中も音量・輝度キーが効く
- [ ] 設定 `bar_indicators = false` で起動し直すと表示が消え、
      `media_keys = false` ではキーが効かなくなる

うまくいかない場合:

- `NET` が出ない／IPが違う: 上の `ls /sys/class/net/` と
  operstate、`hostname -I` の出力を記録する
- `VOL` が出ない: `which wpctl pactl` と
  `wpctl get-volume @DEFAULT_AUDIO_SINK@` の出力を記録する
  （サーバー未起動だとエラーになる。その場合は表示なしが正常）
- 輝度キーが効かない: `which brightnessctl` と
  `brightnessctl set 5%+` の出力を記録する。brightnessctl が
  無い場合は sysfs 書込を試すが、権限で失敗することがある


## 17. 画面共有（portal、Phase 2）

Firefox / Chromium / OBS の画面共有を、xdg-desktop-portal →
xdg-desktop-portal-wlr → wlr-screencopy（dmabuf）→ PipeWire の
経路で動かす。モニタ全体の共有のみ（単一出力、カーソルは
写らない）。ウィンドウ単位の共有は未対応。設定
`portal = false` で連携（環境変数 export と screencopy の
dmabuf 提供）を止められる（grim の shm 撮影は残る）。

前提: 新しいアーティファクト。まずゲストへセットアップ
スクリプトをコピーして実行する（SSH越しでも可、冪等）:

```sh
# ホストから
scp guest-portal-setup.sh tooru@<ゲストIP>:~/
# ゲストで（SSHでもfootでも）
sh ~/guest-portal-setup.sh
```

スクリプトは apt で xdg-desktop-portal /
xdg-desktop-portal-wlr / pipewire / wireplumber /
pipewire-pulse を入れ、
`~/.config/xdg-desktop-portal/gauge-portals.conf`
（＋保険の `portals.conf`）に ScreenCast/Screenshot → wlr、
`~/.config/xdg-desktop-portal-wlr/config` に
`chooser_type=none`（単一出力なので選択不要）を書き、
PipeWire/WirePlumber のユーザーサービスを enable して、
診断ブロックを表示する。既存設定は `.bak-gauge` に退避される。

その後 gauge-comp を再起動する（TTYから直接起動、§7と同じ。
環境変数の export と linux-dmabuf グローバルは起動時に行う）。
起動ログに次が出ること:

- `renderer dmabuf formats: N reported (...; Xrgb8888: ...), M linear advertised [...]`
  （レンダラが implicit modifier（`Invalid`）しか報告しなくても、
  linear 版を合成して広告する。virtio-gpu/Mesa 向け）
- `linux-dmabuf global (M linear formats, screencopy dmabuf on)`
- `portal session environment exported (WAYLAND_DISPLAY DISPLAY ...)`
- `portal services restarted (xdg-desktop-portal-wlr.service xdg-desktop-portal.service)`
  （環境変数 export 後、古い環境や `failed` 状態の portal を
  reset-failed＋再起動する。`portal = false` のときはしない）

確認（軽い順）:

- [ ] foot で環境が揃っている:
      `echo $XDG_CURRENT_DESKTOP $WAYLAND_DISPLAY $DISPLAY`
      が `Gauge wayland-N :M` になる
- [ ] systemd 側にも届いている:
      `systemctl --user show-environment | grep -E 'WAYLAND|XDG_CURRENT'`
      に gauge-comp の値が出る
- [ ] portal が wlr バックエンドを選ぶ:
      `busctl --user get-property org.freedesktop.portal.Desktop \
        /org/freedesktop/portal/desktop \
        org.freedesktop.portal.ScreenCast AvailableSourceTypes`
      がエラーなく `u 1`（1 = MONITOR）を返す
- [ ] 実共有: Firefox（無ければ
      `sudo apt install -y --no-install-recommends firefox`。
      snap 版だと portal 経路が変わることがあるので注意）で
      `about:webrtc` か任意の WebRTC テストページを開き、
      画面共有を開始すると、選択ダイアログなしでデスクトップ
      全体（バー＋ウィンドウ）が上下反転・色化けなく写る。
      OBS でも可（ソース追加 → 画面キャプチャ (PipeWire)）
- [ ] 共有中に転線（Super+2）・ウィンドウ移動が追随する。
      入庫（Super+L）中は共有映像が止まる／黒くなる
      （ロック画面も含め一切渡さない仕様）
- [ ] 共有を止めて再度開始できる（2回目も写る）
- [ ] 設定 `portal = false` で起動し直すと、ログの
      screencopy dmabuf が off になり環境変数 export も
      行われない（grim は引き続き撮れる）

うまくいかない場合:

- 共有開始で何も起きない／すぐ終わる:
  `journalctl --user -u xdg-desktop-portal -u xdg-desktop-portal-wlr -n 100`
  と gauge-comp のログ（dmabuf / screencopy の行）を記録する
- `linux-dmabuf global` が出ない、または
  `no linear or implicit dmabuf formats`: レンダラが linear も
  implicit も報告していない。`renderer dmabuf formats:` の行と
  起動ログ全体を記録する（この場合は shm 経路に
  フォールバックするが、portal-wlr の shm は環境によって壊れる）
- portal-wlr が `Compositor supports neither ext_image_copy_capture
  or wlr_screencopy!` で落ちる: screencopy だけでなく
  `zwp_linux_dmabuf_v1` が無い場合も同じ文面になる。
  `WAYLAND_DISPLAY=wayland-N wayland-info | grep interface` で
  `zwlr_screencopy_manager_v1` と `zwp_linux_dmabuf_v1` の両方と、
  起動ログの `renderer dmabuf formats:` 行を記録する
- 映像が上下反転・色化け: その画面の写真と、使ったアプリ
  （Firefox/OBS）とバージョンを記録する
- portal が gtk 等の別バックエンドを選ぶ:
  `cat ~/.config/xdg-desktop-portal/gauge-portals.conf` と
  `echo $XDG_CURRENT_DESKTOP`（foot と
  `systemctl --user show-environment` の両方）を記録する。
  設定を変えたら
  `systemctl --user reset-failed xdg-desktop-portal-wlr xdg-desktop-portal`
  のうえで
  `systemctl --user restart xdg-desktop-portal-wlr xdg-desktop-portal`
  （gauge-comp 起動時にも自動で同じことをする）
- PipeWire が動いていない:
  `systemctl --user status pipewire wireplumber` の出力を記録する


## 18. greetd ログインセッション（Phase 2 最後）

再起動すると VT1 にログイン画面が出て、ユーザー名・パスワードで
Gauge OS が起動する形。実体は greetd ＋ greeter
（tuigreet があればそれ、無ければ greetd 同梱の agreety）。
Ubuntu 24.04 には tuigreet パッケージが無い可能性が高く、
その場合は agreety（agetty 風の文字画面）になるのが正常。
（2026-12-22 VM実地: ゲストは Ubuntu 26.04.1 で tuigreet あり。
getty@tty1 と競合して文字が重なったため mask が必要で、
mask 後 tuigreet からログインして Gauge 起動を確認済み）
設定で止める類のものではなく、戻し方は下記の disable。

前提: 最新アーティファクトが `~/gauge-comp` にあること
（スクリプトが `/usr/local/bin/gauge-comp` へ install する。
以後アーティファクトを差し替えたらスクリプトを再実行して
`/usr/local/bin` 側も更新する）。まずセットアップスクリプトを
コピーして実行する（SSH越しでも可、冪等、sudo が必要）:

```sh
# ホストから
scp guest-greetd-setup.sh tooru@<ゲストIP>:~/
# ゲストで（SSHでもfootでも）
sh ~/guest-greetd-setup.sh --check   # まず確認だけ（何も変えない）
sh ~/guest-greetd-setup.sh
```

スクリプトは apt で greetd（＋あれば tuigreet）を入れ、
`~/gauge-comp` を `/usr/local/bin/gauge-comp` へ install し、
`/usr/share/wayland-sessions/gauge.desktop`
（`Exec=/usr/local/bin/gauge-comp`、`DesktopNames=Gauge`）と
`/etc/greetd/config.toml`（vt=1、greeter ユーザーは
`_greetd` 等を自動検出）を書き、`systemctl enable greetd` と
既定ターゲットの graphical.target 化と、VT1 の通常ログイン
（getty@tty1）の mask まで行う（mask しないと getty と
tuigreet が同じ画面を取り合い、文字が重なって打てなくなる）。
**即時起動はしない**ので、実行直後は何も変わらない。
既存設定は `.bak-gauge` に退避される。
最後に出る診断ブロックをそのまま貼り返してほしい。

確認（スクリプト実行後）:

- [ ] 診断ブロックで greetd（と tuigreet か agreety）が見つかり、
      `greetd is-enabled: enabled`、default target が
      `graphical.target` になっている
- [ ] `sudo reboot` すると VT1 にログイン画面が出る
      （tuigreet: 時計付きの画面、F3 でセッション一覧に
      「Gauge OS」が出る／agreety: `login:` の文字画面）
- [ ] ユーザー名とパスワードを入れると Gauge OS が起動し、
      発車標バーと foot が出て文字が打てる（§7 と同じ状態）
- [ ] foot で `echo $XDG_CURRENT_DESKTOP $XDG_SESSION_DESKTOP`
      が `Gauge gauge` になる。日本語入力（§8）・ランチャー
      （§10）等も通常通り使える
- [ ] 間違ったパスワードではログインできず、ログイン画面に
      戻る／留まる
- [ ] `Super+Shift+Q` で gauge-comp を終了するとログイン画面に
      戻り、もう一度ログインできる
- [ ] ログイン中に `Ctrl+Alt+F2` で別VTのTTYログインに移れ、
      `Ctrl+Alt+F1` で Gauge に戻って固まらない
      （ホストにキーが取られる場合は virt-manager の
      「キーの送信」から送る）

詰まったときの逃げ道（重要）:

- ログイン画面が出ない／黒画面／固まる:
  `Ctrl+Alt+F2` で別VTへ逃げ、TTYログインして
  `journalctl -b -u greetd` の出力を記録する
- 従来のTTYログインに戻す（別VTかSSHから）:

  ```sh
  sudo systemctl disable greetd
  sudo systemctl unmask getty@tty1.service
  sudo systemctl set-default multi-user.target
  sudo reboot
  ```

- 別VTにも行けない場合は VM を再起動し、SSH から上の
  disable を実行する（SSH は greetd と無関係に使える）。
  その旨と画面の写真を記録する

うまくいかない場合:

- ログイン画面の文字が重なる／打てない: getty@tty1 との競合。
  VM画面では打たず、ホストから SSH で入って
  `sudo systemctl mask getty@tty1.service` と
  `sudo systemctl restart greetd` を実行する
  （現行スクリプトは mask 済みなので、旧スクリプトで
  セットアップした場合のみ）
- スクリプトが「tuigreet パッケージなし」と言う: Ubuntu 24.04
  では想定内。agreety で進む。ログイン画面が文字だけでも
  故障ではない
- スクリプトが途中で中止する: 中止理由の行と診断ブロック
  （`--check` の出力）を記録する。中止時は有効化していない
  ので再起動しても従来通り
- ログイン画面は出るがログイン後にすぐ戻る:
  gauge-comp が即終了している。別VT/SSH で
  `journalctl -b -u greetd` と `/usr/local/bin/gauge-comp` の
  有無・実行可否（`ls -l`）を記録する。アーティファクトを
  差し替えたのにスクリプトを再実行していない場合は古い
  `/usr/local/bin/gauge-comp` が起動する
- パスワードが通らない: Caps Lock、キーボードレイアウトを
  確認し、別VTで同じパスワードでログインできるか記録する

## 19. 塗装テーマ（Phase 3）

内蔵シェル（発車標バー・ランチャー・編成表・車内放送）の色を
設定 `theme` で切り替える。値は `led`（発車標LED、既定。
黒地・LED橙で従来通り）/ `tokkyu`（国鉄特急色。クリーム地・
朱色）/ `kamotsu`（貨物更新色。薄灰地・青）/ `sl`
（蒸気機関車。黒地・真鍮色）/ `shinkansen`（新幹線。白地・青）。
外部シェル（`shell_command`）には効かない。色はシェル起動時に
読むので、**変更したら gauge-comp を再起動する**（実行中に
書き換えても変わらない）。

前提: 塗装テーマ入りの新しいアーティファクトで TTY から直接
起動（§7と同じ）。`~/.config/gauge/config.toml` に次の1行を
足す（既に `theme` の行があれば書き換える。重複させない）:

```toml
theme = "tokkyu"
```

まず設定点検で読み取りを確認する（foot の中で実行）:

```sh
~/gauge-comp --check-config
```

確認:

- [ ] `--check-config` の実効設定に `theme = tokkyu` が出て、
      警告なし（結果: OK）になる
- [ ] 再起動すると発車標バーがクリーム地・朱色になる
      （現在番線は朱色のブロックにクリーム色の数字、時計も
      朱色。占有ドット・レイアウト記号・インジケーターも
      同じ配色で、黒地・LED橙の部分が残らない）
- [ ] Super+D のランチャー（発車）もクリーム地・朱色の枠／
      選択行になり、パネル外も薄いクリーム色に透ける。
      検索・選択・Enter 起動は通常通り
- [ ] Super+O の編成表も同じ配色（番線ヘッダーの帯、選択行、
      「▶ 現在」表示）で、転線・フォーカスは通常通り
- [ ] 車内放送（§13）も同じ配色:
      `notify-send 'まもなく発車します' '3番線から特急が発車します'`
      でクリーム地・朱枠のカード、
      `notify-send -u critical -t 0 '緊急停止' '運転を見合わせています'`
      で赤枠・薄赤地のカード（クリックで閉じる）、
      `notify-send -u low '新着メール 1件'` で暗めのカード
- [ ] `theme = "kamotsu"` / `"sl"` / `"shinkansen"` でも
      それぞれ再起動でバー・ランチャー・編成表・車内放送の
      色が変わり、文字が読める
- [ ] `theme = "led"` に戻す（または行を消す）と、再起動で
      従来の黒地・LED橙に完全に戻る
- [ ] （任意）`theme = "yamanote"` のような不正値では、
      `--check-config` が行番号付きで警告し（使える値の一覧
      付き）、起動は止まらず前の値（既定なら led）の色で出る

うまくいかない場合:

- 色が変わらない: gauge-comp を再起動したか、`theme` の行が
  重複していないか（後の行が優先され警告になる）、
  `--check-config` の `theme =` の表示と起動ログの
  `theme=` を記録する。外部シェル（`shell_command`）を
  使っている場合は内蔵シェルでないので効かない
- 一部だけ旧色（黒地・LED橙）が残る／文字が読めない:
  どの画面（バー／ランチャー／編成表／車内放送）のどこかと
  `theme` の値、画面の写真を記録する

## 20. 運転台（設定画面、Phase 3）

`Super+,`（カンマ）で運転台（設定画面）を開閉する。安全に
編集できる24項目（塗装テーマ、発車標バーの位置/高さ/
インジケーター、車内放送、番線数、初期レイアウト、バックエンド、
各種キー・機能のON/OFF）を一覧表示し、変更はその場で
`~/.config/gauge/config.toml` へ保存される。コマンド/パス系
（`terminal`、`shell_command`、`input_method_command`、
`screenshot_dir`、`lock_command`）は一覧に出ない（直接編集）。
塗装テーマだけはシェルに即時反映され、それ以外は gauge-comp の
再起動後に反映される（画面下部にも表示される）。

前提: 運転台入りの新しいアーティファクトで TTY から直接起動
（§7と同じ。greetd 経由でも可）。確認前に設定ファイルの
バックアップを取っておくと戻しやすい:

```sh
cp ~/.config/gauge/config.toml ~/.config/gauge/config.toml.bak 2>/dev/null; echo ok
```

確認:

- [ ] `Super+,` で「運転台 SETTINGS」パネルが開き、項目が
      日本語ラベル＋キー名＋現在値で並ぶ（選択行は塗装色の帯、
      値に ◀ ▶ が付く）。`Esc` / もう一度 `Super+,` /
      パネル外クリックで閉じる
- [ ] 上下キー・Tab / Shift+Tab・Ctrl+N / Ctrl+P で選択が動き、
      端で回る。マウスホバーでも選択が追従する
- [ ] 塗装テーマの行で ←→ を押すと値が変わり、運転台と
      発車標バーの色がその場で切り替わる。下部に
      「保存しました（塗装はすぐ反映されます）」と出る
- [ ] ON/OFF 項目（例: 車内放送）で Enter を押すと ON/OFF が
      切り替わり、下部に「保存しました（再起動後に
      反映されます）」と出る。値エリアのクリックでも変わる
      （左寄り=前、右寄り=次。ラベル側クリックは選択のみ）
- [ ] 番線の数・バーの高さが ←→ で増減し、範囲（1..=16 /
      16..=128）で止まる
- [ ] 閉じてから foot で設定ファイルを見ると、変更したキーだけが
      書き換わり、他の行・コメントは残っている:

```sh
cat ~/.config/gauge/config.toml
~/gauge-comp --check-config
```

- [ ] `--check-config` が警告なし（結果: OK）で、変更した値が
      実効設定に出る
- [ ] gauge-comp を再起動すると、塗装以外の変更（例: バーの
      位置・番線数・OFFにした機能）も反映される
- [ ] ランチャー（Super+D）や編成表（Super+O）を開いた状態で
      `Super+,` を押すと運転台に切り替わり、逆も同様。
      運転台表示中に転線（Super+数字）すると閉じる
- [ ] （任意）設定に `settings_key = false` と書いて再起動すると
      `Super+,` で開かなくなる（戻すときは行を消すか true にする）

うまくいかない場合:

- 開かない: 発車標バー（シェル）が出ているか、設定
  `settings_key`、起動ログの `settings toggle` /
  `settings open` の行を記録する。外部シェル
  （`shell_command`）では運転台は出ない
- 保存できない旨が下部に出る: その文面と
  `ls -la ~/.config/gauge/` の出力を記録する
- 色が即時反映されない／文字が読めない: どのテーマで
  どの画面かと、画面の写真を記録する

## 21. 連結レイアウト（編成レイアウト、Phase 3）

ウィンドウを車両のように横一列に連結し、画面幅を超えたら
横スクロールで送るレイアウト。既存の編成（タイル）とは別の
種別で「連結」と表示される。

前提: 連結入りの新しいアーティファクトをゲストに入れ、
greetd経由で使う場合は `/usr/local/bin/gauge-comp` も更新する
（`sudo install -m 755 ~/gauge-comp /usr/local/bin/gauge-comp`）
してからログインし直す。

- [ ] footを3つ開き、`Super+T` を2回押す（普通→編成→連結）と
      3両が横一列に並び、画面には2両（各画面幅の半分・全高）が
      見えて3両目は右に隠れる。バーのレイアウト記号が連結（▭▭）
- [ ] `Super+→` で次の車両へフォーカスが移り、列が左へスクロール
      して3両目が見える。`Super+←` で戻る。端では反対側へ回る
- [ ] 連結のまま新しいfootを開くと編成の末尾（右端）に増結され、
      自動でスクロールして見える
- [ ] 真ん中の車両を閉じると残りが詰まり、空白が残らない
- [ ] 隠れている車両を編成表（Super+O）で選ぶと、転線後に
      スクロールしてその車両が見える
- [ ] `Super+T` で特急→普通と循環し、普通では元の位置・サイズに
      戻る。編成（タイル）も従来通り
- [ ] 運転台（Super+,）で「連結の1車両の幅」を変えて再起動すると
      車両幅が変わる（例: 画面幅の75%なら1両と少しが見える）
- [ ] （任意）設定 `formation_in_cycle = false` で再起動すると
      Super+T が普通→編成→特急と連結を飛ばす

うまくいかない場合:

- 連結にならない: 古いバイナリの可能性。`~/gauge-comp --help` と
  `/usr/local/bin/gauge-comp --help` に formation の行があるか確認
- スクロールしない／車両が欠ける: 何両目で起きたかと画面の写真、
  起動ログの layout 行を記録する

## 22. アニメーション（動き、Phase 3）

連結スクロール・転線・レイアウト切替・ウィンドウ開閉が
イージング（最初速く、止まる前に減速）で滑らかに動く。
位置だけが補間され、サイズは即時適用される。

前提: アニメーション入りの新しいアーティファクトをゲストに
入れ、greetd経由で使う場合は `/usr/local/bin/gauge-comp` も
更新する（`sudo install -m 755 ~/gauge-comp /usr/local/bin/gauge-comp`）
してからログインし直す。既定で有効（`animations = true`、
`animation_ms = 220`）。

- [ ] 連結（§21）でfootを3つ以上開き、`Super+→` / `Super+←` で
      列が一瞬で跳ばず、滑らかにスクロールして止まる
- [ ] `Super+2` / `Super+1` の転線で、切替先のウィンドウが
      進行方向（右／左）からスライドインして収まる
- [ ] `Super+T` のレイアウト切替で、ウィンドウが新しい位置へ
      滑らかに移動する（サイズはすぐ変わってよい）
- [ ] 編成（タイル）で新しいfootを開く／閉じると、既存の
      ウィンドウが滑らかに詰め直される
- [ ] 運転台（Super+,）に「動き（スクロール・転線・切替）」と
      「動きの長さ」があり、OFFや0msに変えて再起動すると
      従来通り即時切替になる。長くする（例: 600ms）と
      ゆっくり動く
- [ ] アニメーション中でも入力（文字入力・クリック・転線）が
      遅れたり固まったりしない

うまくいかない場合:

- 動きが無い: 古いバイナリの可能性。`~/gauge-comp --help` と
  `/usr/local/bin/gauge-comp --help` に animations の行があるか、
  設定 `animations` / `animation_ms` を確認する
- カクつく／途中で止まる: 何の操作で起きたかと画面の写真
  （動画が撮れれば動画）を記録する

## 23. .deb 配布（Phase 4）

Actions のアーティファクトが2つになる。従来の `gauge-comp`
（バイナリ単体、§5 の手順）と、新しい `gauge-os-deb`
（`gauge-os_<バージョン>_amd64.deb`）。`.deb` で入れると
`/usr/bin/gauge-comp` 一本化＋セッションファイル同梱になり、
`~/gauge-comp` と `/usr/local/bin/gauge-comp` の両方を揃える
手間（§5・§18・§22 の注意）が無くなる。バージョンは
`0.1.0+build<ビルド番号>` の形で、番号が大きいほど新しい。

導入（初回）も更新（2回目以降）も同じコマンド:

```sh
# ホストから（zip は Actions の gauge-os-deb アーティファクト）
scp gauge-os-deb.zip ユーザー名@ゲストのIP:~/
# ゲストで（SSHでもfootでも。sudo のパスワードを聞かれることがある）
cd ~ && unzip -o gauge-os-deb.zip
sudo apt install ./gauge-os_*.deb
```

- apt は既定で Recommends（foot / fcitx5 + Mozc / xwayland /
  swaylock / grim / xdg-desktop-portal(-wlr) / pipewire /
  fonts-noto-cjk など機能ごとの相方）も一緒に入れる。既に入って
  いるものはそのまま。最小構成にしたい場合は
  `sudo apt install --no-install-recommends ./gauge-os_*.deb`
  （その場合、日本語入力・X11・ロック・画面共有などは相方を
  入れるまで動かないが、コンポジタ自体は起動する）
- 依存が解決できない・パッケージが見つからないと言われたら、
  その apt の出力全文を記録する（依存パッケージ名の実在確認を
  兼ねる。Ubuntu 26.04.1 ゲストでの初回確認項目）

greetd（§18）で使っている場合の移行。パッケージは greetd 設定を
書き換えないので、手動で1回だけ切り替える:

```sh
grep -n gauge-comp /etc/greetd/config.toml
# --cmd /usr/local/bin/gauge-comp になっている行を
# --cmd /usr/bin/gauge-comp に書き換える（agreety の場合は
# command 行のパス）。書き換え前に退避しておくと戻しやすい:
sudo cp -a /etc/greetd/config.toml /etc/greetd/config.toml.bak-gauge-deb
sudo nano /etc/greetd/config.toml
```

- `/usr/share/wayland-sessions/gauge.desktop` は .deb のもの
  （Exec=/usr/bin/gauge-comp）に置き換わる
- **移行後は `guest-greetd-setup.sh` を再実行しない**
  （`/usr/local/bin/gauge-comp` 版のセッションファイルと
  `--cmd` に戻ってしまう）
- 旧 `~/gauge-comp` と `/usr/local/bin/gauge-comp` は残しても
  害は無いが、版の取り違えを防ぐなら削除する:
  `rm ~/gauge-comp` / `sudo rm /usr/local/bin/gauge-comp`
- 設定サンプルは `/usr/share/gauge/config.toml.example`、
  portal テンプレートは `/usr/share/gauge/gauge-portals.conf` と
  `/usr/share/gauge/xdg-desktop-portal-wlr.config`
  （配置先は `/usr/share/doc/gauge-os/README.Debian` 参照。
  §17 のセットアップ済みなら配置済みなので上書き不要）

削除:

```sh
sudo apt remove gauge-os
```

`~/.config/gauge/config.toml` などのユーザー設定と、Recommends で
入った相方パッケージは残る（相方も消したい場合は個別に remove）。
greetd の `--cmd` を `/usr/bin/gauge-comp` に切り替え済みの状態で
削除するとログインできなくなるので、先に `--cmd` を戻すか
greetd を止める（§18 の戻し方）こと。

確認:

- [ ] `sudo apt install ./gauge-os_*.deb` がエラーなく終わる
      （依存・Recommends の解決含む）
- [ ] `which gauge-comp` が `/usr/bin/gauge-comp`、
      `dpkg -L gauge-os` にセッションファイルと
      `/usr/share/gauge/config.toml.example` が出る
- [ ] `gauge-comp --check-config` が動く（設定点検の表示）
- [ ] greetd の `--cmd` 切り替え後、再起動→ログイン画面→
      Gauge 起動ができ、新機能（アニメーション等 §22）が
      効いている（＝古い `/usr/local/bin` 版を掴んでいない）
- [ ] 新しい .deb で再度 `sudo apt install ./gauge-os_*.deb`
      すると更新される（`dpkg -l gauge-os` のバージョンが上がる）
- [ ] `sudo apt remove gauge-os` で消え、`~/.config/gauge/` は残る
      （確認したら入れ直してよい）

うまくいかない場合:

- apt が依存エラーを出す: 出力全文と `apt-cache policy <名前>` を
  記録する。無理に `--force` 系は使わない
- ログイン後すぐログイン画面に戻る: greetd の `--cmd` のパスと
  `journalctl -b -u greetd` を記録する（§18 と同じ切り分け。
  `Ctrl+Alt+F2` で別 VT へ逃げられる）
- 新機能が効いていない: `which gauge-comp` と
  `grep gauge-comp /etc/greetd/config.toml` で、古い
  `/usr/local/bin/gauge-comp` を掴んでいないか確認する

## 詰まったときの切り分け

| 症状 | まず疑うところ |
|---|---|
| 3DアクセラレーションをONにするとVMが起動しない／virglエラー | ホストに `libvirglrenderer1` と `qemu-system-gui` が入っているか。ホストGPUドライバ（Mesa）が動いているか |
| ファームウェアでUEFIが選べない | ホストに `ovmf` が入っているか |
| swayが起動しない／seatまわりのエラー | SSH越しに実行していないか。VMコンソールのTTYから実行する |
| swayは出るが `Super+Return` でfootが開かない | footが入っているか（`which foot`）。Superキーがホストに取られていないか |
| `/dev/dri/` に `renderD128` が無い | ビデオモデルがVirtioになっているか、3DアクセラレーションがONか |
| gauge-compのウィンドウが黒い／EGLエラーで落ちる | `LIBGL_ALWAYS_SOFTWARE=1 ~/gauge-comp` で起動するか試す。起動すれば仮想GPU経路の問題、しなければgauge-comp側の問題 |
| TTY直接起動で `failed to create libseat session` | SSH越しに実行していないか。VMコンソールのTTYから実行する。それでも駄目なら `sudo apt install -y seatd` して再試行し、結果を記録する |
| TTY直接起動で `no GPU found` | `ls /dev/dri/` に card0 があるか。あれば `GAUGE_DRM_DEVICE=/dev/dri/card0 ~/gauge-comp` |
| TTY直接起動で黒画面・固まる | `Ctrl+Alt+F2` で別VTへ逃げられるか。逃げられたらログを記録。逃げられない場合はVMを再起動し、その旨を記録する |
| Ctrl+Spaceで日本語入力にならない | §8のパッケージと `~/.config/fcitx5/profile` を確認し、gauge-compを再起動する（fcitx5は同時起動）。起動ログの `input method started` の有無も記録する |
| X11アプリが開かない／DISPLAYが空 | §9の `xwayland` パッケージと起動ログの `XWayland starting` / `Xwayland not found` を確認する。新しい foot（Super+Return）で `echo $DISPLAY` も見る |
| Super+Dでランチャーが開かない | 発車標バー（シェル）が出ているか、設定 `launcher_key`、起動ログの `launcher toggle` / `shell exited` を確認する（§10） |
| footの英字が全角になる | `monospace` の解決先が日本語フォントになっている。`fc-match monospace` で確認し、`guest-font-setup.sh` をゲストで実行する（fontconfigの等幅指定＋foot.iniで主フォントをDejaVu Sans Monoに固定。2026-12-17に実際に発生。`fonts.conf` のXML宣言が壊れていると設定全体が無視される） |
| xtermで日本語が豆腐（□）になる | 入力はできていて表示フォントに日本語グリフが無い状態。`.Xresources` に `faceName` と `faceNameDoublesize: IPAexGothic` の両方を指定する（`guest-font-setup.sh` に含む）。読み込みは gauge-comp 起動時の xrdb 自動実行（§11）で行われるので、`x11-xserver-utils` が入っているかも確認する |
| 通知（車内放送）が出ない | §13。起動ログの `車内放送` / `notifications unavailable` の行と、`echo $DBUS_SESSION_BUS_ADDRESS` を記録する |
| スクリーンショットが撮れない／画像が反転する | §11。ログの `screenshot requested` / `screenshot failed` と、反転した画像自体を記録する。PrintScreen はホストに取られることがあるので Super+Shift+S でも試す |
| ランチャーにxclockが出ない | `x11-apps` には `.desktop` が無い。`~/.local/share/applications/xclock.desktop` を作る（§10、`guest-font-setup.sh` に含む） |
| 画面共有が始まらない／映像が出ない | §17。`guest-portal-setup.sh` の診断ブロック、`journalctl --user -u xdg-desktop-portal -u xdg-desktop-portal-wlr`、起動ログの `linux-dmabuf global` / `portal session environment` の行を記録する |
| 音量・輝度・ネットワーク表示が出ない | §16。取れない項目は隠れる仕様（音声・バックライト無しVMではNETのみ）。`which wpctl pactl brightnessctl` と `/sys/class/net`・`/sys/class/backlight` の中身を記録する |
| Super+Tで連結にならない／スクロールしない | §21。古いバイナリ（greetd経由は `/usr/local/bin/gauge-comp` も更新）、設定 `formation_in_cycle`、起動ログの layout 行を確認する |
| アニメーションが動かない／カクつく | §22。古いバイナリ（greetd経由は `/usr/local/bin/gauge-comp` も更新）、設定 `animations` / `animation_ms` を確認する |
| Super+,で運転台が開かない | §20。発車標バー（シェル）が出ているか、設定 `settings_key`、起動ログの `settings toggle` の行を確認する（外部シェルでは出ない） |
| .deb の apt install が依存エラーで止まる／新機能が効いていない | §23。apt の出力全文を記録し、`which gauge-comp` と `grep gauge-comp /etc/greetd/config.toml` で古い `/usr/local/bin/gauge-comp` を掴んでいないか確認する |
| 再起動後にログイン画面が出ない／ログイン後すぐ戻る | §18。`Ctrl+Alt+F2` で別VTへ逃げて `journalctl -b -u greetd` を記録。戻すなら `sudo systemctl disable greetd` ＋ `sudo systemctl set-default multi-user.target` して再起動（SSHからでも可） |
| ディスクが逼迫する | `sudo apt clean`、`sudo journalctl --vacuum-size=200M`。LVMを付けていないか（`df -h /` の容量が約15GBか） |
| scpがつながらない | ゲストIP（`hostname -I`）とOpenSSHが入っているか。NATでもホストからは届く |

## 結果を送るときにあると助かるもの

- どこまで進んだか（上の何番か）
- エラーが出た場合はその文字そのまま、または画面の写真
- `ls /dev/dri/` と `df -h /` の出力
- gauge-comp実行時にfoot（外側）へ出たログ

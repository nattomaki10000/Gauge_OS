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
| ディスクが逼迫する | `sudo apt clean`、`sudo journalctl --vacuum-size=200M`。LVMを付けていないか（`df -h /` の容量が約15GBか） |
| scpがつながらない | ゲストIP（`hostname -I`）とOpenSSHが入っているか。NATでもホストからは届く |

## 結果を送るときにあると助かるもの

- どこまで進んだか（上の何番か）
- エラーが出た場合はその文字そのまま、または画面の写真
- `ls /dev/dri/` と `df -h /` の出力
- gauge-comp実行時にfoot（外側）へ出たログ

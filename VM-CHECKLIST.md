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
sudo apt install -y --no-install-recommends sway foot libxkbcommon0 libwayland-client0 libwayland-egl1 libegl1 fonts-dejavu-core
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

## 詰まったときの切り分け

| 症状 | まず疑うところ |
|---|---|
| 3DアクセラレーションをONにするとVMが起動しない／virglエラー | ホストに `libvirglrenderer1` と `qemu-system-gui` が入っているか。ホストGPUドライバ（Mesa）が動いているか |
| ファームウェアでUEFIが選べない | ホストに `ovmf` が入っているか |
| swayが起動しない／seatまわりのエラー | SSH越しに実行していないか。VMコンソールのTTYから実行する |
| swayは出るが `Super+Return` でfootが開かない | footが入っているか（`which foot`）。Superキーがホストに取られていないか |
| `/dev/dri/` に `renderD128` が無い | ビデオモデルがVirtioになっているか、3DアクセラレーションがONか |
| gauge-compのウィンドウが黒い／EGLエラーで落ちる | `LIBGL_ALWAYS_SOFTWARE=1 ~/gauge-comp` で起動するか試す。起動すれば仮想GPU経路の問題、しなければgauge-comp側の問題 |
| ディスクが逼迫する | `sudo apt clean`、`sudo journalctl --vacuum-size=200M`。LVMを付けていないか（`df -h /` の容量が約15GBか） |
| scpがつながらない | ゲストIP（`hostname -I`）とOpenSSHが入っているか。NATでもホストからは届く |

## 結果を送るときにあると助かるもの

- どこまで進んだか（上の何番か）
- エラーが出た場合はその文字そのまま、または画面の写真
- `ls /dev/dri/` と `df -h /` の出力
- gauge-comp実行時にfoot（外側）へ出たログ

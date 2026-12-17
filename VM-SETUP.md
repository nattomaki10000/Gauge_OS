# 動作確認VMの作り方（QEMU/KVM 推奨、VirtualBox 代替）

作成: 2026-12-17
方針: 動作確認はVM、完成したら最後に実機へ入れる。

## 結論: Linux上のQEMU/KVMを本命にする

Waylandコンポジタの動作確認では、仮想GPUの質がそのまま確認の質になる。

- QEMU/KVM + virtio-gpu（virgl）: ゲストのOpenGLがホストGPUに渡り、
  DRM/KMS・GBM・EGLという実機に近い経路でコンポジタを試せる。
- Windows上のVirtualBox（VMSVGA）: 3Dアクセラレーション有効化で
  Waylandコンポジタが黒画面・クラッシュする事例が多く、結局
  ソフトウェア描画（llvmpipe）に落とす運用になりがち。動いても
  「VirtualBox固有の問題か、自分のコンポジタの問題か」の切り分けが増える。

なので、Linux機が使えるならQEMU/KVMを本命、VirtualBoxは予備
（ビルド確認と、既存デスクトップ内でのネスト実行程度）とする。

## QEMU/KVM（virt-manager）推奨設定

ホスト側（Linux）:
- qemu-kvm、libvirt、virt-manager、virglrenderer をインストール
- 自分のユーザーを kvm / libvirt グループへ

VM設定（標準）:
- チップセット: Q35、ファームウェア: UEFI（OVMF）
- CPU: host-passthrough、4コア以上
- メモリ: 8GB推奨（最低4GB。Rustビルドをゲスト内でやるなら8GBあると楽）
- ディスク: virtio、40GB以上

VM設定（低スペックホスト向け。西村さんのホストは4コア/メモリ8GB）:
- vCPU: 2（ホスト側に2コア残す。ビルド時だけ3に増やすのも可）
- メモリ: 4GB（ホストに4GB残す。ブラウザ等を閉じれば5GBまで可）
- ディスク: virtio、30GB。ゲストにスワップ4GBを用意する
- 解像度: 1280x720〜1600x900 程度に抑えると描画が軽い
- Rustビルドをゲスト内でやる場合は `CARGO_BUILD_JOBS=1`（最大2）で
  並列度を落とす。メモリ不足で落ちるより遅い方がまし。
- 可能なら、ビルド済みバイナリをこちらで用意してゲストでは実行だけにする。
  Ubuntu 24.04でビルドしたバイナリは、より新しいUbuntu（26.04等）でも
  通常そのまま動く（glibcの前方互換）。逆は不可。
- ネットワーク: virtio（NATで可。SSHで入れるようポートフォワードかブリッジ）
- **ビデオ: Virtio + 「3Dアクセラレーション」ON**（これが最重要）
- **ディスプレイ: Spice + OpenGL ON、Listen type は None**
  （virt-managerで3DをONにすると自動でこの構成になることが多い）
- 入力: USBタブレットがあるとマウス位置がずれにくい

コマンドラインで直接起動する場合の要点:
- `-device virtio-vga-gl`（または `virtio-gpu-gl`）
- `-display sdl,gl=on` などOpenGL対応の表示バックエンド
- `-enable-kvm -cpu host`

ゲスト側の確認:
- `ls /dev/dri/` に card0 / renderD128 があること
- Mesaのvirglドライバが入っていること（Ubuntu標準で入る）
- `glxinfo | grep renderer` 相当で virgl 表示になれば3D経路が生きている
  （mesa-utils が必要。Wayland上では eglinfo でも可）

## ゲストOS

- Ubuntu Server 26.04 LTS 推奨（カーネルとMesaが新しく、virtio-gpu周りが安定）。
  24.04 LTS でも可。スパイクのビルド確認は24.04で実施しているため、
  依存パッケージ名は両バージョンで確認してREADMEに書く。
- インストール時に OpenSSH server を入れておくと、ホストからSSHで
  操作・ログ取得ができて楽。スナップショットは「素のServer」状態で1つ取る。

## VirtualBox（Windows）でやる場合の代替設定

- グラフィックスコントローラー: VMSVGA、ビデオメモリ128MB
- 3Dアクセラレーション: まずONで試し、黒画面・クラッシュならOFFにして
  ソフトウェア描画（`LIBGL_ALWAYS_SOFTWARE=1`）に落とす
- Guest Additions（virtualbox-guest-utils）を入れて解像度追従を有効化
- この環境で出た描画問題は、まずVirtualBox側を疑い、QEMUか実機で再現するか
  確認してからコンポジタを直す

## 実機移行時の注意

- VM（virtio-gpu）で通っても、実機GPU（Intel/AMD/NVIDIA）固有の問題は別。
  特にNVIDIAはドライバと同期まわりで追加確認がいる。
- 「VM確認済み」と「実機未確認」を分けて記録する。

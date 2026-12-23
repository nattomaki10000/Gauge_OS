# Gauge OS

鉄道をコンセプトにした、Ubuntu Server + Wayland のオリジナルデスクトップ環境。
電車・汽車・貨物列車・特急の世界観を、デスクトップのあらゆる場所に被せていく。

- コンポジタ: Rust + [Smithay](https://github.com/Smithay/smithay) で自作（`gauge-comp`）
- シェル: 別プロセス（当面は同一バイナリの `gauge-comp shell`、発車標バー・ランチャー・編成表オーバービュー・車内放送通知）
- ウィンドウ操作: フローティング／タイル／全画面などの混在。機能は原則として設定で選べる形にする
- 動作確認: QEMU/KVM の VM が基本。完成したら実機へ

## ドキュメント

- [DESIGN.md](DESIGN.md) — 設計と技術選定、フェーズ計画
- [CONCEPT.md](CONCEPT.md) — 鉄道コンセプトと命名対応表（番線・車両・発車標…）
- [STATUS.md](STATUS.md) — 進捗（フェーズ・確認済み／未確認）
- [VM-SETUP.md](VM-SETUP.md) — 動作確認VMの作り方（QEMU推奨、VirtualBox代替）
- [compositor/README.md](compositor/README.md) — コンポジタのビルドと試し方

## 状態

Phase 0 スパイク完了（QEMU VMのsway内でネスト実行し、foot表示を実地確認済み）。
Phase 1 として、TTYから直接起動する udev/DRM バックエンド
（DRM/KMS + GBM/EGL + libinput + libseat、単一出力、ソフトウェアカーソル）を
実装し、VMでのTTY直接起動・foot表示・キー入力・カーソル正常を実地確認済み。
続いて番線（ワークスペース）と混在レイアウト
（番線ごとに普通／編成／連結／特急を Super+T で切替）を実装し、VMで実地確認済み。
さらに layer-shell 対応と最小の発車標バー（別プロセスで自動起動、
番線番号・レイアウト記号・時計表示）を実装し、VMで実地確認済み。
続いて日本語入力（text-input-v3 + input-method-v2、fcitx5 自動起動）を
実装し、VMで実地確認済み。さらに XWayland（X11アプリ互換）を実装し、
VMで実地確認済み。これで Phase 1（MVPコンポジタ）は完了。
Phase 2 として、ランチャー（発車。Super+D）、スクリーンショット
（PrintScreen / Super+Shift+S、grim 対応）、オーバービュー
（編成表。Super+O）、通知（車内放送）、ロック（入庫。Super+L）、
自動起動（出庫。XDG autostart）を実装し、いずれも VM で
実地確認済み。さらに発車標バーへの音量・輝度・ネットワーク表示と
メディアキー対応を実装し、NET 表示を VM で実地確認済み
（VOL/BRI・メディアキーは音声・バックライト環境で未確認）。
さらに画面共有（xdg-desktop-portal + xdg-desktop-portal-wlr、
linux-dmabuf 対応、ゲスト用 `guest-portal-setup.sh`）を実装し
push 済み（commit `4ffa0c7`・Build #15 Success）だが、VM では
portal-wlr が起動に失敗しており切り分け中。dmabuf 広告と
portal 再起動まわりの修正をローカルで用意している（未push）。
Phase 3 として、塗装テーマ、運転台（設定画面。Super+,）、
連結レイアウトを実装し VM で実地確認済み。アニメーション
（連結スクロール・転線・レイアウト切替の滑らかな動き、設定
`animations` / `animation_ms` で選択可）はローカル実装済みで
VM 確認待ち。
進捗の詳細は [STATUS.md](STATUS.md)。

ビルドは GitHub Actions でも行い、`gauge-comp` バイナリを
アーティファクトとして配布する。

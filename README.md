# Gauge OS

鉄道をコンセプトにした、Ubuntu Server + Wayland のオリジナルデスクトップ環境。
電車・汽車・貨物列車・特急の世界観を、デスクトップのあらゆる場所に被せていく。

- コンポジタ: Rust + [Smithay](https://github.com/Smithay/smithay) で自作（`gauge-comp`）
- シェル: 別プロセス（`gauge-shell`、未実装）
- ウィンドウ操作: フローティング／タイル／全画面などの混在。機能は原則として設定で選べる形にする
- 動作確認: QEMU/KVM の VM が基本。完成したら実機へ

## ドキュメント

- [DESIGN.md](DESIGN.md) — 設計と技術選定、フェーズ計画
- [CONCEPT.md](CONCEPT.md) — 鉄道コンセプトと命名対応表（番線・車両・発車標…）
- [VM-SETUP.md](VM-SETUP.md) — 動作確認VMの作り方（QEMU推奨、VirtualBox代替）
- [compositor/README.md](compositor/README.md) — コンポジタのビルドと試し方

## 状態

Phase 0 スパイク完了。`gauge-comp` は既存セッションの中でネストして動き、
xdg-shell ウィンドウの表示・移動・リサイズ・フォーカスができる骨格。
実描画の確認と、TTYから直接起動する udev/DRM バックエンドはこれから。

ビルドは GitHub Actions でも行い、`gauge-comp` バイナリを
アーティファクトとして配布する。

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
（番線ごとに普通／編成／特急を Super+T で切替）を実装し、VMで実地確認済み。
さらに layer-shell 対応と最小の発車標バー（別プロセスで自動起動、
番線番号・レイアウト記号・時計表示）を実装し、VMで実地確認済み。
続いて日本語入力（text-input-v3 + input-method-v2、fcitx5 自動起動）を
実装し、VMで実地確認済み。さらに XWayland（X11アプリ互換）を実装し、
VMで実地確認済み。これで Phase 1（MVPコンポジタ）は完了。
Phase 2 の最初としてランチャー（発車。Super+D で発車標風オーバーレイ、
.desktop アプリ一覧から検索・起動）を実装し、VMで実地確認済み。
続いてスクリーンショット（PrintScreen / Super+Shift+S で
`~/Pictures` へPNG保存、wlr-screencopy 対応で grim も可）を
実装した（VM実地確認はこれから）。さらにオーバービュー
（編成表。Super+O で全番線のウィンドウ一覧から選んで転線・
フォーカス）を先行実装した（こちらも VM実地確認はこれから）。
さらに通知（車内放送。`org.freedesktop.Notifications` をシェルで受け、
右上にカード表示）をローカルで先行実装した（未push・VM実地確認は
これから）。続いてロック（入庫。Super+L で swaylock）を実装し、
スクリーンショット上下反転修正とまとめて push 済み（VM再確認は
これから）。さらに自動起動（出庫。XDG autostart）をローカルで
先行実装した（未push・VM実地確認はこれから）。
進捗の詳細は [STATUS.md](STATUS.md)。

ビルドは GitHub Actions でも行い、`gauge-comp` バイナリを
アーティファクトとして配布する。

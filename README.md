# tbx — TeraBox の非公式ネイティブクライアント

広告なし・並列転送・ドライブマウントを備えた TeraBox クライアント。Rust 製で、
CLI と TUI と OS ネイティブのマウントを同じコアから提供する。
TeraBox 公式とは無関係の非公式実装であり、公式アプリの改変・再配布は行わない。

## インストール

Windows は Release の `tbx-<version>-setup.exe` を実行する。管理者権限は不要で
`%LOCALAPPDATA%\silentbox` へ入り、PATH へ追加される。構成画面で「WinFsp も入れる」
を選ぶと、同梱の WinFsp 公式インストーラ（未改変）を起動する。選ばなければ
WebDAV モードで動く。アンインストールすると PATH からも外れる。

Linux / macOS は Release の `tar.gz` を展開し、`PREFIX`（既定 `~/.local`）へ置く。

自分でビルドする場合:

```bash
cargo build --release -p terabox-cli                            # CLI / TUI / WebDAV
cargo build --release -p terabox-cli --features fuse-backend   # Linux / macOS: FUSE 込み
cargo build --release -p terabox-cli --features crypt           # 暗号化マウント込み
```

Windows の WinFsp バックエンドは MSVC ターゲットでしかビルドできない。

```powershell
cargo build --release -p terabox-cli --features winfsp-backend,crypt `
  --target x86_64-pc-windows-msvc
```

`winfsp-x64.dll` は exe の隣、または WinFsp の `InstallDir\bin` から読み込む。

## クイックスタート

```bash
tbx login          # 端末に QR を表示し、スマホの TeraBox アプリで承認する
tbx ls /           # 一覧
tbx get "/a/b.bin" -o ./dl   # ダウンロード（中断しても再実行で再開する）
```

PC 側にブラウザは要らない。QR を読み取れる公式アプリがあればよい。

## コマンド

| コマンド | 用途 |
|---|---|
| `tbx login` | QR ログイン（`--paste --ndus-stdin` は非対話、`--email` はメール + パスワード） |
| `tbx accounts` / `tbx use` | 登録済みアカウントの一覧と既定の切り替え |
| `tbx ls` | 一覧（`--long` でサイズと更新時刻、`--num` で件数） |
| `tbx quota` / `tbx whoami` | 容量・無料枠の内訳と期限、書き込み可否 |
| `tbx get` | 単一ファイル・フォルダ・ルートの取得（`-o` 保存先、`--jobs` 同時数） |
| `tbx put` | 分割アップロード（`--remote` 保存先、`--name` 名前の上書き） |
| `tbx mkdir` / `tbx rm` / `tbx mv` / `tbx cp` | フォルダ作成、ゴミ箱へ移動、移動、複製 |
| `tbx trash` | ゴミ箱の一覧・復元・完全削除・空化 |
| `tbx share` | 共有リンクの一覧表示と自分の領域への保存 |
| `tbx play` | dlink を外部プレーヤへ渡す |
| `tbx mount` | ドライブとしてマウント（`--mode winfsp` / `fuse` / `webdav`） |
| `tbx crypt` | 暗号化の有効化・状態確認・無効化（`--features crypt` のビルド） |
| `tbx autostart` | PC 起動時の自動マウント（`enable` / `disable` / `status`） |
| `tbx transfers` | 未完了の転送（`--forget` / `--clear` で記録を捨てる） |
| `tbx tui` | 対話画面 |
| `tbx doctor` | 環境・TLS/CA・API・プロキシ・マウントの診断 |

すべてのコマンドは `--json` で機械可読な出力になる。成功時も標準出力は JSON だけで、
進捗や人間向けの文言は標準エラーへ回す。失敗時は標準出力に `{"error": "..."}` を
出し、終了コードは非 0 のまま。

`tbx mount T:` のように `--mode` を省くと、その OS で使える方式を選ぶ（Windows は
WinFsp、Linux / macOS は FUSE、無ければ WebDAV）。WebDAV は `127.0.0.1` のみで
待ち受ける。書き込みは開いたハンドルごとに溜めて閉じるときに 1 回送り、失敗は
閉じる操作から返す。

`tbx mount --crypt` は保存先に暗号文だけを置き、手元では平文として扱える。rclone
crypt 互換で、同じパスワードと salt があれば rclone でも復号できる。パスワードを
失うと復号できない。

## 設定・認証

状態は OS のユーザー領域に置かれる。Windows は `%APPDATA%\tbx`、Linux は
`${XDG_CONFIG_HOME:-~/.config}/tbx`。`--home <dir>` または環境変数 `TBX_HOME` で
別の場所を指定できる（テスト用の隔離に向く）。

- セッションは既定で OS の資格情報ストア（`account:<名前>`）に置く。使えない環境
  （ヘッドレス Linux / musl ビルド）では `secrets/<名前>.json` に 0600 で保存し、
  保存先と理由を表示する。`--store file` で明示、`--store keyring` で強制できる。
- アカウント名は英数字・`_`・`-` の 32 文字まで。解決順は `--account` >
  環境変数 `TBX_ACCOUNT` > 索引の既定 > `default`。
- 台帳は `state-<名前>.db` に分かれる。アカウントを跨いで再開状態が混ざらない。
- ターミナルが無い環境向けに、`TBX_NDUS` / `TBX_JS_TOKEN` と `--ndus-file` で
  非対話にセッションを取り込める。値はログにもエラーにも出さない。
- カスタム CA は `SSL_CERT_FILE`（または `SSL_CERT_DIR`）で指定する。

既定の保存先は `~/Downloads/TeraBox`。設定ファイル `config.toml` で接続数・
分割サイズ・保存先・マウントの調整値を変えられる。

## 注意

- TeraBox は End-to-End 暗号化ではない。運営側が内容へアクセスできる設計で、
  機密文書の保管先には向かない。この性質はクライアントでは変えられない。
- API は非公開で予告なく変わる。取得できない値（単一ファイル上限・同時接続数・
  VIP 状態）は推測で埋めず「未取得」と表示する。
- サーバが追加の本人確認を要求すると、アップロード・削除・改名が拒否される。
  `tbx login` で入り直すと解除できる。一覧・ダウンロード・フォルダ作成は通る。

## 第三者ソフトウェア

Windows の配置には WinFsp の公式インストーラを同梱している。

- WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos
- https://github.com/winfsp/winfsp

同梱物とライセンス条件は `docs/THIRD-PARTY-NOTICES.md` にある。

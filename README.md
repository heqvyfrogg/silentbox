# tbx

TeraBox をターミナルから操作する非公式クライアント。単一バイナリで CLI・TUI・
OS ネイティブのマウントを提供する。公式アプリの改変・再配布は行わない。

## インストール

Releases から対象 OS のアーカイブを取得するか、ソースからビルドする。

```sh
cargo build --release -p terabox-cli
cargo build --release -p terabox-cli --features fuse-backend,crypt   # Linux / macOS
cargo build --release -p terabox-cli --features winfsp-backend,crypt # Windows は MSVC ターゲット
```

Windows のドライブ割り当てには WinFsp が要る。`winfsp-x64.dll` は exe の隣、または
WinFsp の `InstallDir\bin` から読み込む。同梱物と WinFsp の著作権表示は
`docs/THIRD-PARTY-NOTICES.md` にある。

## クイックスタート

```sh
tbx login            # 端末に QR を表示し、スマホの TeraBox アプリで承認する
tbx ls /
tbx get /a/b.bin -o ./dl
```

PC 側にブラウザは要らない。QR を読み取れる公式アプリがあればよい。

## コマンド

```sh
tbx login [--paste --ndus-stdin|--ndus-file <path>|--email <addr> --password-stdin]
tbx accounts | tbx use <name> | tbx logout
tbx ls <path> [--long] [--num <n>] [--order name|time|size] [--desc]
tbx quota | tbx whoami
tbx get <path> [-o <dir>] [--name <file>] [--jobs <n>] [--conn <1-32>] [--restart]
tbx put <local> [--remote <dir>] [--name <file>]
tbx mkdir <path> | tbx rm <path>... | tbx mv <from> <to> | tbx cp <from> <to>
tbx trash list|restore|delete|clear [<id>...] [--yes]
tbx share <url> [--save] [--dest <dir>]
tbx play <path>
tbx mount <target> [--mode auto|winfsp|fuse|webdav] [--port <n>] [--crypt]
tbx crypt status|setup|disable
tbx autostart enable|disable|status
tbx transfers [--forget <id>...]
tbx transfers --clear --yes
tbx tui | tbx doctor
```

| 終了コード | 意味 |
| --- | --- |
| 0 | 成功 |
| 1 | 実行失敗・サーバ拒否・未ログイン |
| 2 | 引数不正 |

すべてのコマンドは `--json` で機械可読な出力になる。成功時も標準出力は JSON だけで、
進捗と人間向けの文言は標準エラーへ回す。

`tbx get /` はルート直下をまとめて取得する。`tbx put` が送れるのはファイルだけ。
`tbx rm` はゴミ箱へ移し、`tbx trash clear` は `--yes` が無いと実行しない。
`tbx mv` / `tbx cp` はフォルダを自分自身の中へ入れられない。

サーバが追加の本人確認を要求すると、アップロード・削除・改名が拒否される。
`tbx login` で入り直すと解除できる。一覧・ダウンロード・フォルダ作成は通る。

## 設定・認証

| 項目 | Windows | Linux / macOS |
| --- | --- | --- |
| 設定・状態 | `%APPDATA%\tbx` | `${XDG_CONFIG_HOME:-~/.config}/tbx` |
| セッション | OS の資格情報ストア（`account:<名前>`） | 同左（使えなければ `secrets/<名前>.json`） |
| 転送台帳 | `state-<名前>.db` | 同左 |

`--home <dir>` で作業ディレクトリを丸ごと差し替えられる。アカウント名は英数字・`_`・`-`
の 32 文字まで。解決順は `--account` > `TBX_ACCOUNT` > 索引の既定 > `default`。

| 環境変数 | 対応フラグ | 用途 |
| --- | --- | --- |
| `TBX_HOME` | `--home` | 設定・状態・台帳の置き場所を差し替える |
| `TBX_ACCOUNT` | `--account` | 使うアカウントの既定を決める |
| `TBX_STORE` | `--store` | `auto` / `keyring` / `file` の保存先を選ぶ |
| `TBX_NDUS` | `--ndus-stdin` / `--ndus-file` | 非対話ログイン用のセッション値を渡す |
| `TBX_JS_TOKEN` | `--ndus-stdin` / `--ndus-file` | 同上（`jsToken` を明示する場合） |
| `SSL_CERT_FILE` / `SSL_CERT_DIR` | なし | カスタム CA を指定する |
| `TBX_LAUNCHER_LOG` | なし | 自動起動ランチャーの記録先を変える |
| `TBX_TRACE_IO` / `TBX_WINFSP_TRACE` | なし | マウントの入出力・DLL 解決の診断ログを出す |

資格情報ストアが使えない環境（ヘッドレス Linux / musl ビルド）では `secrets/<名前>.json`
へ 0600 で保存し、保存先と理由を表示する。`--store file` で明示、`--store keyring` で強制できる。

`tbx mount --crypt` は保存先に暗号文だけを置き、手元では平文として扱える。rclone crypt
互換で、同じパスワードと salt があれば rclone でも復号できる。パスワードを失うと復号できない。

TeraBox は End-to-End 暗号化ではない。運営側が内容へアクセスできる設計で、機密文書の
保管先には向かない。この性質はクライアントでは変えられない。

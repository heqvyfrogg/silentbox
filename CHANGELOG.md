# 変更履歴

## 0.3.2 — 2026-11-30

### 変更点

- 自動マウントのランチャーが、起動直後の失敗を記録するときの文言を直した。再起動後に二重起動した場合、WinFsp は `0xD0000035`（オブジェクト名は既に存在します）を返す。これは「既にマウント済み」で正常な状態だが、ランチャーは単に「失敗」と記録していた。ログに `既にマウント済みなら正常です` と切り分けの一文を添えた。

### 新機能

- なし。

### 注意点

- 行動は変わりません。記録の文言だけの修正です。0.3.1 を入れた環境で、再起動時に `launcher.log` へ `オブジェクト名は既に存在します` が出ていても、マウントが既に生きていれば正常です。

## 0.3.1 — 2026-11-30

### 変更点

- Windows の再起動後、自動マウントのたびにターミナルのウィンドウが開き、それを閉じるとマウントも外れる不具合を修正した。`tbx.exe` は PE サブシステムが Console のアプリなので、`Run` キーから直接起動すると OS が `conhost.exe` を起こしてウィンドウを作る。ウィンドウを閉じる操作が `tbx` のプロセス終了につながっていた。
- コンソールを持たないランチャー `tbxlaunch.exe` を追加した。PE サブシステムを GUI にし、`tbx` を `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP` 付きで起動して自身は数秒で終わる。`Run` キーとインストーラの自動起動セクションは、このランチャーを登録するようになった。
- `tbx autostart enable` は、`tbx.exe` の隣に `tbxlaunch.exe` があればランチャーを登録する。無い環境では従来どおり `tbx.exe` を登録する（登録内容は `tbx autostart status` で確認できる）。
- インストーラの同梱物とアンインストーラの削除対象に `tbxlaunch.exe` を加えた。CI とリリースのワークフローでランチャーをビルドし、配布物とインストーラに含まれていることを検査する。

### 新機能

- 自動マウントの起動に失敗したときの記録。ランチャーが起動直後（5 秒以内）に `tbx` の非 0 終了を検出すると、`%LOCALAPPDATA%\silentbox\launcher.log` に終了コードと確認方法を残す。GUI サブシステムで標準エラーが出ないための代替。

### 注意点

- 既に自動マウントを登録済みの環境では、`tbx autostart enable` を一度実行し直してください。登録内容が `tbx.exe` のままだと、これまでどおりコンソールウィンドウが出ます。インストーラから入れた場合は、構成画面で自動起動を選び直すか、`tbx autostart enable` を実行します。
- ランチャーは `tbx.exe` と同じフォルダに置く必要があります（`PATH` からの探索も行いますが、同梱配置が通常です）。
- 「ターミナルを閉じるとマウントが外れる」現象そのものは、この環境では再現できませんでした。再現できたのは「コンソールウィンドウが作られること」と、ランチャー経由ではそれが 0 枚になることです。原因の切り分けは実測できていませんが、閉じる対象のウィンドウ自体が無くなるため、経路は塞がっています。

## 0.3.0 — 2026-11-30

### 変更点

- ログインから外部ブラウザと CDP への依存を撤去した。`tbx login` の既定は端末に QR コードを表示する方式になり、スマホの TeraBox 公式アプリで読み取って承認すると `ndus` を受け取る。`crates/terabox-cli/src/cdp.rs`（437 行）を削除し、ブラウザ探索・自動起動・CDP 診断をすべて外した。
- `tbx login` の引数から `--cdp-url`（環境変数 `TBX_CDP_URL`）、`--port`、`--profile` を撤去した。`--cdp-url` を渡すと clap が未知の引数として拒否する。
- `tbx doctor` のブラウザ検出と CDP 疎通の診断を、QR ログイン API の疎通確認へ置き換えた。`GET https://www.terabox.com/login` から `browserid` Cookie と `pcftoken` を取得できるかだけを見る。QR の発行はしない（診断に副作用を増やさない）。
- 依存から `open`、`tokio-tungstenite`、`futures-util`、`regex` を外した（`regex` は `tracing-subscriber` 経由で推移的に残る）。CDP 専用だった `examples/grab_session.rs` も削除した。
- ログインページのトークン抽出を `crates/terabox-core/src/qrlogin.rs` へ集約し、CLI 側はその API を呼ぶだけにした。`ndus` は `Debug` で値を伏せ、ログ・エラー・標準出力に出さない方針を維持している。

### 新機能

- 純 HTTP の QR ログインを追加した。`/passport/qrcode/get` で QR（PNG の data URI）・`uuid`・`seq` を取得し、`/passport/qrcode/login` をポーリングして承認を待つ。サーバは 1 回のポーリングを約 25 秒保持し、未スキャン時は `code 39` を返す。
- QR 画像を端末へ直接描画する処理を追加した。PNG を `png` クレートでデコードし、暗点の外接矩形と左上の位置検出パターン幅（7 モジュール）から格子を導出して、Unicode 半ブロック `▀` と ANSI 色で描く。前景と背景を明示するため、暗色の端末でも反転しない。GUI も画像ビューアも要らない。
- ヘッドレス環境向けの非対話経路は維持した。`--paste`、`--ndus-stdin`、`--ndus-file`、`TBX_NDUS`（任意で `TBX_JS_TOKEN`）で `ndus` を直接渡せる。QR を端末に出せない CI ではこちらを使う。

### 注意点

- QR の発行とポーリングは実測済みだが、スマホの公式アプリで実際に承認して `ndus` を受け取る往復は未検証です。承認完了までの経路は Web フロントエンドの実装と応答の形に基づいており、実機の操作を通した確認が残っています。
- `/passport/qrcode/get` に必要なのは `browserid` と `pcftoken` だけでした（Cookie 不要、`jsToken` と `dp-logid` も不要）。ただしこれは 2026-11-30 時点の実測であり、非公開 API のため予告なく変わります。`tbx doctor` が入口の取得可否を検知しますが、先方の仕様変更そのものは防げません。
- ポーリングの打ち切りは 12 回（約 5 分）です。承認されないまま放置すると、この上限で明示的に失敗します。`seq` の連番検証の有無、25 秒より長い保持の有無は未確定です。
- この版から `--cdp-url` と `TBX_CDP_URL` は使えません。既存の自動化で CDP 経由の取り込みを使っていた場合は、`--paste --ndus-stdin` などの非対話経路へ移してください。

## 0.2.7 — 2026-11-20

### 変更点

- TLS 中継環境やカスタム CA を持つ環境で `UnknownIssuer` になる不具合を修正した（Issue #3）。`reqwest` の TLS 設定を `rustls-tls`（埋め込み CA のみ）から `rustls-tls-native-roots` と `rustls-tls-webpki-roots` の併用に改め、OS のネイティブ CA ストアと埋め込み CA の両方を信頼するようにした。
- 全 OS で `SSL_CERT_FILE` を一貫して効かせるため、共通の HTTP クライアント構築（`terabox_core::http::client_builder`）で PEM バンドルを明示的に追加し、API・転送・ログインのクライアント生成をここへ統一した。カスタム CA 付きローカル HTTPS サーバーで、未指定時に `UnknownIssuer` で失敗し、`SSL_CERT_FILE` 指定後に HTTP 200 が返ることを Windows・Linux gnu・Alpine musl の実プロセスで確認した。
- GUI が無い Linux 環境（`DISPLAY` と `WAYLAND_DISPLAY` が両方未設定）では、`tbx login` がブラウザを起動せず、ヘッドレス向けの代替手段を即時に案内して終了するようにした（Issue #4）。
- TTY が無い環境で `tbx login --paste` を実行したときは、対話プロンプトで待機せず、非対話オプションを案内して終了するようにした。
- ローカル（`127.0.0.1`、`localhost`、`::1`）の CDP 通信は `.no_proxy()` でプロキシ環境変数をバイパスするようにした。
- 秘密ファイル保存（file ストア）は Unix でディレクトリ `0700`・一時ファイル `0600` を作成してから `rename` で原子置換するようにした。

### 新機能

- 起動済み Chromium からセッションを取り込む `tbx login --cdp-url <URL>`（環境変数 `TBX_CDP_URL`）を追加した。`http://` 指定時は `/json/list` を優先し、ページターゲットが無い場合は `/json/version` と `Storage.getCookies` へフォールバックする。接続先のブラウザは閉じない。
- シェル履歴やコマンド引数に `ndus` を残さず取り込む非対話経路として `tbx login --paste --ndus-stdin`、`--ndus-file <path>`、環境変数 `TBX_NDUS`（任意で `TBX_JS_TOKEN`）を追加した。素の値に加え `ndus=...` や `Cookie:` 形式も受け付け、エラーやログに生値を出さない。
- `--store`（環境変数 `TBX_STORE`）に `auto` を既定として追加した。musl ビルドや D-Bus 不在のヘッドレス Linux では `secrets/<name>.json`（`0600`）へ自動フォールバックし、理由と保存先パスを標準エラーに表示する。`--store keyring` 明示時はフォールバックせず失敗する。
- `tbx doctor` に表示環境、秘密ストア（D-Bus と自動フォールバック状態）、TLS / CA（`SSL_CERT_FILE` の証明書件数と実 HTTPS 疎通）、プロキシ環境変数（認証情報を `***@` にマスク）、CDP 疎通（`--cdp-url` 指定可）の診断を追加した。
- ヘッドレス Linux サーバー / VM 向けの運用ガイド `docs/headless.md` を追加した。

### 注意点

- 自動フォールバックで保存される `secrets/<name>.json` は `0600` 権限の平文 JSON であり、同一ユーザーや root からは読める。OS 資格情報ストアのみを強制したい場合は `--store keyring` または `TBX_STORE=keyring` を指定する。
- `--cdp-url` はローカルの `http://` と `ws://` のみ対応する（`https://` と `wss://` は未対応）。
- 特定の VM 出口環境で `HTTPS_PROXY` 設定時にタイムアウトする追加観測（Issue #3）については、ループバック CDP のプロキシバイパスと `tbx doctor` のプロキシ診断までを組み込んだ。実 VM 出口固有のプロキシ挙動は環境依存のため、同環境での再現確認が残る。

## 0.2.6 — 2026-11-17

### 変更点

- Windows の WebDAV マウントで、`net use` がシステムエラー 67 で失敗する不具合を修正した（Issue #2）。受付ループを `net use` の **後** に起動していたため、割り当ての間に Windows が送る OPTIONS と PROPFIND に誰も応答できなかった。起動直後の OPTIONS がタイムアウトしたことを実測した（http_code=000）。受付ループを先に回し、`net use` をブロッキングタスクへ移したところ、`T:` が付くようになった。
- PROPFIND が自身の行をフォルダとして返す不具合を修正した。`metadata` の結果を捨てて `None` を積んでいたため、サイズ 0 のコレクションとして応答していた。Windows はこれを「同じ名前のフォルダが既にある」と解釈し、エクスプローラーで「指定されたファイル名と同じ名前のファイルが既に存在します」と表示した。修正後はファイルを `resourcetype` 空、`getcontentlength` 付きで返すことを実測した。
- PROPPATCH、LOCK、UNLOCK が 405 だったのを実装した。`DAV: 1, 2` を名乗っている以上、Windows はコピーの前後に LOCK、PROPPATCH、UNLOCK を送る。405 のままだとコピーが止まる。LOCK は `Lock-Token` 付きの 200、PROPPATCH は 207、UNLOCK は 204 を返すことを実測した。
- 親フォルダが無いとき（errno -9）に PROPFIND が 502 を返していたのを 404 に変えた。502 だと Windows はサーバの異常とみなして操作を中断する。
- 名前変更と移動を、`読み出し→再アップロード→削除` から API 呼び出しへ切り替えた。Issue #2 の実測どおり、`filelist=[{"path":"/a/old","newname":"new"}]` に `async=2` と `onnest=fail` を付ける形が正しい。以前の `filelist=["/a/old"]` とトップレベルの `newname` では `errno 2`（param err）になり、仕様を特定できずに代替実装で回避していた。これでフォルダの名前変更も通る。移動は `opera=move` に `dest` を付ける。
- `--verbose` のログフィルタに `terabox_mount=debug` を足した。WebDAV がメソッド、パス、Depth、Destination、ステータスを 1 行で出す。

### 新機能

- なし。

### 注意点

- サーバの `need verify` は操作ごとに範囲が違う。フォルダ作成は通るのに、名前変更と削除は errno 450016 で拒否されたことを実測した。同じアカウントでも、時間帯や直前の操作で状態が変わる。
- 名前変更、移動、フォルダ作成、書き込みは、サーバの `need verify` が有効な間は通らない。書き込みは errno 4000023、削除と改名は errno 450016 が返る。これはアカウント側の制限で、`tbx login` で再ログインすると解除できる（実測）。今回の環境では再ログインもブラウザ経由で失敗したため、名前変更と移動の実サーバでの成否は未検証のまま残る。コードの形は純関数の試験で固定してある。
- LOCK は実際の排他をしない（ローカル 1 人利用の前提）。

## 0.2.5 — 2026-11-09

### 変更点

- Windows のマウントで、ディレクトリの 2 件目以降が一覧に出ない不具合を
  修正した。WinFsp は列挙の再開位置（マーカー）をバッファの都合で切り詰めて
  返す（実測: `a.png` のマーカーが `a.pn`）。完全一致と 8.3 短縮名だけで
  比べていたため一致せず、続きが丸ごと欠落していた。名前の接頭辞でも
  一致とみなすようにした。接頭辞は 3 文字以上に限る（`a` が `abc.txt` に
  一致して 1 件飛ばすのを防ぐため）。
  実測: 2 件入れて 1 件しか見えなかったものが、2 件とも見えるようになった。
  4 件でも欠けないことを確認した。
- マウント経由の削除が効かない不具合を修正した。`del` は `set_delete` を
  呼ばず、`cleanup` に削除フラグ（flags=33 = 0x20 | FspCleanupDelete(0x01)）を
  立てて来る（実測）。`cleanup` は「削除は `set_delete` で受ける」として
  即 return していたため、削除要求が黙って捨てられ「Incorrect function」に
  なり、ファイルが消えなかった。修正後、T: からの削除でサーバ上からも
  消えること、改名も通ることを実測した。- 暗号化で運用しているのに既存ファイルが平文のままだと、そのファイルは
  T: の一覧から落ちる（復号できない名前は出さない設計。README に既に記載が
  あった）。空に見えるときの切り分け手順を README に足した。

### 新機能

- なし。

### 注意点

- T: が空に見える場合、原因は 2 つある。どちらも実測で確認した。
  - サーバが書き込みを拒否している（`need verify`、errno 4000023。
    削除は 450016）。再ログインで解除できる（実測）。解除しない限り
    写真を入れても何も保存されない。書き込みは失敗するので、
    マウント側はその都度エラーを出していた。
  - 既存ファイルが平文のままで、暗号化ビューの一覧から除外されている。
    `tbx crypt-migrate / --apply --delete-source` で暗号化形式へ移す。
## 0.2.4 — 2026-11-08

### 変更点

- 暗号化マウントの書き込みが極端に遅い不具合を修正した。原因は、書き込みの
  たびにファイル全体をアップロードし直していたこと。TeraBox の API は
  オブジェクト全体の置き換えしか提供しないため、1 MiB ずつ書くと
  1 MiB、2 MiB、3 MiB……と全体を送り続けていた。
  20 MiB の書き込みが 50.6 秒（0.40 MiB/s）から 2.2〜2.7 秒
  （7.5〜9.0 MiB/s）へ、約 20 倍になった。
- 送信は `flush` と `cleanup` の 1 回だけにした。`flush` は失敗を返せる
  唯一の確定点なので、そこで送れば正しさも保てる。
- 巨大ファイルでメモリを圧迫しないよう、途中送信の上限を設けた。ただし
  固定値にすると、上限を超えてからは毎回全量再送になり二乗で遅くなる
  （実測: 100 MiB の書き込みが 0.28 MiB/s）。上限は送るたびに倍へ進める。
  これで 100 MiB が 359.4 秒から 11.0 秒（9.07 MiB/s）になった。
- dlink を 15 分キャッシュするようにした。読み出しのたびに
  `/rest/2.0/pcs/file` を叩かなくなり、HTTP の往復が 1 回減る。
  403 が返ったら捨てて 1 回だけ取り直す。
- 読み出し用の HTTP クライアントを 1 個だけ作って使い回す。以前は
  範囲取得のたびに作っていた。
- 暗号ヘッダ（32 バイト）を 10 分キャッシュする。書き込み・削除・改名で捨てる。
- 送信要否の判定を長さだけで行い、全量のコピーは送るときだけにした。
- 設定から `part_size_mib` と `mount_threads` を読むようにした。
  マウントは今まで設定を読んでいなかった。
- 部分的な設定ファイルが読めない不具合を修正した。`mount_threads` だけを
  書いた設定ファイルが `missing field 'user_agent'` で読めず、マウントも
  `crypt status` も動かなかった（実測）。`#[serde(default)]` を付けた。

### 新機能

- `tbx autostart enable --crypt` を追加した。暗号化して運用している環境では、
  指定が無くても暗号化付きで登録する（平文で生えると意図と違うため）。

### 注意点

- 読み出しは 1.71 MiB/s で、暗号化を切っても 1.70 MiB/s だった。律速は
  サーバ側の 1 本あたりの帯域で、暗号化の実装ではない。`mount_threads` を
  8 から 16 に上げても 100 MiB の読み出しは 57.8 秒で変わらなかった。
  並列度では伸びないので、既定は 8 のままにしている。
- 書き込みは途中で送らずにメモリへ溜める。巨大なファイルを 1 回で書くと、
  その分のメモリを使う（既定では上限の 8 倍で 1 回だけ途中送信する）。
- 送信は `flush` / `cleanup` で起きる。アプリが `flush` を呼ばずに
  プロセスが強制終了した場合、未送信分は失われる（以前から同じ）。
## 0.2.3 — 2026-11-08

### 変更点

- Windows インストーラが PATH を壊す不具合を修正した（Issue #1）。
  原因は 2 つあり、どちらも実測で確認した。
  - `setx` は保存値を 1024 文字で打ち切る。終了コードは 0、警告は stderr のみ。
    実測: 1100 文字を書くと 1024 文字で保存された。2593 文字の PATH を渡すと
    69 エントリが 32 エントリへ減り、末尾が `C:\` で切れた。
  - Issue の修正案にある `ReadRegStr` も使えない。NSIS の ReadRegStr は
    1023 文字までしか読めず、1024 文字以上は例外も警告もなく空文字列になる
    （実測: 1023 -> len=1023、1024 と 1100 -> len=0。`/DNSIS_MAX_STRLEN=8192`
    でも変わらない）。長い PATH の環境では既存値を空と誤認し、PATH 全体を
    `$INSTDIR` だけで上書きしてしまう（実測で 2593 文字 -> 37 文字に壊した）。
- 修正として、PATH の加減算を `install/update-path.ps1` へ委譲する。
  .NET のレジストリ API を直接使い、長さ制限なしで、値の種類
  （REG_SZ / REG_EXPAND_SZ）も保つ。
- アンインストーラでも同じ補助スクリプトを使い、PATH から `$INSTDIR` を外す
  （以前は外していなかった）。
- `installer.nsi` と `update-path.ps1` は UTF-8 BOM 付きで保存する。
  Windows PowerShell 5.1 は BOM の無い `.ps1` を ANSI として読み、日本語の
  コメントで構文が壊れる（実測）。

### 新機能

- CI に Issue #1 の回帰テストを追加した。1024 文字を超える PATH を用意し、
  実プロセスでインストール → 二重インストール → アンインストールを実行して、
  既存エントリが 1 つも失われないこと、重複追記しないこと、PATH が元の値へ
  完全一致で戻ることを確かめる。最後に必ず元の PATH へ復帰する。

### 注意点

- すでに setx で失われた PATH は、この修正では戻らない。手作業で復旧する。
- インストーラは PATH 更新の成否を終了コードで判定し、失敗時はダイアログで
  手動追加の方法を示す（黙って成功を装わない）。
- WinFsp の MSI は、公式リリースから都度取得する方式をやめてリポジトリに
  同梱した。GitHub が 504/503 を返すとビルドとリリースが通らなくなるため
  （実測: 2 回連続で失敗）。未改変のまま置き、CI が SHA-256 を照合する。
- CI の PATH 回帰テストは、アンインストーラの完了を PATH の変化でポーリング
  する。NSIS のアンインストーラは自己複製して即終了するため、
  `WaitForExit` では後始末の完了を待てない（実測: 0.3 秒で返り、
  その時点ではファイルが残っていた）。- 補助スクリプトは `$PLUGINSDIR` に置いて実行する。`InitPluginsDir` を
  忘れると実行時に「.ps1 が存在しません」で失敗する（実測）。
## 0.2.2 — 2026-11-08

### 変更点

- WinFsp のホストが具象 `TeraBoxFs` ではなく `RemoteFs` のトレイトオブジェクトを
  受けるようにした。暗号化層（`CryptFs`）を挟んだままドライブとして見せられる。
  容量は `RemoteFs` の契約に無いため、平文側からクロージャで渡す。

### 新機能

- 暗号化 + WinFsp のマウントに対応した。`tbx mount T: --crypt` が Windows でも
  WinFsp のドライブとして立ち上がる。以前は「未対応」で明示的に失敗していた。
- 実測: `T:` 越しに書いた 43 バイトのファイルが、サーバ側では暗号文
  （`RCLONE` の識別子で始まる 91 バイト）として置かれ、平文も日本語も含まれない
  ことを確認した。同じマウントから読み出すと元の内容が返る。

### 注意点

- 既存の平文ファイルは暗号化マウントの一覧に出ない（復号できない名前を除外する
  仕様）。平文のまま残したものは、平文のマウント（`--crypt` 無し）で見える。
- マウント経由の削除は TeraBox のゴミ箱へ入る。`tbx trash clear` で空にするまで
  容量は戻らない。
- 書き込み時にサーバが追加の本人確認を要求する場合がある（`errno 4000023`、
  `need verify`）。`tbx login` でブラウザのセッションを取り直すと解消する。

## 0.2.1 — 2026-11-07

### 変更点

- WinFsp の DLL 探査を実挙動に合わせた。`winfsp_init` は exe の隣を先に、
  次にレジストリ `HKLM\SOFTWARE\WOW6432Node\WinFsp` の `InstallDir` を読む。
  以前は `%ProgramFiles(x86)%` の固定パスだけを見ていたため、DLL があっても
  「利用可能」と誤報告し、実際のマウントは失敗していた。
- DLL を絶対パスで先に読み込むようにした（`preload_winfsp_dll`）。
  名前だけの `LoadLibraryW` は PATH に無いと失敗するため。
- 配布ビルドに暗号化を含めた。`--features crypt` を全ターゲットに追加する。
  機能自体は既定オフなので、`tbx crypt setup` を実行するまで挙動は変わらない。

### 新機能

- Windows のインストーラに WinFsp の公式インストーラ（未改変）を同梱した。
  構成画面の「WinFsp も入れる」を選ぶと、署名を確認した上で MSI を起動する。
  署名が無い・壊れている場合は実行せず、公式の配布ページを案内する。
- 任意セクション（WinFsp・自動起動）は既定で未選択にした。`/S` でも
  何も起きない。
- `docs/THIRD-PARTY-NOTICES.md` を追加し、WinFsp の著作権表示・
  リポジトリへのリンク・同梱 MSI のハッシュを記載した。

### 注意点

- WinFsp の MSI を同梱するため、Windows のインストーラが約 2.2 MB 大きくなった。
- 「WinFsp も入れる」を選ぶと、ドライバの導入のために管理者権限の確認が出る。
  キャンセルした場合は WinFsp が入らず、`tbx mount` は WebDAV にフォールバック
  しない（明示的に失敗する）。
- 暗号化と WinFsp の組み合わせは引き続き未対応。`--mode webdav` を使う。
- musl ビルド（資格情報ストアを含まない）では、暗号化のパスワードを
  `secrets/crypt-<key>.json`（0600）へ保存する。以前はこのビルドで暗号化を
  有効にできなかった（`keyring` が無くコンパイルが通らなかった。実測）。
  `tbx crypt disable --purge` でパスワードも削除できる。

## 0.2.0 — 2026-11-07

### 追加: 暗号化マウント（rclone crypt 互換）

「保存先には暗号文だけが残り、手元のマウントでは普通のファイルとして見える」
を実現する。**既定はオフ**で、`tbx crypt setup` を明示したときだけ有効になる。

- 内容は NaCl SecretBox（XSalsa20-Poly1305）で 64 KiB チャンク暗号。
- ファイル名も暗号化する（AES-256 の EME、base32hex）。
- 鍵導出は scrypt(N=16384, r=8, p=1) で 80 バイト。salt は任意。
- **rclone と双方向に互換**（実測）:
  - rclone が作った暗号文を tbx が復号できた。
  - tbx が作った暗号文を rclone が復号できた（`rclone cat m:secret.txt` が
    元の日本語を含む内容を返した）。
  - ファイル名も両者が同じ値になった。
- 平文のまま置かれたファイルや、別の鍵で作られたファイルは**一覧に出さない**
  （出した件数は stderr に 1 行で示す）。
- `tbx crypt status` / `setup` / `disable` を追加。
- `tbx mount <target> --crypt` で暗号化マウント。WebDAV と FUSE で動く。
  WinFsp は具象型を要求するため未対応で、**黙って平文に落とさず明示的に失敗**する。
- `tbx crypt-migrate <path>` で既存の平文を暗号化形式へ移す。既定は下見で、
  `--apply` を付けるまで何もしない。送信後にサーバ上のサイズを確認し、
  一致しなければ元を残す。元の削除は `--delete-source` を明示したときだけ。

### 追加: PC 起動時の自動マウント

- `tbx autostart status` / `enable` / `disable`。**既定は無効**。
- Windows は HKCU の `Run` キー（管理者権限不要）。
- Linux は `systemd --user` のユニット。`daemon-reload` を先に実行する
  （省くと `Unit silentbox.service does not exist` で失敗する。実測）。
- 登録するのはマウントだけ。転送やログインは自動で走らせない。

### 追加: インストーラ

- Windows: NSIS のインストーラ `tbx-<version>-setup.exe`。管理者権限を要求せず
  `$LOCALAPPDATA` に置く。WinFsp の入手先を開く任意セクションと、
  自動マウントの任意セクションがある（どちらも既定でチェックしない）。
  アンインストール時に利用者のデータを勝手に消さない（確認ダイアログで選ぶ）。
- Linux: `tar.gz` に `install.sh` を同梱。`PREFIX`（既定 `~/.local`）へ入れる。

### 追加: 診断

- `tbx doctor` に「暗号化」「自動マウント」の状態を追加。
  どちらも既定が無効であることを明示する。

### 修正

- ゴミ箱の `fidlist` は数値配列で送る（文字列配列では `errno 2`）。
- マウントの容量表示を実値にした（`get_volume_info`）。
- フォルダ一括ダウンロード、TUI の共有画面、複数アカウント、Linux の FUSE は
  0.1.1 で入っている。

## 0.1.1 — 2026-11-07

### 追加

- **複数アカウント**。`--account` / `TBX_ACCOUNT` / 索引の既定 / `default` の順で
  解決する。`tbx accounts` で一覧、`tbx use` で既定を切替、`tbx login --name` で
  追加、`tbx logout [<名前>] [--all]` で削除。秘密は資格情報ストアの
  `account:<名前>` に置き、`--store file` を明示したときだけ
  `secrets/<名前>.json` へ 0600 で書く（緩い権限のファイルは読む前に拒否）。
  台帳は `state-<名前>.db` に分離。旧 `session` 1 件は初回に `default` へ移行。
- **Linux / macOS の FUSE バックエンド**（`--features fuse-backend`）。
  純 Rust の `fuser` を使い、libfuse 無しでビルドできる。`--mode fuse` と
  `--mode auto`（Unix では FUSE 優先）。読み書き・`statfs` は実値。
- **フォルダ一括ダウンロード**。`tbx get /dir`。階層を再現し、`--jobs` で同時数。
  空フォルダも作る。
- **TUI の共有画面**。URL を入力して Enter で解決し、一覧とサイズを表示する。
- **タグ連動リリース**。`v*` タグで Windows（WinFsp）、Linux gnu（FUSE）、
  Linux musl、aarch64 の 4 本をビルドし Release に添付する。タグと
  `Cargo.toml` の版が食い違えば失敗する。CI は 3 OS でビルドと起動確認を行う。

### 変更

- 依存をターゲット別に分けた。資格情報ストアは Windows / macOS / Linux-gnu で
  有効、musl では積まない（`--store file` 前提）。
- `which` が Unix では実行ビットを見る。ブラウザ探索は Chrome 系の
  ディストリ別実行名（`google-chrome` / `chromium` / `brave-browser` など）に対応。
- WebDAV のドライブ接続は Windows のみ実行。Unix では接続コマンドを走らせず、
  URL と使える手段を表示する（`davfs2` は root 権限を要するため）。
- `rust-version` を 1.90 にした（1.82 では `clap_builder` などが
  `edition2024` を要求して解けない）。

### 修正

- **使われていない `share_dlink` を削除**。共有の直接ダウンロードは署名必須の
  `/share/streaming` に依存するため作らない。`/share/create` は
  `www.terabox.com` でも `/api/share/create` でも HTTP 405 だった（実測）。
- **宣言だけの `cfapi-backend` を撤去**。実装が 1 行も無く、依存だけを引いていた。
- FUSE の `AutoUnmount` を外した。既定の ACL（Owner）では
  `auto_unmount requires acl != Owner` でマウントできない（実測）。

### 実測

- Windows: 2 アカウントの切替、台帳の分離、旧セッションの移行、フォルダ一括取得
  （3 件・26.1 KiB・内容一致）、20 MiB の分割アップロード（5 パート・9.2 MiB/s）。
- Linux（Debian 13）: FUSE のマウント・一覧・全量読み出し・書き込み・`statfs`。
- 速度: 20 MiB の分割ダウンロードで 1 接続 1.80、2 接続 1.98、4 接続 2.20、
  8 接続 1.41 MiB/s。4 接続が最良。

## 0.1.0 — 2026-11-06

Windows マウント（WinFsp）の実アカウント検証で見つかった不具合を修正。

### 修正

- **一覧の欠落**: WinFsp のディレクトリ・マーカーは 8.3 短縮名（`tbx-prob`）で
  返る。フルネーム比較では一致せず 2 ページ目以降が落ちていた。
  `crates/terabox-mount/src/winname.rs` を追加し、短縮名でも一致させる。
- **削除直後の残骸**: 一覧キャッシュ（15 秒）を無効化していなかった。
  書き込み・削除・改名・フォルダ作成の後に親キャッシュを捨てる。
- **EOF での読み出し失敗**: WinFsp がサイズちょうどの offset で read を投げ、
  dlink サーバが範囲外の `Range` に HTTP 400 を返していた。
  `read_range` で終端をクランプして空を返す。
- **アップロード 405**: `superfile2` は PCS ノード（`c-jp.terabox.com`）へ送る。
  `method=locateupload` が返す `host` を使う。
- **上書きで別名が増える**: `/api/create` は同名を上書きしない。
  書き込み前に既存を削除してから送る。
- **`WriteAllText` の "Incorrect function"**: `overwrite` の既定実装が
  `STATUS_INVALID_DEVICE_REQUEST` を返すため、自前で実装した。
- **書き込み失敗が成功に見える**: 送信を `cleanup` まで遅らせていたが、
  `cleanup` は失敗を返せない。`write` の時点で送り、失敗を返す。

### 追加

- `errno 4000023` / `450016`（`need verify`）を日本語で表示する。
- `docs/protocol.md` にアップロードの実経路と上書き・削除・改名の実測を追記。
- `docs/limitations.md` にマウント検証の結果と未解決事項を追記。
- 試験 76 件（うち実ネットワーク 3 件は `ignored`）。

### 追加（2026-11-07 追記）

- ゴミ箱の復元が通るようになった。`fidlist` を **数値配列**（`[123]`）で送る。
  文字列配列では `errno 2`（param err）だった。完全削除も同じ形式に直した。
- `errno -8`（復元先に同名あり）を日本語で表示する。
- マウントの容量表示を実値にした。`/api/quota` の `total` / `used` を読み、
  取れなければ 0（不明）を返す。`tbx quota` は枠の内訳（恒久 30GiB +
  期間限定 994GiB）と期限も表示する。
- テスト残骸をゴミ箱から完全削除した（11 件）。

### 未解決

- 一定量の書き込み後、サーバが書き込み系 API に `need verify` を返す。
  読み取りとフォルダ作成は通る。解除条件は未特定。
- `opera=rename` は 6 通りのパラメータ形すべてで `errno 2`。
  クライアントは読み出し→再アップロード→削除で代替する（フォルダ改名は未対応）。

## 0.1.0 — 2026-11-06

初回実装。TeraBox 4.28.2（versionCode 707 / APKM SHA-256
`D81978F3…72EE5B`）を解析して作った非公式クライアント。

### 追加

- `terabox-core`
  - `/main` の HTML から `jsToken` / `bdstoken` / `uk` を取り出すブートストラップ
  - `/api/list`, `/api/filemetas`, `/api/quota`, `/api/user/getinfo`,
    `/api/shorturlinfo`, `/share/list`, `/share/transfer`,
    `/rest/2.0/pcs/file`, `/api/precreate`, `/rest/2.0/pcs/superfile2`,
    `/api/create`, `/api/recycle/*`, `/api/filemanager`
  - `errno` を 1 箇所で日本語化（未知の値は「未分類」として生値を保持）
  - 分割ダウンロード（レジューム・接続開始の分散）
  - 分割アップロード（MD5 計算・重複排除の検出・再試行）
  - SQLite の転送台帳（分割単位の進捗）
  - `RemoteFs` 抽象（WinFsp / WebDAV 共通）
- `terabox-cli`（`tbx`）
  - `login`（Chrome/Edge を専用プロファイルで起動し CDP で Cookie 取得 / `--paste`）
  - `logout` `whoami` `ls` `quota` `get` `put` `share` `play` `trash` `rm`
    `mkdir` `mount` `tui` `doctor` `transfers`
  - 秘密情報は Windows 資格情報マネージャのみ
- `terabox-tui`
  - 一覧 / 転送ログ / 容量 / ヘルプの 2 ペイン画面
  - ダウンロード・外部プレーヤ起動をキーから実行
- `terabox-mount`
  - WebDAV（`127.0.0.1` 限定、PROPFIND/GET/HEAD/PUT/DELETE/MKCOL/MOVE、Range 対応）
  - WinFsp（`winfsp` 0.13、`--features winfsp-backend` + MSVC ターゲット）
- プロジェクト固有スキル `.agents/skills/terabox-native/`
- 解析記録 `docs/protocol.md` と制約 `docs/limitations.md`

### 実測で確定した事項

- `windows-gnu` ターゲットでは `winfsp-sys` がビルドできない（MSVC 必須）
- WinFsp は遅延リンクが必須で、DLL が無いと 1288/1285 で落ちる
- `/main` の jsToken は 192 桁の hex
- 未ログインの `/api/list` は `errno -6`、不正共有リンクは `errno 105`

### 未対応（`docs/limitations.md` に詳細）

- 署名必須 API（`/api/streaming` 系）
- QR ログイン（エンドポイント未特定）
- 認証済み API の実応答による検証（初回ログイン後に確定させる）
- フォルダ一括ダウンロード

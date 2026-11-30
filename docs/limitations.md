# 未確定事項と制約

この文書は「できていないこと」「確かめていないこと」を隠さずに並べる。
実装はここに書かれた範囲でしか実力を保証しない。

## 解析で確定していないこと

| 項目 | 状況 | 影響 |
|---|---|---|
| 署名検証 | **未実施**。REA の JADX プロバイダは APK 署名を検証しない。APKM の `META-INF/APKMIRRO.RSA` は存在するが中身は検証していない | 配布物の真正性は保証できない |
| 認証済み API の応答形状 | 2026-11-30 にメール + パスワードのログインで実測した。`/api/quota`（`tbx whoami`）と `/api/list`（`tbx ls /`）は実応答で通る。`/api/user/getinfo` は未使用のため未実測 | 未実測の項目はフィールド名が推定のまま |
| QR ログイン | 2026-11-30 に実測で確定（`docs/protocol.md` 3.3）。Web 版の `qrcode/get` と `qrcode/login` が純 HTTP で通る。承認往復（スマホ側の操作）は未実施 | 実 QR の承認完了と `ndus` 受領は未検証 |
| `errno 140` | 共有リンクで返るが、意味は「期限切れ」と推定 | 表示文言が推定を含む |
| `errno 105` / `460030` | 共有リンクで実測。`1test` は 460030「dragdrop」、`1zzzzzzzzz` は 105「share link error stat」。どちらもリンク不正として扱う | 入力により値が変わるため、特定値へ依存した分岐はしない |
| 単一ファイル上限 | サーバが明示値を返す場合のみ表示。ユーザー提示の「4GB / 128GB」の食い違いは未検証 | 上限判定はサーバ値があるときだけ働く |
| 同時接続数の制限 | サーバ側の制限値を取得していない | `--conn` を上げすぎると失敗する可能性がある |
| 解像度制限（480p） | サーバ判定。クライアント側で偽装しない | 取得できた dlink をそのままプレーヤへ渡す |
| 重複排除（`return_type == 2`） | 2026-12-01 に実測。MD5 が同一のファイルが領域内に既にあっても、新しいパスへの `precreate` は `return_type=1` を返し、本体の送信を求められた | `return_type=2` の分岐は本アカウントでは到達しない。値が届いたときだけ働く防御として残す |
| `partseq` の起点 | 2026-12-01 に実測で確定。0 始まりで 10 パート（40 MiB）のアップロードが成功し、分割ダウンロードで元と同一バイト列（4 KiB 刻みで不一致 0）が戻った | 問題なし |
| 推奨パートサイズ | 4MiB と仮定 | 大きすぎると失敗、小さすぎると低速 |
| 共有リンク内の直接ダウンロード | `/share/create` は HTTP 405。共有内の dlink は署名必須の `/share/streaming` 経由でしか引けない | 共有は一覧表示と領域への保存まで（直接 DL は作らない） |

## 実装していない機能

- **署名必須 API**（`/api/streaming`, `/share/streaming`）。ネイティブの
  `get_signature_md5` と `libnetapi-security-rand` に依存するため再実装しない。
  共有リンクの**中身を直接ダウンロードする経路はこれに依存するため作らない**。
  実測: `/share/create` は `www.terabox.com` でも `/api/share/create` でも
  HTTP 405 だった。共有内の dlink を引く手段が署名必須の `/share/streaming`
  だけなので、共有は「一覧表示」と「自分の領域へ保存」までとする。
- **QR 承認の実往復**。QR の発行と 25 秒ホールドのポーリングは実測済みだが、
  スマホでの読み取り・承認を通した `ndus` 受領は未実施（この環境に公式アプリの
  操作手段が無い）。
- **メール + パスワードの直接ログイン（実アカウントで完走）**。要求の組み立てと
  スライダー Captcha の突破は実装済みで、実アカウントで `tbx whoami` / `tbx ls /`
  まで通ることを 2026-11-30 に実測した。ただし次の 2 点は制約として残る。
  1) Captcha のチケットは約 8 割で受理される（外れたら新しいセッションで取り直す）。
     実測（18 回）: 15 回受理。以前は 10 回で 5 回だった。`checkslide` が返す
     `Set-Cookie: captcha_ticket` をログインへ持ち回ることで改善した。
  2) 短時間の連投で `errno 102`（`hit extra`）が返ることがある。ただし再現条件は
     特定できていない（間隔 0/200/1000 ms の各 10〜15 回、同時 5 本の DL、
     連続 3 ファイルのアップロードのいずれでも発生しなかった）。
- **フォルダ改名**。`opera=rename` の正しい形（`filelist` の要素をオブジェクトにし、
  名前をその中へ入れる）は実装済みで、2026-11-30 に `tbx mv` でフォルダの
  改名とフォルダ間の移動が実サーバで通ることを実測した（`need verify` が
  解除されたセッションで確認）。以前の 6 通りの形は `errno 2` だった。
- **部分書き込み・サイズ変更**（マウント経由）。TeraBox の API はオブジェクト
  全体の置き換えしか提供しないため、開いたハンドル全体を送り直す。
- **オフラインキャッシュ**。マウントは毎回サーバへ取りに行く（一覧は 15 秒キャッシュ）。

## ビルドと実行の制約

| 事象 | 実測結果 | 対処 |
|---|---|---|
| `x86_64-pc-windows-gnu` で WinFsp | `winfsp-sys` が `unsupported triple` で停止 | MSVC ターゲットでビルドする |
| WinFsp の DLL が見つからない | 起動時に 1285（0x505） | `winfsp-x64.dll` を exe の隣に置くか、WinFsp の `bin` を PATH へ |
| WinFsp の `system` 機能 | `winfsp/winfsp.h` が見つからず失敗 | 既定（同梱インポートライブラリ）を使う |
| `which` クレート | `winsafe` 経由で `ktmw32` を要求し GNU リンクが失敗 | 自前の `which` 実装に置換済み |
| 未昇格での WinFsp マウント | 未検証（この環境は非管理者） | 失敗する場合は管理者で実行する |

## セキュリティとプライバシーの前提

- `ndus` / `jsToken` / `bdstoken` は Windows 資格情報マネージャだけに保存する。
  設定ファイル・ログ・台帳 DB には書かない。`Session` の `Debug` は値を伏せる。
- WebDAV バックエンドは `127.0.0.1` のみで待ち受ける。Windows の WebDAV
  クライアントは Basic 認証を平文で送るため、外部公開は絶対にしない。
- ログインはブラウザを使わない。`/login` の `browserid` / `pcftoken` は
  HTTP クライアントのメモリ上だけで使い、ディスクへ残さない。`ndus` を受けたら
  資格情報ストア（または 0600 ファイル）だけに保存する。
- TeraBox は End-to-End 暗号化ではない。運営側が内容へアクセスできる設計で
  あり、機密文書の保管先としては不適。この前提はクライアントでは変えられない。
- APK に含まれる危険な権限（`MANAGE_EXTERNAL_STORAGE`, `READ_PHONE_STATE`,
  `GET_ACCOUNTS`, `REQUEST_INSTALL_PACKAGES`, `SYSTEM_ALERT_WINDOW`,
  `RECORD_AUDIO`, `DUMP`, `DETECT_SCREEN_CAPTURE` ほか計 78 件）は、
  デスクトップ実装では要求しない。

## API 変更への備え

TeraBox の API は非公開で、予告なく変わる。

- `tbx doctor` が `/api/list` と `/api/quota` の応答を確認する。
- `errno -6` は再ログイン要求として扱い、無限リトライしない。
- トークン抽出は HTML の 2 箇所（`templateData` と `fn("<hex>")`）に依存する。
  どちらかが変われば `BootstrapFieldMissing` で明示的に落ちる（空値で続行しない）。
- 未知の `errno` は「未分類」と表示し、生値を隠さない。

## 2026-11-07 実測: 容量表示と無料枠の内訳

エクスプローラの「PC」欄に出る容量は、当初 `1024GB / 512GB 空き` の固定値だった
（`get_volume_info` にハードコードしていた）。実測で `/api/quota` が本物の値を
返すことを確認し、実値へ差し替えた。

| 項目 | 実測値 |
|---|---|
| 総容量 | 1,099,511,627,776 バイト（1 TiB） |
| 使用量 | 5,369,813 バイト |
| 残量 | 1,099,506,257,920 バイト |
| 無料枠上限（恒久） | 32,212,254,720 バイト（30 GiB） |
| 期間限定枠 | 1,067,299,373,056 バイト（994 GiB） |
| 期間限定枠の期限 | 2026-12-07 00:06（`time_limit_quota_expire_time` = 1796569611） |

`/api/quota` の生応答には `extra` があり、枠の内訳を持っている。

```json
"extra": {
  "init_quota_type": "permanent_30g_temp_994g",
  "time_limit_quota_expire_time": 1796569611
}
```

`permanent_30g_temp_994g` は「恒久 30GB + 期間限定 994GB」を意味する。
つまり**無料 1TB は恒久枠ではなく、994GB が期限付き**である。期限は約 30 日後。
公式ページの「期間限定（limited-time）」表記と整合する。

この内訳は `tbx quota` で表示する。合計だけを見せると「永久に 1TB」と
誤解されるため、恒久と期間限定を分けて出す。

容量が取れない場合は `get_volume_info` が 0 を返す（推測値で埋めない）。
0 はエクスプローラ上で「不明」として見える。

## 2026-11-07 実測: Windows マウント（WinFsp）

初回ログイン後の実アカウントで `tbx mount T: --mode winfsp` を実行し、
以下を実測した。

| 項目 | 結果 |
|---|---|
| ドライブ割り当て | 成功（`T:` が `dir` に出る、ボリューム名 `TeraBox`） |
| 一覧 | 成功（`TeraBox初心者ガイド.pdf` 5,364,374 バイトと `tbx-probe` が出た） |
| 読み出し | 成功（5,364,374 バイトを全量読み、先頭が `%PDF`） |
| フォルダ作成 | 成功（`T:\` 直下、サブフォルダ両方） |
| フォルダ削除 | 成功（サーバ側からも消えた） |
| ファイル書き込み | **制限あり**（下記） |
| ファイル上書き | **制限あり**（下記） |

### 実装中に直した不具合（すべて実測で再現 → 修正 → 再確認）

1. **一覧が 2 件目以降欠落**
   WinFsp のディレクトリ・マーカーは 8.3 短縮名（`tbx-prob`）で返る。
   フルネーム比較では一致せず、2 ページ目が丸ごと落ちていた。
   `crates/terabox-mount/src/winname.rs` で短縮名を生成し、両方で一致させる。
2. **削除直後の一覧に残骸**
   一覧キャッシュ（15 秒）を無効化していなかった。
   書き込み・削除・改名・フォルダ作成の後に親ディレクトリのキャッシュを捨てる。
3. **EOF 位置の読み出しで I/O エラー**
   WinFsp はサイズちょうどの offset で read を投げる。dlink サーバは範囲外の
   `Range` に HTTP 400 を返すため、`read_range` で終端をクランプして空を返す。
4. **アップロードが HTTP 405**
   `superfile2` は PCS ノード（`c-jp.terabox.com`）へ送る必要がある。
   `/rest/2.0/pcs/file?method=locateupload` が返す `host` を使う。
5. **上書きで別名ファイルが増える**
   `/api/create` は同名パスを上書きせず `name_20261106_234426.bin` を作る。
   書き込み前に既存を削除してから送る（削除→作成は実測で同パスに置けた）。
6. **`WriteAllText` が "Incorrect function"**
   WinFsp は既存ファイルを開き直すとき `overwrite` を呼ぶ。既定実装が
   `STATUS_INVALID_DEVICE_REQUEST` を返すため、自前で実装した。
7. **書き込み失敗が成功に見える**
   送信を `cleanup` まで遅らせていたが、`cleanup` は失敗を返せない。
   `write` の時点で送信し、失敗を呼び出し元へ返すようにした。

### 未解決: 書き込み系のサーバ側拒否（`need verify`）

一定量の書き込み後、サーバが書き込み系 API に `errno 4000023`、削除に
`errno 450016` を返すようになった（どちらもサーバ文言は `need verify`）。
- セッションは有効（`/api/list` `/api/quota` は正常）
- 解除条件（2026-11-30 に実測）: **新しいセッションでログインし直すと解除される**。
  パスワードログイン（`tbx login --email`）で入り直した `--home` では `tbx rm` が
  「1 件をゴミ箱へ移動しました」で通り、同じアカウントの古いセッションでは
  `450016` のまま拒否された。つまりサーバ側のセッション単位の状態で、
  アカウント全体の停止ではない。
- クライアント側では解除できないため、`errno` を日本語で明示し、
  マウントの書き込みは**失敗として返す**（黙って成功を装わない）
- 2026-12-01 に再現。解除済みのセッションでも、1 分ほどの間に削除・改名・移動を
  10 回前後まとめて投げると、その途中から `rename` と `delete` が `450016` になった
  （読み取りは同じセッションで通り続ける）。連続した書き込み自体が引き金になる

読み取り（`/api/list` `/api/quota` `/api/recycle/list`）と、フォルダ作成
（`/api/create` の isdir）、ゴミ箱からの完全削除（`/api/recycle/delete`）は
通り続ける。

### ゴミ箱 API の `fidlist`（実測）

`/api/recycle/restore` は **数値の配列**（`[1089841491208719]`）しか受けません。
文字列の配列（`["1089841491208719"]`）、単体値、`fs_id`/`fid` という別キー名は
すべて `errno 2`（param err）でした。実装は数値配列に直しました。

復元先に同名の項目があると `errno -8`（`file already exist`、`faillist` に該当 ID）
を返します。通常の削除が止まっている間でも、テスト残骸の掃除は
`/api/recycle/delete` で進められます。
## 検証済みの範囲（2026-11-06 時点）

- `cargo test --workspace`: 76 件 green（実ネットワーク 3 件は `ignored` で別枠）
- `cargo test -p terabox-core --test live_anonymous -- --ignored`: 3 件 green
  （jsToken 192 桁の抽出、未ログイン errno -6、不正共有リンクの業務エラー）
- MSVC + `winfsp-backend` での tbx ビルドと `tbx --version` / `tbx doctor` の実行
- WebDAV ハンドラの単体試験（PROPFIND / GET / HEAD / Range / 404 / Depth 制限）
- 分割ダウンロードのスタブ試験（全バイト一致、中断からのレジューム、範囲取得）
- 2026-11-07 時点の CDP 経路の前提確認（当時のログイン方式。現在は撤去済み）
- `scripts/verify.ps1` による受け入れ確認（全項目成功、終了コード 0）

## 検証していない範囲

- **共有リンクの解決**。有効な共有 URL を用意していないため、実 URL での
  一覧取得と保存は未実施（不正 URL の `errno 105` は実測済み）。共有の作成は
  `/share/create` `/api/share/create` とも HTTP 405 で作れないため、
  自分で作ったリンクでの確認もできていない。
- **WebDAV の `net use` 接続**。Windows の `WebClient` は停止中で、非管理者では
  起動できない（実測: `Cannot open WebClient service`）。Windows の WebDAV
  クライアントは Basic 認証を要求するが、実装は認証を持たない。
- **TUI の実端末での描画**。作業環境が非対話のため確認できない。共有ペインの
  入力・解決は実装済みだが、端末での見た目は未確認。
- **aarch64 の実行**。CI のランナーでビルドするだけで、実機での起動は未確認。
- **musl ビルドの資格情報ストア**。musl では keyring を積まないため、
  `--store file` が必須。この経路の実機確認は x86_64-gnu のみ。

アカウントでのログイン・一覧・ダウンロード・アップロード・削除・復元・
フォルダ一括取得・複数アカウントの切替は実測済み。Windows の WinFsp と
Linux の FUSE はマウント・読み書き・statfs まで実測済み。

これらは初回の実ログイン後に確認し、結果をこの文書へ追記する。

## 2026-11-07 実測: Linux の FUSE

Debian 13（`6.12.113+deb13-amd64`）実機で `tbx mount ~/mnt --mode fuse` を実行し、
以下を実測した。

| 項目 | 結果 |
|---|---|
| マウント | 成功（`silentbox on /tmp/fusemnt type fuse (rw,nosuid,nodev,relatime,user_id=1001,default_permissions)`） |
| 一覧 | 成功（`TeraBox初心者ガイド.pdf` が出た） |
| 読み出し | 成功（5,364,374 バイトを `cp` で取得、先頭 `%PDF-`） |
| 書き込み | 成功（`hello from linux fuse` を書き、サーバ側の一覧にも 22 B で反映） |
| `statfs` | 実値（Blocks Total 268,435,456 × 4 KiB = 1 TiB、Free 268,434,146） |

### 実測で判明した制約

- `fusermount3` が無いと `No such file or directory (os error 2)` で失敗する。
  `fuse3` パッケージの導入が要る（`/dev/fuse` だけでは足りない）。
- `MountOption::AutoUnmount` は `acl != Owner` を要求する。既定の `Owner` のまま
  付けると `auto_unmount requires acl != Owner` でマウントできない。実装では
  付けていない。
- `Config` は `non_exhaustive` なので構造体リテラルで組み立てられない。
  既定を作って項目を差し替える。
- 資格情報ストア（Secret Service）が無い環境では
  `Platform secure storage failure: DBus error: The name org.freedesktop.secrets
  was not provided by any .service files` になる。`--store file` を使う。
## 2026-11-07 実測: 暗号化マウント（rclone crypt 互換）

既定はオフ。`tbx crypt setup` を明示したときだけ有効になる。

### 互換性（実測）

| 方向 | 結果 |
|---|---|
| rclone → tbx | rclone が書いた暗号文を tbx が復号できた（本文一致） |
| tbx → rclone | tbx が書いた暗号文を `rclone cat` が復号できた（日本語含む内容一致） |
| ファイル名 | 両者が同じ暗号名を生成（`ac967he4f77fg0aqdv61ui4evs` 等） |
| 移行後のファイル | rclone から `secret.txt` として読め、内容も一致 |

### 実装中に実測で確定したこと

- **認証タグの位置**: Go の `secretbox.Seal` も Rust の `aead` も
  「暗号文 || タグ」。並べ替えは不要（当初は「タグ先頭」と誤認していた）。
- **scrypt の `Params::new`**: `len` は 10..=64 しか許さないが、`scrypt()` は
  出力長を `out` スライスから取る。rclone は 80 バイト必要なので `len=32` を
  渡し、80 バイトの出力スライスを渡す。
- **EME の既知ベクタ**: rfjakob/eme の 16 バイト・2048 バイトのベクタで一致。
- **WebDAV の `net use`**: `WebClient` サービスが停止していると
  `System error 67`（ネットワーク名が見つからない）で失敗する。暗号化そのもの
  ではなくドライブ割り当ての問題。

### 未対応

- **暗号化 + WinFsp**: 0.2.2 で対応した。以前は WinFsp のホストが具象
  `TeraBoxFs` を要求していたため暗号化層を差し込めず、明示的に失敗していた。
- **暗号化されたファイルの部分書き込み**: API が全体置換しか提供しないため、
  開いたハンドル全体を送り直す。
- **`obfuscate` のファイル名方式**: `standard` と `off` のみ実装。

## PC 起動時の自動マウント（実測）

- Windows: HKCU の `Run` キーへ `"<exe>" mount T:` を書く。`reg query` で
  登録・削除を確認済み。
- Windows の `Run` キーには、`tbx.exe` ではなく同梱の `tbxlaunch.exe` を登録する。
  0.3.1 で判明した不具合（再起動時にコンソールウィンドウが出て、閉じると
  マウントが外れる）の修正。`tbx.exe` は PE サブシステムが Console なので、
  `Run` から直接起動すると OS が `conhost.exe` を起こして窓を作る。ランチャーは
  GUI サブシステムで、`DETACHED_PROCESS` 付きで `tbx` を起動し、自分は数秒後に
  終了する。実測: ランチャー経由では窓が 0 枚、マウント担当 `tbx` の親に
  `conhost.exe` がいない。
- Linux: `systemd --user` のユニット。`daemon-reload` を省くと
  `Unit silentbox.service does not exist` で失敗する（実測 → 修正）。
- **独自の `XDG_CONFIG_HOME`**: `systemd --user` は起動時の値を固定して持つため、
  プロセスごとに変えた場所のユニットは認識されない（実測）。警告を出す。
- 登録するのはマウントだけ。転送やログインは自動で走らせない。
## 2026-11-07 実測: インストーラの日本語が文字化けした

アンインストール確認のダイアログで、本文だけが
`è¨­å®šãƒ»ã‚­ãƒ£ãƒƒã‚·ãƒ¥...` のような列になった。見出し
（「silentbox (tbx) 0.2.0 アンインストール」）は正常だった。

### 根本原因

`install/installer.nsi` を **UTF-8 BOM なし**で保存していた（先頭 3 バイトが
`3B 20 74`）。NSIS は BOM の無い `.nsi` を ANSI として読むため、ランナーの
既定コードページ（en-US の cp1252）で UTF-8 の日本語が Latin-1 として解釈され、
上記の列になった。MUI の標準文言は `Japanese.lang` から読まれるので無事だった
（本文だけが壊れたのはこれで説明できる）。

### 対策

- `installer.nsi` を UTF-8 **BOM あり**で保存する。
- CI に `test-installer` ジョブを追加し、毎 push でインストーラをビルドする。
  BOM の有無を `head -c 3 | xxd` で機械的に確認し、無ければ失敗させる。
  リリース時だけ作ると、壊れたまま配布される（今回それが起きた）。
## 2026-11-07 実測: インストーラの検証で分かったこと

### NSIS の落とし穴（すべて実測で踏んだ）

| 症状 | 原因 | 対策 |
|---|---|---|
| 日本語が `è¨­å®š...` になる | installer.nsi に UTF-8 BOM が無い。NSIS が ANSI（cp1252）として読む | BOM を付ける。CI で `head -c 3 \\| xxd` を確認 |
| `invalid VIProductVersion format` | `/DVERSION=0.0.0-ci` を 4 桁数値に使った | 表示用と `VERSION4` を分ける |
| `makensis が見つかりません` | ランナー同梱の NSIS が PATH/所定パスに無い | Chocolatey で導入し、実体パスを確定 |
| `/DEXE` に絶対パスが渡らない | `/D` は引用符なしの 1 トークン | 相対パスで渡す |
| 入る exe 名が `tbx-installer-input.exe` | `File` はソースのベース名を使う | `File /oname=${APP_EXE}` |
| アンインストールで空ディレクトリが残る | `RMDir` 非再帰 + 作業ディレクトリが `$INSTDIR` | `SetOutPath $TEMP` + `RMDir /r` |
| `/S` でも確認 MessageBox が出て止まる | `MessageBox` が無音を考慮していない | `IfSilent` で飛ばす（既定はデータを残す） |

### 検証できたこと

- 無音インストール → `tbx 0.2.0` が起動。
- 無音アンインストール → `%LOCALAPPDATA%\silentbox` が完全に消える。
- 対話アンインストールの確認本文が
  「設定・キャッシュ・保存済みパスワードも削除しますか？」と正しく表示される
  （UI オートメーションで文字列を取得）。
- Linux の `install.sh` が Debian 上で `PREFIX` を尊重して入り、`tbx 0.2.0` が起動。

### 検証できていないこと

- 対話アンインストールの「はい」を押した場合のデータ削除は、GUI 自動操作が
  NSIS のウィンドウ生成タイミングと噛み合わず確認できていない。無音時の
  「残す」経路だけが実測済み。
- インストーラのデジタル署名は無い（SmartScreen の警告が出る可能性がある）。
## 2026-11-07 実測: WinFsp が「利用可能」と表示されたのにマウントが失敗した

`tbx doctor` が `[ok] WinFsp: 利用可能` を出した直後、`tbx mount T:` は
`WinFsp を初期化できませんでした（WIN32_ERROR）` で失敗した。

### 根本原因

`winfsp_init`（winfsp 0.13）は次の順で DLL を探す。

1. `LoadLibraryW("winfsp-x64.dll")`（名前だけの読み込み）
2. `system` feature が有効な場合のみ、レジストリ `HKLM\SOFTWARE\WOW6432Node\WinFsp`
   （または `HKLM\SOFTWARE\WinFsp`）の `InstallDir\bin\winfsp-x64.dll`

一方 `winfsp_available()` は `%ProgramFiles(x86)%\WinFsp\bin\winfsp-x64.dll` の
存在だけを見ていた。この環境には DLL が実在したが、`InstallDir` は未登録で、
PATH にも exe の隣にも無かったため、判定は真・実行は失敗という食い違いになった。

### 対策

- `winfsp_available()` を、`winfsp_init` が実際に試す位置（exe の隣 →
  `InstallDir\bin` → 既定のインストール先）の列挙に揃えた。
- `preload_winfsp_dll()` で解決済みの DLL を絶対パスで読み込む。
  `LoadLibraryW` は読み込み済みモジュールを返すので、その後の名前読み込みが
  解決できる。実測: DLL を exe の隣に置かずに `T:` へマウントでき、
  読み込んだパスは `C:\Program Files (x86)\WinFsp\bin\winfsp-x64.dll` だった。
- `system` feature は使わない。有効にすると `winfsp-sys` がビルド時に
  `winfsp/inc/winfsp.h` を要求するが、WinFsp の MSI は `inc` を含まない
  （実測: `fatal error: 'winfsp/winfsp.h' file not found`）。ランタイムだけを
  入れた環境でビルドできないため、DLL の探索は自前で行う。

### 未検証

WinFsp を導入していない環境で `preload_winfsp_dll` が確実に失敗し、
案内メッセージが出ることは、この環境では再現できていない（既に導入済み）。

## 2026-11-07 実測: 無音インストールが任意セクションを実行した

`tbx-0.2.0-setup.exe /S` で入れたところ、構成画面で何も選んでいないのに
HKCU の `Run` に自動起動が登録され、WinFsp の配布ページも開いた。
NSIS の `Section` は既定で「選択済み」になるため、任意のつもりの項目が
無音でも実行されていた。

対策として任意セクションを `Section /o` にし、既定で未選択にした。
`/S` でも何も起きない。実測: 0.2.1 のインストーラを `/S` で実行した後、
`Run` キーは空で、`chrome` の新規起動も無かった。
## 2026-11-07 実測: MSI の署名検証だけでは改変を検出できない

インストーラは WinFsp の MSI を起動する前に `Get-AuthenticodeSignature` で
署名を確かめている。この挙動を単体で実測した。

| 入力 | Status | 期待 |
|---|---|---|
| 公式の MSI（未改変） | `Valid` | 実行する |
| 途中の 1 バイトを書き換えた MSI | `Valid` | 止めたいが止まらない |
| 半分に切り詰めた MSI | `NotSigned` | 止める（実際に止まる） |

MSI は署名対象外の領域（チェックサムや証明書テーブルなど）を含むため、
一部の改変では署名が有効なままになる。したがって署名検証は「明らかに
壊れた・未署名のもの」を止める二次防御であって、改変検出の主力ではない。

改変検出の主力は CI の SHA-256 照合。CI は公式リリースから MSI を取得し、
`073A70E00F77423E34BED98B86E600DEF93393BA5822204FAC57A29324DB9F7A` と
一致することを確かめてから同梱する。配布されるインストーラに含まれる MSI は、
この検証を通ったものに限られる。

利用者側で同梱 MSI のハッシュを確認する手段は用意していない（インストーラは
NSIS でハッシュ計算をしない）。必要なら `certutil -hashfile` で確認できる。
## 2026-11-08 実測: 暗号化 + WinFsp マウント

WinFsp のホストが `Arc<dyn RemoteFs>` を受けるようにしたことで、暗号化層を
挟んだまま `T:` にマウントできた。

| 確認 | 結果 |
|---|---|
| `tbx mount T: --crypt`（Windows / WinFsp） | `T:` が立ち上がる |
| `T:` 直下の一覧 | 平文の PDF は出ない（復号できない名前を除外） |
| `T:` への書き込み（43 バイト） | 成功 |
| サーバ側の実体 | `RCLONE` で始まる 91 バイトの暗号文 |
| 暗号文に平文・日本語が含まれるか | どちらも含まれない |
| 同じマウントからの読み出し | 元の内容が返る |
| マウント経由の削除 | ゴミ箱へ入り、`tbx trash clear` で完全に消える |

### 途中で踏んだこと

- 最初の書き込みは `errno 4000023`（`need verify`）で拒否された。暗号化とは
  無関係で、平文の `tbx put` でも同じだった。`tbx login` でブラウザの
  セッションを取り直すと解消した（ブラウザは `/japanese/login` を開いたが、
  既存 Cookie で自動的に通過した）。
- ゴミ箱を空にした直後に `ls` が暗号文を出し続けたため「消えていない」と
  誤認した。実際はゴミ箱へ入る前の状態を見ていた。`tbx rm` で移してから
  `trash clear` すると `ls` から消え、`get` は
  `31066 file does not exist` を返した（実体が消えた証拠）。
## 2026-11-08 実測: インストーラが PATH を壊す（Issue #1）

Issue #1 の指摘は正しかった。ただし修正案（`ReadRegStr` + `WriteRegExpandStr`）
も、まさに壊れる条件では動かない。実測で両方を確かめた。

### 症状の再現

| 手段 | 入力 | 結果 |
|---|---|---|
| `setx PATH`（Issue の指摘） | 1100 文字 | 1024 文字で保存。終了コード 0、警告は stderr のみ |
| `setx PATH`（実際の PATH） | 2593 文字 / 69 エントリ | 1024 文字 / 32 エントリ。末尾が `C:\` で切れた |
| NSIS `ReadRegStr`（Issue の修正案） | 1023 文字 | 正しく読めた（len=1023） |
| NSIS `ReadRegStr`（Issue の修正案） | 1024 文字 | 例外も警告もなく空文字列（len=0） |
| NSIS `ReadRegStr`（Issue の修正案） | 1100 文字 | 同上（len=0） |
| NSIS `ReadRegStr` + `/DNSIS_MAX_STRLEN=8192` | 1100 文字 | 変わらず len=0 |

つまり Issue の修正案をそのまま適用すると、長い PATH を持つ環境で既存値を
「空」と誤認し、PATH 全体を `$INSTDIR` だけで上書きする。実際にこの調査中に
2593 文字 -> 37 文字まで壊した（退避から復旧した）。

### 採った修正

PATH の加減算を `install/update-path.ps1` へ委譲する。.NET の
`Microsoft.Win32.Registry` を直接使い、長さ制限を受けずに読み書きする。
`DoNotExpandEnvironmentNames` で読み、値の種類（REG_SZ / REG_EXPAND_SZ）を
そのまま書き戻す（`%VAR%` を実パスに化けさせない）。

NSIS 側は環境変数で action とディレクトリを渡し、`nsExec::ExecToStack` で
終了コードと標準出力の 1 行目（`ADDED` / `ALREADY` / `REMOVED` / `NOTFOUND`）
を受け取る。

### 実測結果

| 手順 | PATH | エントリ数 |
|---|---|---|
| 開始（2593 文字） | 2593 | 69 |
| インストール | 2631 | 70（既存 69 件すべて残存、失われた 0） |
| 再インストール | 2631 | 70（`ALREADY` で重複追記なし） |
| アンインストール | 2593 | 69（退避と完全一致） |

長い PATH（4070 文字）でも同じ結果だった（4108 -> 4070 で完全一致）。

### 途中で踏んだこと

- 補助スクリプトを `$PLUGINSDIR` へ置く前に `InitPluginsDir` を呼ばないと、
  実行時に「.ps1 が存在しません」で失敗する。`File` は成功したように見える。
- `.ps1` に UTF-8 BOM が無いと、Windows PowerShell 5.1 が ANSI として読み、
  日本語コメントで構文が壊れる（実測: `Missing ')' in method call`）。
- アンインストール前にマウント（`tbx mount`）を止めないと、実行中の
  `tbx.exe` がロックされ、`RMDir /r` が `tbx.exe` を消せない。これは
  インストーラの不具合ではなく、手順の前提。
## 2026-11-08 実測: NSIS アンインストーラの完了を待てない

CI の PATH 回帰テストで「アンインストール後も PATH が 4115 文字のまま」と
判定された。原因は PATH 更新の失敗ではなく、待機の誤りだった。

実測:

| 事象 | 所要 |
|---|---|
| `uninstall.exe /S` の `WaitForExit` が返るまで | 0.3 秒 |
| その時点で `%LOCALAPPDATA%\silentbox\tbx.exe` | まだ存在する |
| さらに 8 秒後 | 消えている |

NSIS のアンインストーラは自分自身を一時ディレクトリへ複製して起動し、元の
プロセスはすぐ終了する。したがって `WaitForExit` は「複製が始まった時点」で
返り、後始末の完了を保証しない。ローカルではタイミングが合って通っていたが、
CI では露見した。

対策として、CI のテストは PATH が元の値へ戻るまで 0.5 秒間隔で最大 120 秒
ポーリングする。テストのためだけの待機だが、アンインストーラの挙動を
正しく扱うには必要。
## 2026-11-08 実測: GitHub の releases/download が 504 を持続的に返す

CI の「同梱する WinFsp の MSI を検証」が 504 Gateway Time-out で失敗した。
再試行を入れても 3 回とも 504 だったため、一過性か持続的かを切り分けた。

| 経路 | 結果 |
|---|---|
| `releases/download/v2.1/winfsp-2.1.25156.msi` を 5 回 | 5 回とも 504 |
| `api.github.com/repos/winfsp/winfsp/releases/tags/v2.1` | 200（メタデータは取れる） |
| `api.github.com/.../releases/assets/261281897` + `Accept: application/octet-stream` | 200、2,191,360 バイト |

取得した MSI の SHA-256 は
`073A70E00F77423E34BED98B86E600DEF93393BA5822204FAC57A29324DB9F7A` で公式と
一致し、Authenticode 署名も `Valid`（NAVIMATICS LLC）だった。

対策として CI とリリースの取得手順に、通常 URL で失敗した場合の API 経由
フォールバックを入れた。実測でこの経路が通ることを確認している。

なお、この 504 は GitHub 側の一時的な障害であり、恒久的な仕様ではない。
通常 URL が復旧すれば、そちらが使われる（フォールバックは発動しない）。
## 2026-11-08 実測: 暗号化マウントの速度

暗号化モードが遅いという指摘を受け、書き込みと読み出しを実測した。
結論として、遅さの主因は暗号処理ではなく、書き込みのたびにファイル全体を
送り直していたことだった。

### 書き込み

| 版 | 20 MiB の所要 | 速度 |
|---|---|---|
| 変更前（1 回の write ごとに全量送信） | 50.6 秒 | 0.40 MiB/s |
| 変更後（`flush` / `cleanup` で 1 回だけ送信） | 2.2〜2.7 秒 | 7.5〜9.0 MiB/s |

約 20 倍。内容は SHA-256 で一致した（`CD52D81E...C973CC`）。

途中で「8 MiB を超えたら送る」という閾値方式を試したが、これも遅かった。
TeraBox の API はオブジェクト全体の置き換えしか提供しないため、途中で送ると
「まだ書き込み途中の内容で丸ごと上書き」したうえ、続きが来るたびにまた全体を
送ることになり、転送量が二乗に増える。実測では 8 MiB 以降の毎回の `write`
が全量再送になり、34.6 秒かかった（閾値なしの 2.6 秒に対して 13 倍）。

`flush` は失敗を返せる唯一の確定点なので、そこで 1 回だけ送れば足りる。
巨大ファイルでメモリを圧迫しないよう、上限の 8 倍を超えたときだけ途中送信する。

### 読み出し

| 版 | 20 MiB の所要 | 速度 |
|---|---|---|
| 変更前 | 15.0 秒 | 1.34 MiB/s |
| 変更後 | 11.7 秒 | 1.71 MiB/s |

改善は約 1.3 倍。内訳を測ると、WinFsp が 1 MiB 固定で `read` を要求し、
1 回の範囲取得に約 1.7 秒かかっていた。20 MiB なら 20 回で 34 秒のはずだが
実測は 11.7 秒なので、複数は並行して走っている。つまり律速は 1 本あたりの
帯域（約 0.6 MiB/s）で、暗号化の有無では変わらない。

比較のため暗号化を切って同じ 20 MiB を測ると、書き込み 7.4 MiB/s、
読み出し 1.70 MiB/s だった。暗号化による劣化はほぼ無い。

### 変更したもの

- dlink のキャッシュ（15 分）。読み出しのたびに `/rest/2.0/pcs/file` を
  叩かなくなり、HTTP の往復が 1 回減った。403 が返ったら捨てて 1 回だけ取り直す。
- 読み出し用の HTTP クライアントを 1 個だけ作って使い回す（以前は
  `read_range` のたびに作っていた）。
- 暗号ヘッダ（32 バイト）のキャッシュ（10 分）。書き込み・削除・改名で捨てる。
- 書き込みを `flush` / `cleanup` まで溜める。
- 送信要否の判定を長さだけで行い、全量の clone は送るときだけにした。
- 分割サイズを設定（`part_size_mib`）から取る。
- WinFsp のスレッド数を設定（`mount_threads`、既定 8）から取る。
- FUSE の `n_threads` を設定し、Linux では `clone_fd` を有効にした。

### 途中で踏んだこと

計測中に `T:` が古いバイナリのプロセスに掴まれたままになり、「新しい実装で
測った」つもりの数値が実は古い実装のものだった。`T: をマウントできませんでした:
オブジェクト名は既に存在します` が stderr に出ていたのに、気付かずに
51 秒という数値を記録するところだった。以後、計測前に `T:` を使っている
プロセスを列挙して止め、マウント成功を確認してから測るようにした。
### 100 MiB での追試と、固定上限の不具合

20 MiB で得た結果が大きいファイルでも成り立つかを 100 MiB で確かめた。
ここで、8 倍の安全上限（64 MiB）が新たな二乗再送を生んでいたことが判明した。

| 版 | 100 MiB の書き込み | 速度 |
|---|---|---|
| 固定上限 64 MiB | 359.4 秒 | 0.28 MiB/s |
| 上限を倍々に伸ばす | 11.0 秒 | 9.07 MiB/s |

固定上限のままだと、64 MiB を超えてからは書き込みのたびに 64 MiB 以上を
全量送り直すため、20 MiB のときと同じ二乗の増加が戻る。上限を送るたびに
倍へ進めれば、再送は log2 回（100 MiB なら 64, 128 の 2 回）で済む。

読み出しは 100 MiB で 57.8 秒（1.73 MiB/s）だった。内容は SHA-256 で一致
（`20492A4D...109E0E`）。

### 読み出しの並列度は効かない

`mount_threads` を 8 から 16 に上げても、100 MiB の読み出しは 57.8 秒
（1.73 MiB/s）で変わらなかった。WinFsp は 1 MiB 固定で `read` を要求し、
1 回の範囲取得が約 0.6 MiB/s で頭打ちになる。並列度ではなくサーバ側の
1 本あたりの帯域が律速なので、スレッド数を増やしても伸びない。
`mount_threads` は既定 8 のまま据え置く。

### 見つかった不具合: 部分的な設定ファイルが読めない

`tbx config` で `mount_threads` だけを書いた設定ファイルを作ると、
`missing field 'user_agent'` でマウントも `crypt status` も動かなくなった（実測）。
`Config` の全項目が必須だったため。`#[serde(default)]` を付けて、書きたい項目
だけを書けるようにした。修正後、`mount_threads = 16` だけの設定ファイルで
`crypt status` が成功することを確認した。
## 2026-11-09 実測: 一覧の 2 件目以降が消える（winname のマーカー照合）

「T: に何も表示されない」「写真を入れても入らない」という報告を受け、
2 つの独立した原因を実測で切り分けた。

### 原因 1: 書き込み拒否（need verify）

サーバが書き込みを拒否していた。CLI でもマウント経由でも同じ結果になる。

| 操作 | 結果 |
|---|---|
| `tbx put` | errno 4000023 `/api/precreate` サーバ文言 `need verify` |
| T: へのコピー | 同じ（mount の stderr に `[persist] ... need verify`） |
| `tbx rm` | errno 450016 `/api/filemanager?opera=delete` `need verify` |
| `tbx get` | 成功（読み出しはゲートされない） |

`tbx login` で再ログインすると解除された（再ログイン直後の `tbx put` が
成功することを実測）。2026-11-30 にはパスワードログイン（`tbx login --email`）
で入り直した新しい `--home` で `tbx put` と `tbx rm` が通り、同じアカウントの
古いセッションは `450016` のまま拒否された。**セッション単位の状態**で、
アカウント全体の停止ではない。
利用者から見ると「コピーしたのに何も無い」状態になる。

### 原因 2: 一覧の 2 件目以降が欠落（マーカーの切り詰め）

書き込みが通るようになった後も、サーバに 2 件あるのに T: には 1 件しか
出なかった。計測用のログで `read_directory` の入力を出したところ、
2 件を返しているのに 1 件しか表示されない。

```
[io] readdir / entries=2 names=["a.png", "b.png"] buflen=664 marker=None
[io] readdir / entries=2 names=["a.png", "b.png"] buflen=4384 marker=Some("a.pn")
```

1 回目（`marker=None`）で `a.png` がバッファに入り、`b.png` は入りきらない。
2 回目は WinFsp が `a.png` の位置を示すために返すマーカーが `a.pn` だった
（名前より短い）。`marker_matches` は完全一致と 8.3 短縮名
（`A.PNG`）だけで比べていたため、`a.pn` はどちらにも一致せず、
開始位置が見つからないまま 1 件も返さない。結果として 2 件目以降が
丸ごと欠落する。

WinFsp の `DirMarker` は「バッファに収まる範囲で切り詰めて返す」ため、
マーカーが名前の接頭辞になっている場合は一致とみなす必要がある。
接頭辞は 3 文字以上に限った。1〜2 文字を許すと `a` が `abc.txt` に
一致して 1 件飛ばす。

修正前は再現テストが落ち、修正後は通ることを実測した。実機でも
2 件 → 2 件、4 件 → 4 件と欠けなくなった。

### 平文ファイルは一覧に出ない（設計）

暗号化ビューは復号できない名前を一覧から落とす。既存の PDF が平文の
ままだったため、T: から見えなかった。`tbx crypt-migrate / --apply
--delete-source` で暗号化形式へ移すと一覧に出るようになり、SHA-256 も
一致した（`EE05DBF8...DF39CE`）。
### 原因 3: マウント経由の削除が効かない

一覧が直った後、T: からファイルを消しても「Incorrect function」で失敗し、
サーバからも消えなかった。計測すると、`del` は `set_delete` を一度も呼ばず、
`cleanup` に flags=33 で来ていた。

```
[io] cleanup /photo2.png flags=33
```

33 = 0x21 = `FspCleanupSetLastAccessTime`(0x20) | `FspCleanupDelete`(0x01)。
ところが `cleanup` は「削除は `set_delete` で受ける」と信じて、削除フラグが
立っていれば即 return していた。結果として削除要求が黙って捨てられていた。

`cleanup` で削除フラグが立っている場合に実際に削除するよう直した
（`cleanup` は失敗を返せないので、失敗はログに残す）。修正後、T: からの
削除でサーバ上からも消えること、改名も通ることを実測した。
`FspCleanupDelete` が 0x01 であることを回帰テストで固定した。
## 2026-11-17 実測: Windows の WebDAV マウント（Issue #2）

`tbx mount T: --mode webdav` でエクスプローラーからの操作が失敗する、という
報告を実測で確かめた。指摘は 5 点あり、いずれもコードの状態と一致した。

### 1. 受付ループの位置（システムエラー 67）

受付ループが `connect_drive`（`net use`）の後にあった。`net use` は割り当ての
途中で OPTIONS と PROPFIND を投げ、その応答を待つ。応答する側がまだ動いて
いないので待ちが切れる。

実測: 起動直後に `curl -X OPTIONS http://127.0.0.1:8765/` を叩くと
10 秒でタイムアウトし `http_code=000`、`T:` は付かなかった。

修正: 受付ループを先に spawn し、`net use` を `spawn_blocking` で待つ。
失敗したら `server.abort()` する。修正後、`T:` が付くことを実測した。

### 2. PROPFIND の自身の行（同じ名前のファイルが既に存在します）

`propfind` が自身の行を `(p, None)` で積んでいた。`build_multistatus` は
`None` をコレクション扱いにするため、ファイルをサイズ 0 のフォルダとして
応答していた。Windows はこれを「同名のフォルダがある」と解釈する。

修正: `metadata` の結果から `FsEntry` を作って積む。実測:
`/3C3F54E0-...jpeg` の PROPFIND が `resourcetype` 空・
`getcontentlength` 909587 で返ることを確認した。

### 3. 名前変更・移動

`/api/filemanager?opera=rename` は `filelist=[{"path":...,"newname":...}]`
に `async=2`・`onnest=fail` を付ける形が正しい。以前は
`filelist=["/a/old"]` + トップレベルの `newname` で `errno 2`（param err）に
なり、仕様を特定できずに「読み出し→再アップロード→削除」で代替していた。

修正: `ApiClient::rename_entry` / `move_entry` を足し、`remote::rename` を
そちらへ切り替えた（フォルダも動く）。form の形は純関数
（`rename_filelist` / `move_filelist` / `rename_params`）へ出して試験で固定。

実サーバでの成否は、`need verify` が解除されたセッション（2026-11-30 に
パスワードログインで入り直したもの）で確認できる状態になった。
それ以前は書き込み系 API が `need verify`（errno 450016）で拒否されていた。

### 4. PROPPATCH / LOCK / UNLOCK

`DAV: 1, 2` を名乗っているため Windows はコピーの前後にこれらを送る。
405 のままだとコピーが止まる。

修正: PROPPATCH は要求されたプロパティを 207 で返し、LOCK は
`Lock-Token` 付きの 200、UNLOCK は 204 を返す。実際の排他はしない
（ローカル 1 人利用の前提）。実測: LOCK 200、PROPPATCH 207、UNLOCK 204。

### 5. 親が無いときの PROPFIND

`/api/list` の errno -9 をそのまま 502 で返していた。502 だと Windows は
サーバ異常とみなして操作を中断する。

修正: errno -9 だけ 404 にし、他は 502 のまま。試験で固定した。

### 実測の限界

- 1・2・4・5 は修正後に実機で確認した。
- 3 はコードの形を試験で固定したが、実サーバでの成否は未確認（上記のゲート）。
- エクスプローラーからのコピー・上書き・移動そのものは、書き込みが
  `need verify` で拒否されるため通しで確認できていない。

### 補足で入れたもの

`--verbose` のフィルタへ `terabox_mount=debug` を足し、WebDAV が
メソッド・パス・Depth・Destination・ステータスの 1 行を出すようにした。
## 2026-11-30 実測: Chrome 不要化（QR ログイン）

`tbx login` は外部ブラウザも CDP も使わない。端末に QR を描画し、スマホの
公式アプリで承認すると `ndus` が返る。実測した内容は次のとおり。

| 項目 | 実測値 |
|---|---|
| `/login` の Set-Cookie | `browserid`（60 文字）、`csrfToken`（24 文字） |
| `qrcode/get` の必須項目 | `browserid` と `pcftoken` のみ。Cookie 不要、`jsToken`/`dp-logid` 不要 |
| `qrcode/get` の応答 | `code:0` と `data.qrcode`（PNG の data URI）・`data.seq`・`data.uuid` |
| QR PNG の寸法 | 430×430 px、静穏帯 10 px、41 モジュール（1 モジュール 10 px） |
| `qrcode/login` のホールド | 25,084 ms と 25,092 ms（未スキャンで `code 39`） |
| 端末描画の検証 | 同じ PNG から独立に格子を作り、描画結果と 1,681 モジュール全一致（不一致 0） |
| `tbx doctor` の新項目 | `[ok] QR ログイン API: login ページから browserid / pcftoken を取得できた` |

### 確認していないこと

- スマホの公式アプリで実際に読み取り・承認した往復（この環境では操作できない）。
  `code 0` かつ `step 1` の応答から `ndus` を受ける経路は、仕様の実測ではなく
  Web バンドルの実装と応答整備に基づく。
- サーバが `seq` の連番を検証しているか（毎回 +1 以外を試していない）。
- 25 秒より長いホールドがあるか（2 標本のみ）。

### VIP 状態が取得できない（2026-12-01 実測）

`tbx whoami` / `tbx quota` の VIP 状態は常に「取得に失敗しました」になる。

- `/api/user/getinfo` は本セッションで **`errno 2`**（`指定したファイルまたはフォルダが見つかりません`）を返す。
  認証済みでもこの応答になるため、VIP 情報の取得先として使えない。
- `/api/quota` の応答キーは実測で
  `errmsg / errno / expire / extra / free / newno / request_id / sbox_used / server_time / total / used`。
  `recmdVip` などの VIP 系キーは**含まれない**。
- `/passport/account/info`（Web 版が使う経路）は HTTP 400・`code 2` を返す。
  必要なパラメータ（`pcftoken` や `browserid`）がログイン済みセッションと噛み合っていない。

現状は「取れないものを推定で埋めない」方針のまま、未取得として表示する。

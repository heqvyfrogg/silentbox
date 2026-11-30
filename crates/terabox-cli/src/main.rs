//! `tbx` のコマンドライン定義と実行。
//!
//! 標準出力はデータ、標準エラーは進捗とメッセージ。`--json` を付けた場合は
//! 標準出力に JSON だけを出す（パイプで使えるようにする）。

mod accounts;
mod autostart;
mod format;
mod login;
mod secret;
mod walk;
mod which;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use terabox_core::api::ApiClient;
use terabox_core::config::Config;
use terabox_core::store::Ledger;
use terabox_core::transfer::{
    DownloadRequest, Downloader, Progress, UploadRequest, Uploader,
};
use terabox_core::{Session, TbxError};

/// 非公式の TeraBox クライアント。
#[derive(Parser, Debug)]
#[command(
    name = "tbx",
    version,
    about = "TeraBox を操作する非公式クライアント（広告なし・並列転送・マウント対応）",
    long_about = None
)]
struct Cli {
    /// 設定ファイルの代わりに使う作業ディレクトリ。
    #[arg(long, global = true, env = "TBX_HOME")]
    home: Option<PathBuf>,

    /// 使うアカウント名。未指定なら索引の既定、それも無ければ `default`。
    #[arg(long, global = true, env = "TBX_ACCOUNT")]
    account: Option<String>,

    /// 機械可読な JSON を標準出力へ出す。
    #[arg(long, global = true)]
    json: bool,

    /// 詳細ログを標準エラーへ出す。
    #[arg(long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// ログインする（既定は QR コード、`--paste` 系は ndus の直接入力）。
    Login {
        /// Cookie を貼り付けてログインする（TTY 時は対話入力、`TBX_NDUS` や `--ndus-stdin` / `--ndus-file` と併用で非対話）。
        #[arg(long)]
        paste: bool,
        /// `ndus` Cookie を標準入力から非対話で読み込む（シェル履歴に残らない）。
        #[arg(long, conflicts_with = "ndus_file")]
        ndus_stdin: bool,
        /// `ndus` Cookie を指定ファイルから非対話で読み込む。
        #[arg(long, conflicts_with = "ndus_stdin")]
        ndus_file: Option<PathBuf>,
        /// メールアドレス + パスワードで直接ログインする（`--password-stdin` と併用）。
        ///
        /// サーバが Captcha を要求した場合は、その旨のエラーで止まる（突破はしない）。
        #[arg(long, conflicts_with_all = ["paste", "ndus_stdin", "ndus_file"])]
        email: Option<String>,
        /// `--email` のパスワードを標準入力から読む（履歴・引数に残さない）。
        #[arg(long, requires = "email")]
        password_stdin: bool,
        /// 登録するアカウント名。省略時は `--account` の解決結果。
        #[arg(long)]
        name: Option<String>,
        /// 秘密の保存先（auto / keyring / file）。省略時は auto（使えない環境では 0600 file へフォールバック）。
        #[arg(long, env = "TBX_STORE")]
        store: Option<String>,
    },
    /// 保存済みセッションを削除する。
    Logout {
        /// 削除するアカウント名。省略時は現在のアカウントだけ。
        name: Option<String>,
        /// 登録済みを全部消す。
        #[arg(long)]
        all: bool,
    },
    /// 登録済みのアカウントを一覧する。
    Accounts,
    /// 既定で使うアカウントを切り替える。
    Use {
        /// 切り替え先の名前。
        name: String,
    },
    /// 今使っているアカウントの容量・書き込み権限を表示する。
    Whoami,
    /// リモートの一覧を表示する。
    Ls {
        /// 表示するディレクトリ（`/` 始まり）。
        #[arg(default_value = "/")]
        path: String,
        /// 並び順。
        #[arg(long, value_enum, default_value_t = ListOrder::Name)]
        order: ListOrder,
        /// 降順。
        #[arg(long)]
        desc: bool,
        /// 1 ページの件数（1 以上）。
        #[arg(long, default_value_t = 1000, value_parser = clap::value_parser!(u32).range(1..=10000))]
        num: u32,
        /// 長い形式（サイズ・更新時刻つき）。
        #[arg(long)]
        long: bool,
    },
    /// 容量・VIP・制限を表示する。
    Quota,
    /// ファイルをダウンロードする。
    Get {
        /// リモートの絶対パス。フォルダを指定すると中身をまとめて取る。
        path: String,
        /// 保存先ディレクトリ（既定は設定の download_dir）。
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// 保存ファイル名の上書き（単一ファイルのときのみ）。
        #[arg(long)]
        name: Option<String>,
        /// 分割接続数（1〜32）。省略時は設定値。
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=32))]
        conn: Option<u8>,
        /// 既存ファイルがあっても最初から取り直す。
        #[arg(long)]
        restart: bool,
        /// フォルダ取得時に同時に落とすファイル数（1〜32）。
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=32))]
        jobs: u8,
    },
    /// ファイルをアップロードする。
    Put {
        /// ローカルファイル。
        local: PathBuf,
        /// 保存先ディレクトリ。
        #[arg(long, default_value = "/")]
        remote: String,
        /// 保存名の上書き。
        #[arg(long)]
        name: Option<String>,
    },
    /// 共有リンクの中身を表示する。
    Share {
        /// `https://www.terabox.com/s/1xxxx` 形式の URL か ID。
        url: String,
        /// 自分の領域へ保存する。
        #[arg(long)]
        save: bool,
        /// 保存先ディレクトリ。
        #[arg(long, default_value = "/")]
        dest: String,
    },
    /// 動画を外部プレーヤで再生する。
    Play {
        /// リモートの絶対パス。
        path: String,
        /// 使用するプレーヤ。
        #[arg(long)]
        player: Option<String>,
        /// URL を表示するだけで起動しない。
        #[arg(long)]
        print_url: bool,
    },
    /// ゴミ箱を操作する。
    Trash {
        #[command(subcommand)]
        action: TrashAction,
    },
    /// 削除（ゴミ箱へ移動）。
    Rm {
        /// 削除するリモートパス。
        paths: Vec<String>,
    },
    /// フォルダを作る。
    Mkdir {
        /// 作成するリモートパス。
        path: String,
    },
    /// 名前を変える、または別のフォルダへ移す。
    Mv {
        /// 移動元のリモートパス。
        from: String,
        /// 移動先。フォルダのパス（末尾 `/` か既存ディレクトリ）ならその中へ、
        /// それ以外は新しい名前として扱う。
        to: String,
    },
    /// 複製する（元はそのまま残る）。
    Cp {
        /// 複製元のリモートパス。
        from: String,
        /// 複製先。`mv` と同じ規則（末尾 `/` か既存ディレクトリならその中へ）。
        to: String,
    },
    /// ドライブとしてマウントする。
    Mount {
        /// マウント先。Windows はドライブレター（例: `T:`）、
        /// Linux / macOS はディレクトリのパス（例: `~/tbx`）。
        target: String,
        /// バックエンド。
        #[arg(long, value_enum, default_value_t = MountMode::Auto)]
        mode: MountMode,
        /// WebDAV の待受ポート。
        #[arg(long, default_value_t = 8765)]
        port: u16,
        /// 暗号化してマウントする（rclone crypt 互換）。既定は無効。
        #[arg(long)]
        crypt: bool,
    },
    /// 暗号化の設定を確認・初期化する（rclone crypt 互換）。
    Crypt {
        #[command(subcommand)]
        action: CryptAction,
    },
    /// PC 起動時の自動マウントを設定する。
    Autostart {
        #[command(subcommand)]
        action: AutostartAction,
    },
    /// 既存のファイルを暗号化形式へ移す。
    CryptMigrate {
        /// 対象のディレクトリ（`/` 始まり）。
        #[arg(default_value = "/")]
        path: String,
        /// 実際に移動する（省略時は下見だけ）。
        #[arg(long)]
        apply: bool,
        /// 移動後に元を削除する（`--apply` と併用）。
        #[arg(long)]
        delete_source: bool,
    },
    /// 対話画面（TUI）を開く。
    Tui,
    /// 環境と接続を診断する。
    Doctor,
    /// 未完了の転送を表示する（`--forget` / `--clear` で記録を捨てられる）。
    Transfers {
        /// 指定した ID の記録を消す（サーバ上の未完了転送は消えない）。
        #[arg(long, value_name = "ID")]
        forget: Vec<i64>,
        /// 未完了の記録をすべて消す（`--yes` と併用）。
        #[arg(long, conflicts_with = "forget")]
        clear: bool,
        /// 確認を省略する（`--clear` と併用）。
        #[arg(long, requires = "clear")]
        yes: bool,
    },
}

#[derive(Subcommand, Debug)]
enum AutostartAction {
    /// 現在の状態を表示する。
    Status,
    /// 自動マウントを有効にする。
    Enable {
        /// マウント先（Windows はドライブレター、Unix はディレクトリ）。
        #[arg(long)]
        target: Option<String>,
        /// 暗号化してマウントする（`--crypt` を登録内容へ含める）。
        #[arg(long)]
        crypt: bool,
    },
    /// 自動マウントを無効にする。
    Disable,
}

#[derive(Subcommand, Debug)]
enum CryptAction {
    /// 現在の設定を表示する（秘密は出さない）。
    Status,
    /// 暗号化を初期化する。パスワードと salt を資格情報ストアへ保存する。
    Setup {
        /// パスワードを対話で入力する。
        #[arg(long)]
        interactive: bool,
        /// 平文のパスワード（シェルの履歴に残るため非推奨）。
        #[arg(long)]
        password: Option<String>,
        /// salt（`password2`）。省略時は rclone と同じ既定 salt を使う。
        #[arg(long)]
        salt: Option<String>,
        /// 確認なしで有効化する。
        #[arg(long)]
        yes: bool,
    },
    /// 暗号化を無効にする（保存済みのデータはそのまま残る）。
    Disable {
        #[arg(long)]
        yes: bool,
        /// 保存済みのパスワードも削除する（以後この鍵では復号できなくなる）。
        #[arg(long)]
        purge: bool,
    },
}

#[derive(Subcommand, Debug)]
enum TrashAction {
    /// ゴミ箱の中身を表示する。
    List {
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 100)]
        num: u32,
    },
    /// ゴミ箱から復元する。
    Restore {
        /// `fs_id` を複数指定できる。
        ids: Vec<String>,
    },
    /// ゴミ箱から完全削除する。
    Delete {
        ids: Vec<String>,
    },
    /// ゴミ箱を空にする（取り消し不可）。
    Clear {
        /// 確認を省略する。
        #[arg(long)]
        yes: bool,
    },
}

/// 一覧の並び順。
///
/// サーバは `order` をそのまま受け取る。`NAME` のような大文字や未知の値は
/// `errno 2`（「ファイルが見つかりません」）になり、原因が分かりにくい。
/// 取り得る値を引数解析の段階で絞る。
#[derive(Copy, Clone, Debug, ValueEnum)]
enum ListOrder {
    /// 名前順。
    Name,
    /// 更新時刻順。
    Time,
    /// サイズ順。
    Size,
}

impl ListOrder {
    /// API に渡す値。
    fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Time => "time",
            Self::Size => "size",
        }
    }
}


#[derive(Copy, Clone, Debug, ValueEnum)]
enum MountMode {
    /// その OS で最も自然な方式を選ぶ（Windows は WinFsp、Unix は FUSE）。
    Auto,
    /// WinFsp を使う（Windows のみ）。
    Winfsp,
    /// FUSE を使う（Linux / macOS のみ）。
    Fuse,
    /// WebDAV を使う（全 OS）。
    Webdav,
}

fn main() -> Result<()> {
    // 引数の解析だけは自分で行う。`Cli::parse()` は誤った引数で
    // 標準エラーへ英文を出して `exit(2)` するため、`--json` の約束
    // （標準出力に JSON だけ）を満たせない。
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // `--help` / `--version` は clap の正常系。そのまま表示して終わる。
            if matches!(
                e.kind(),
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion
            ) {
                let _ = e.print();
                return Ok(());
            }
            if wants_json(&std::env::args().collect::<Vec<_>>()) {
                let payload = serde_json::json!({ "error": e.to_string().trim_end() });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                let _ = e.print();
            }
            std::process::exit(2);
        }
    };
    let json = cli.json;

    if let Some(home) = &cli.home {
        std::env::set_var("TBX_HOME", home);
    }

    // アカウント名を 1 回だけ解決し、以降は環境変数から読む。下位モジュールが
    // 独自に解釈しないよう、決定はここで閉じる。
    let home = terabox_core::config::tbx_home();
    let account = match accounts::resolve(&home, cli.account.as_deref()) {
        Ok(a) => a,
        Err(e) => {
            let err = anyhow!(e);
            if json {
                println!("{}", error_json(&err));
            }
            return Err(err);
        }
    };
    std::env::set_var("TBX_ACCOUNT", &account);

    let filter = if cli.verbose {
        "tbx=debug,terabox_core=debug,terabox_mount=debug"
    } else {
        "tbx=warn,terabox_core=warn"
    };
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .without_time()
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("非同期ランタイムを作れませんでした")?;

    runtime.block_on(run(cli))
}

/// コマンドライン引数に `--json` が含まれるか（引数解析に失敗したとき用）。
///
/// 解析が失敗した時点では `Cli` が無いため、生の引数を見るしかない。
/// `--json` はグローバル指定なので、位置を問わず効く。
fn wants_json(args: &[String]) -> bool {
    args.iter()
        .any(|a| a == "--json" || a == "--json=true" || a == "--json=1")
}

/// `--json` 指定時にエラーを機械可読な形で出す。
///
/// `--json` の約束は「標準出力に JSON だけを出す」なので、失敗時も
/// `Error: ...` ではなく JSON を出す。終了コードは非 0 のまま。
fn error_json(err: &anyhow::Error) -> String {
    // 成功時の JSON は素のオブジェクト（`ok` を持たない）なので、失敗も
    // 同じ形にして `error` の有無だけで判別できるようにする。
    let payload = serde_json::json!({
        "error": format!("{err:#}"),
    });
    serde_json::to_string_pretty(&payload).unwrap_or_else(|_| {
        // シリアライズできないのは異常事態。最低限の形で出す。
        "{\"error\": \"エラーを JSON にできませんでした\"}".to_string()
    })
}

async fn run(cli: Cli) -> Result<()> {
    let json = cli.json;
    // `--json` のときは、失敗も JSON で返す。`run_inner` に本体を任せ、
    // ここでエラーを包み直す。
    match run_inner(cli).await {
        Ok(()) => Ok(()),
        Err(err) if json => {
            println!("{}", error_json(&err));
            Err(err)
        }
        Err(err) => Err(err),
    }
}

async fn run_inner(cli: Cli) -> Result<()> {
    let json = cli.json;
    match cli.command {
        Command::Login {
            paste,
            ndus_stdin,
            ndus_file,
            email,
            password_stdin,
            name,
            store,
        } => {
            cmd_login(
                LoginOptions {
                    paste,
                    ndus_stdin,
                    ndus_file,
                    email,
                    password_stdin,
                    name,
                    store,
                },
                json,
            )
            .await
        }
        Command::Logout { name, all } => cmd_logout(name, all, json),
        Command::Accounts => cmd_accounts(json),
        Command::Use { name } => cmd_use(&name, json),
        Command::Whoami => cmd_whoami(json).await,
        Command::Ls {
            path,
            order,
            desc,
            num,
            long,
        } => cmd_ls(&path, order.as_str(), desc, num, long, json).await,
        Command::Quota => cmd_quota(json).await,
        Command::Get {
            path,
            output,
            name,
            conn,
            restart,
            jobs,
        } => cmd_get(&path, output, name, conn, restart, jobs, json).await,
        Command::Put { local, remote, name } => cmd_put(local, &remote, name, json).await,
        Command::Share { url, save, dest } => cmd_share(&url, save, &dest, json).await,
        Command::Play {
            path,
            player,
            print_url,
        } => cmd_play(&path, player, print_url, json).await,
        Command::Trash { action } => cmd_trash(action, json).await,
        Command::Rm { paths } => cmd_rm(&paths, json).await,
        Command::Mkdir { path } => cmd_mkdir(&path, json).await,
        Command::Mv { from, to } => cmd_mv(&from, &to, json).await,
        Command::Cp { from, to } => cmd_cp(&from, &to, json).await,
        Command::Mount {
            target,
            mode,
            port,
            crypt,
        } => cmd_mount(&target, mode, port, crypt).await,
        Command::Crypt { action } => cmd_crypt(action, json).await,
        Command::Autostart { action } => cmd_autostart(action, json).await,
        Command::CryptMigrate {
            path,
            apply,
            delete_source,
        } => cmd_crypt_migrate(&path, apply, delete_source, json).await,
        Command::Tui => cmd_tui().await,
        Command::Doctor => cmd_doctor(json).await,
        Command::Transfers { forget, clear, yes } => {
            cmd_transfers(json, &forget, clear, yes)
        }
    }
}

fn config() -> Result<Config> {
    Config::load().map_err(|e| anyhow!(e))
}

/// 現在のアカウント名（`main` が解決済み）。
fn account_name() -> String {
    terabox_core::config::account_name()
}

fn load_session() -> Result<Session> {
    let home = terabox_core::config::tbx_home();
    let account = account_name();
    // 旧版の 1 件だけのセッションを、初回だけ `default` へ移す。
    migrate_legacy_once(&home, &account)?;
    let kind = secret::detect_kind(&home, &account);
    match secret::load(&home, &account, kind) {
        Ok(Some(s)) => {
            // 索引に載っていなければ載せる。移行の途中で落ちた場合や、
            // 索引だけ消えた場合に `accounts` が空のままになるのを防ぐ。
            ensure_indexed(&home, &account, s.uk.clone())?;
            Ok(s)
        }
        Ok(None) => bail!(
            "アカウント {account} の保存済みセッションがありません。`tbx login --name {account}` を実行してください。"
        ),
        Err(e) => bail!("{e}"),
    }
}

/// 索引に載っていなければ載せる（既にあれば触らない）。
fn ensure_indexed(
    home: &std::path::Path,
    account: &str,
    uk: Option<String>,
) -> Result<()> {
    let mut index = accounts::load(home).map_err(|e| anyhow!(e))?;
    if index.find(account).is_some() {
        return Ok(());
    }
    index.upsert(account, uk, chrono::Utc::now().timestamp());
    if index.current.is_empty() {
        index.current = account.to_string();
    }
    accounts::save(home, &index).map_err(|e| anyhow!(e))
}

/// 旧版の `session` エントリを `default` へ移す。
///
/// 新しいスロットへの保存が成功した後にだけ旧エントリを消す。失敗したら旧を
/// 残す（移行の途中でセッションを失わない）。2 回目以降は旧が無いので何もしない。
fn migrate_legacy_once(home: &std::path::Path, account: &str) -> Result<()> {
    if !account_matches_legacy(account) {
        return Ok(());
    }
    if !secret::has_legacy() {
        return Ok(());
    }
    // 既に新しいスロットがあるなら移行済み。旧だけ消す。
    if secret::load(home, account, secret::detect_kind(home, account)).ok().flatten().is_some() {
        let _ = secret::delete_legacy();
        return Ok(());
    }
    let legacy = match secret::load_legacy() {
        Ok(Some(s)) => s,
        Ok(None) => return Ok(()),
        Err(_) => return Ok(()),
    };
    match secret::save(home, account, secret::StoreKind::Keyring, &legacy) {
        Ok(()) => {
            let _ = secret::delete_legacy();
            // 索引にも載せる。載せないと `tbx accounts` に出てこない。
            let mut index = accounts::load(home).map_err(|e| anyhow!(e))?;
            index.upsert(account, legacy.uk.clone(), chrono::Utc::now().timestamp());
            if index.current.is_empty() {
                index.current = account.to_string();
            }
            accounts::save(home, &index).map_err(|e| anyhow!(e))?;
            eprintln!("旧形式のセッションをアカウント {account} として引き継ぎました。");
        }
        Err(e) => {
            eprintln!("旧形式のセッションを引き継げませんでした（旧はそのまま残します）: {e}");
        }
    }
    Ok(())
}

/// 移行の対象になるのは既定名のときだけ。他の名前へ勝手に配らない。
fn account_matches_legacy(account: &str) -> bool {
    account == accounts::DEFAULT_NAME
}

async fn api() -> Result<ApiClient> {
    let session = load_session()?;
    let cfg = config()?;
    ApiClient::with_base(session, cfg.base_url).map_err(|e| anyhow!(e))
}

fn map_session_error(e: TbxError) -> anyhow::Error {
    match e {
        TbxError::Api(ref err) if err.is_not_logged_in() => {
            anyhow!("セッションが失効しています。`tbx login` で再ログインしてください。")
        }
        // `TbxError::Api` は `ApiError` を source に持つため、`anyhow!(other)` だと
        // 同じ文言が「Caused by」として二重に出る。文言を 1 回だけ出す。
        TbxError::Api(err) => anyhow!("{err}"),
        other => anyhow!(other),
    }
}

// ---- 各コマンド ----

struct LoginOptions {
    paste: bool,
    ndus_stdin: bool,
    ndus_file: Option<PathBuf>,
    email: Option<String>,
    password_stdin: bool,
    name: Option<String>,
    store: Option<String>,
}

/// 標準入力やファイルから受け付ける `ndus` 入力の上限（64 KiB）。
const MAX_NDUS_INPUT_BYTES: usize = 64 * 1024;

/// 標準入力から読むパスワードの上限（8 KiB）。
const MAX_PASSWORD_INPUT_BYTES: usize = 8 * 1024;

async fn cmd_login(opts: LoginOptions, json: bool) -> Result<()> {
    let home = terabox_core::config::tbx_home();
    let target = match opts.name {
        Some(n) => {
            accounts::validate_name(&n).map_err(|e| anyhow!(e))?;
            n
        }
        None => account_name(),
    };
    let pref = match opts.store {
        Some(s) => secret::StorePreference::parse(&s).map_err(|e| anyhow!(e))?,
        None => secret::StorePreference::Auto,
    };

    let session = if let Some(email) = &opts.email {
        let password = if opts.password_stdin {
            read_password_from_stdin()?
        } else {
            bail!(
                "`--email` を使うときは `--password-stdin` も指定してください。\
                 パスワードを引数で渡す経路は用意していません（履歴・ps から読めるため）。"
            )
        };
        login::login_with_password(email, &password)
            .await
            .map_err(|e| anyhow!("{e}"))?
    } else if opts.ndus_stdin {
        let ndus = read_ndus_from_stdin()?;
        login::login_with_paste(ndus, env_js_token())
            .await
            .map_err(|e| anyhow!("{e}"))?
    } else if let Some(path) = opts.ndus_file {
        let ndus = read_ndus_from_file(&path)?;
        login::login_with_paste(ndus, env_js_token())
            .await
            .map_err(|e| anyhow!("{e}"))?
    } else if opts.paste {
        if let Some(env_ndus) = non_empty_env("TBX_NDUS") {
            login::login_with_paste(env_ndus, env_js_token())
                .await
                .map_err(|e| anyhow!("{e}"))?
        } else {
            use std::io::IsTerminal;
            if !std::io::stdin().is_terminal() {
                bail!(
                    "標準入力が対話端末（TTY）ではありません。\n\
                     非対話環境では次のいずれかを指定してください:\n\
                       - `tbx login --paste --ndus-stdin`（標準入力パイプから取り込み）\n\
                       - `tbx login --paste --ndus-file <path>`（ファイルから取り込み）\n\
                       - `TBX_NDUS=... tbx login --paste`（環境変数から取り込み）\n\
                     なお、引数なしの `tbx login` は QR コードを端末に表示するだけで、\n\
                     GUI もブラウザも要りません（スマホの TeraBox アプリで読み取って承認します）。"
                );
            }
            paste_login_interactive().await?
        }
    } else {
        // 既定は QR ログイン。QR は端末に表示するだけで、GUI は不要。
        login::login_with_qr(json)
            .await
            .map_err(|e| anyhow!("{e}"))?
    };

    let outcome = match secret::save_with_preference(&home, &target, pref, &session) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("警告: {e}");
            eprintln!("このセッションは保存されていません。次の実行では再ログインが必要です。");
            bail!("アカウント {target} を保存できませんでした");
        }
    };

    if outcome.fell_back {
        let path = secret::secret_file(&home, &target);
        let reason = outcome
            .fallback_reason
            .as_deref()
            .unwrap_or("OS 資格情報ストアが利用できません");
        eprintln!("注意: {reason}。");
        eprintln!(
            "注意: セッションをファイル（0600 権限）へ自動フォールバック保存しました: {}",
            path.display()
        );
    }

    // 索引を更新する。保存に成功した後だけ載せる（載せたのに読めない状態を作らない）。
    let mut index = accounts::load(&home).map_err(|e| anyhow!(e))?;
    let was_new = index.upsert(&target, session.uk.clone(), chrono::Utc::now().timestamp());
    if index.current.is_empty() {
        index.current = target.clone();
    }
    accounts::save(&home, &index).map_err(|e| anyhow!(e))?;

    if json {
        println!(
            "{}",
            serde_json::json!({
                "logged_in": true,
                "name": target,
                "server_account": session.account_label(),
                "can_write": session.can_write(),
                "store": outcome.kind.label(),
                "store_fallback": outcome.fell_back,
                "new": was_new,
            })
        );
    } else {
        if was_new {
            println!("アカウント {target} を追加しました（{}）", session.account_label());
        } else {
            println!(
                "アカウント {target} のセッションを更新しました（{}）",
                session.account_label()
            );
        }
        println!("保存先: {}", outcome.kind.label());
        if !session.can_write() {
            println!(
                "注意: 書き込み用トークン（bdstoken）が取得できていません。アップロードや削除は失敗します。"
            );
        }
    }
    Ok(())
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_js_token() -> Option<String> {
    non_empty_env("TBX_JS_TOKEN")
}

fn read_ndus_from_stdin() -> Result<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::io::stdin()
        .take((MAX_NDUS_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .context("標準入力から ndus を読めませんでした")?;
    if buf.len() > MAX_NDUS_INPUT_BYTES {
        bail!("標準入力のサイズが上限（64 KiB）を超えています");
    }
    let text = String::from_utf8(buf).map_err(|_| anyhow!("標準入力が UTF-8 ではありません"))?;
    login::normalize_ndus_input(&text).map_err(|e| anyhow!("{e}"))
}

/// 標準入力からパスワードを 1 行読む。
///
/// 前後の改行・空白だけを落とす（パスワードの内部の空白は保つ）。値を
/// エラー文・ログに出さない。
fn read_password_from_stdin() -> Result<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::io::stdin()
        .take((MAX_PASSWORD_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .context("標準入力からパスワードを読めませんでした")?;
    if buf.len() > MAX_PASSWORD_INPUT_BYTES {
        bail!("標準入力のサイズが上限（8 KiB）を超えています");
    }
    let text = String::from_utf8(buf).map_err(|_| anyhow!("標準入力が UTF-8 ではありません"))?;
    let trimmed = text.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        bail!("パスワードが空です");
    }
    Ok(trimmed.to_string())
}

fn read_ndus_from_file(path: &std::path::Path) -> Result<String> {
    let meta = std::fs::metadata(path)
        .with_context(|| format!("{} を開けませんでした", path.display()))?;
    if meta.len() > MAX_NDUS_INPUT_BYTES as u64 {
        bail!("{} のサイズが上限（64 KiB）を超えています", path.display());
    }
    if let Err(warn) = secret::check_permissions(path) {
        eprintln!("注意: {warn}");
    }
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("{} を読めませんでした", path.display()))?;
    login::normalize_ndus_input(&text).map_err(|e| anyhow!("{e}"))
}

async fn paste_login_interactive() -> Result<Session> {
    println!("`--paste` は ndus を手で渡す経路です。端末に QR を出して承認するだけなら `tbx login` が使えます。");
    println!(
        "手元のブラウザで https://www.terabox.com/main にログインし、開発者ツールで Cookie を確認してください。"
    );
    println!("  1. F12 を押して「アプリケーション」→「Cookie」→ https://www.terabox.com");
    println!("  2. 名前が `ndus` の値をコピー");
    println!();
    let ndus = rpassword::prompt_password("ndus を貼り付けて Enter（画面には表示されません）: ")
        .context("入力を受け取れませんでした")?;
    if ndus.trim().is_empty() {
        bail!("ndus が空です");
    }
    let js_token = rpassword::prompt_password(
        "jsToken を貼り付けて Enter（空でも可・その場合は自動取得します）: ",
    )
    .unwrap_or_default();
    let token = if js_token.trim().is_empty() {
        None
    } else {
        Some(js_token)
    };
    login::login_with_paste(ndus, token)
        .await
        .map_err(|e| anyhow!("{e}"))
}

fn cmd_logout(name: Option<String>, all: bool, json: bool) -> Result<()> {
    let home = terabox_core::config::tbx_home();
    let mut index = accounts::load(&home).map_err(|e| anyhow!(e))?;

    if all {
        let names: Vec<String> = index.accounts.iter().map(|a| a.name.clone()).collect();
        if names.is_empty() {
            if json {
                println!("{}", serde_json::json!({"logged_out": false, "reason": "no account"}));
            } else {
                println!("登録済みのアカウントはありません。");
            }
            return Ok(());
        }
        let mut removed = Vec::new();
        for entry_name in &names {
            let kind = secret::detect_kind(&home, entry_name);
            match secret::delete(&home, entry_name, kind) {
                Ok(true) => removed.push(entry_name.clone()),
                Ok(false) => {}
                Err(e) => eprintln!("アカウント {entry_name} を消せませんでした: {e}"),
            }
            index.remove(entry_name);
        }
        index.current.clear();
        accounts::save(&home, &index).map_err(|e| anyhow!(e))?;
        if json {
            println!("{}", serde_json::json!({"logged_out": true, "removed": removed}));
        } else {
            println!("{} 件のアカウントを削除しました。", removed.len());
        }
        return Ok(());
    }

    let target = match name {
        Some(n) => {
            accounts::validate_name(&n).map_err(|e| anyhow!(e))?;
            n
        }
        None => account_name(),
    };
    let kind = secret::detect_kind(&home, &target);
    let deleted = secret::delete(&home, &target, kind).map_err(|e| anyhow!(e))?;
    let removed_from_index = index.remove(&target);
    accounts::save(&home, &index).map_err(|e| anyhow!(e))?;

    if json {
        println!(
            "{}",
            serde_json::json!({
                "logged_out": deleted || removed_from_index,
                "name": target,
                "current": index.current,
            })
        );
    } else if deleted || removed_from_index {
        println!("アカウント {target} を削除しました。");
        if !index.current.is_empty() {
            println!("既定は {} に移りました。", index.current);
        }
    } else {
        println!("アカウント {target} は登録されていませんでした。");
    }
    Ok(())
}

fn cmd_accounts(json: bool) -> Result<()> {
    let home = terabox_core::config::tbx_home();
    let index = accounts::load(&home).map_err(|e| anyhow!(e))?;

    if json {
        println!("{}", serde_json::to_string_pretty(&index)?);
        return Ok(());
    }

    if index.accounts.is_empty() {
        println!("登録済みのアカウントはありません。`tbx login --name <名前>` で追加してください。");
        return Ok(());
    }
    let active = account_name();
    // `{:<16}` は文字数で埋めるため、全角を含む列はずれる。表示幅で揃える。
    println!(
        "{} {} {} {}",
        format::pad_display("", 4),
        format::pad_display("名前", 16),
        format::pad_display("uk", 16),
        "登録時刻"
    );
    for entry in &index.accounts {
        let marks = [
            if entry.name == index.current { "*" } else { " " },
            if entry.name == active { ">" } else { " " },
        ]
        .concat();
        let when = chrono::DateTime::from_timestamp(entry.added_at, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{} {} {} {}",
            format::pad_display(&marks, 4),
            format::pad_display(&entry.name, 16),
            format::pad_display(entry.uk.as_deref().unwrap_or("-"), 16),
            when
        );
    }
    println!();
    println!("* = 既定 / > = このコマンドで使用中");
    Ok(())
}

fn cmd_use(name: &str, json: bool) -> Result<()> {
    let home = terabox_core::config::tbx_home();
    let mut index = accounts::load(&home).map_err(|e| anyhow!(e))?;
    index.set_current(name).map_err(|e| anyhow!(e))?;
    accounts::save(&home, &index).map_err(|e| anyhow!(e))?;
    if json {
        println!("{}", serde_json::json!({"current": index.current}));
    } else {
        println!("既定のアカウントを {name} にしました。");
    }
    Ok(())
}

async fn cmd_whoami(json: bool) -> Result<()> {
    let client = api().await?;
    let session = client.session().await;
    let quota = client.quota().await.map_err(map_session_error)?;

    if json {
        println!(
            "{}",
            serde_json::json!({
                "account": session.account_label(),
                "can_write": session.can_write(),
                "quota": quota,
            })
        );
    } else {
        println!("アカウント: {}", session.account_label());
        println!(
            "書き込み権限: {}",
            if session.can_write() { "あり" } else { "なし" }
        );
        println!();
        print!("{}", format::quota_block(&quota));
    }
    Ok(())
}

async fn cmd_ls(
    path: &str,
    order: &str,
    desc: bool,
    num: u32,
    long: bool,
    json: bool,
) -> Result<()> {
    let client = api().await?;
    let normalized = terabox_core::vfs::normalize_path(path);

    // ファイルを指定された場合、`/api/list` は空配列を返す（エラーにならない）。
    // そのまま「空です」と出すと「フォルダがあるのに中身が無い」と誤解される。
    // 親を一覧して `isdir` を確かめ、ファイルなら 1 行だけ出す。
    if normalized != "/" {
        if let Ok(Some(entry)) = client.entry_kind(&normalized).await {
            if !entry.isdir {
                if json {
                    println!("{}", serde_json::to_string_pretty(&vec![entry])?);
                } else if long {
                    println!("{}", format::entry_line(&entry));
                    println!();
                    println!("1 件");
                } else {
                    println!("{}", entry.display_name());
                    println!();
                    println!("1 件");
                }
                return Ok(());
            }
        }
    }

    let resp = client
        .list(&normalized, 1, num, order, desc)
        .await
        .map_err(map_session_error)?;

    if json {
        println!("{}", serde_json::to_string_pretty(&resp.list)?);
        return Ok(());
    }

    if resp.list.is_empty() {
        println!("{normalized} は空です。");
        return Ok(());
    }
    for entry in &resp.list {
        if long {
            println!("{}", format::entry_line(entry));
        } else {
            println!("{}", entry.display_name());
        }
    }
    println!();
    // 打ち切りを見せないと「これで全部」と誤解される。サーバが続きを
    // 示唆するフィールド（`has_more` / `cursor`）は返らない（実測: どちらも null）。
    // ちょうど `--num` 件返っただけでは「打ち切り」と「たまたま同数」を
    // 区別できない。1 件多く要求して確かめる（追加の往復は 1 回だけ）。
    let has_more = if resp.list.len() >= num as usize {
        client
            .list(&normalized, 1, num.saturating_add(1), order, desc)
            .await
            .map(|r| r.list.len() > num as usize)
            .unwrap_or(false)
    } else {
        false
    };
    // ちょうど `--num` 件返っただけでは「打ち切り」と「たまたま同数」を
    if has_more {
        println!(
            "{} 件（続きがあります。`--num` を大きくすると多く表示します）",
            resp.list.len()
        );
    } else {
        println!("{} 件", resp.list.len());
    }
    Ok(())
}

async fn cmd_quota(json: bool) -> Result<()> {
    let client = api().await?;
    let quota = client.quota().await.map_err(map_session_error)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&quota)?);
    } else {
        print!("{}", format::quota_block(&quota));
    }
    Ok(())
}

async fn cmd_get(
    path: &str,
    output: Option<PathBuf>,
    name: Option<String>,
    conn: Option<u8>,
    restart: bool,
    jobs: u8,
    json: bool,
) -> Result<()> {
    let client = api().await?;
    let cfg = config()?;
    let normalized = terabox_core::vfs::normalize_path(path);

    // `/` は親を持たないため「親の一覧に載っているか」で判定できない。
    // ルート直下をまとめて取得したい場合に備え、フォルダとして扱う。
    if normalized == "/" {
        if name.is_some() {
            bail!("`/` に `--name` は使えません。`--output` で保存先を指定してください。");
        }
        let dest_root = output.unwrap_or_else(|| cfg.download_dir.clone());
        return download_folder(
            &client,
            "/",
            &dest_root,
            conn,
            restart,
            usize::from(jobs),
            json,
        )
        .await;
    }

    // 指定がフォルダなら一括取得へ回す。判定は「親の一覧に載っているか」で行う。
    let target_name = name
        .clone()
        .unwrap_or_else(|| terabox_core::vfs::base_name(&normalized));
    let parent = terabox_core::vfs::parent_path(&normalized);
    let entries = client
        .list(&parent, 1, 1000, "name", false)
        .await
        .map_err(map_session_error)?;
    let found = entries
        .list
        .iter()
        .find(|e| e.display_name() == target_name)
        .cloned();

    if let Some(entry) = &found {
        if entry.isdir {
            if name.is_some() {
                bail!("フォルダに `--name` は使えません。`--output` で保存先を指定してください。");
            }
            let dest_root = output.unwrap_or_else(|| {
                cfg.download_dir
                    .join(terabox_core::vfs::base_name(&normalized))
            });
            return download_folder(
                &client,
                &normalized,
                &dest_root,
                conn,
                restart,
                usize::from(jobs),
                json,
            )
            .await;
        }
    }

    let file_name = if target_name.is_empty() {
        bail!("ダウンロードするファイル名を決められません。`--name` で指定してください。");
    } else {
        target_name
    };
    // `--name` はファイル名だけを受ける。`../` や `/` を混ぜると `-o` の外へ
    // 書けてしまう（実測: `--name ../escaped.txt` で保存先の外に作られた）。
    ensure_local_name(&file_name)?;

    let meta = found;

    let dest_dir = output.unwrap_or(cfg.download_dir.clone());
    // `-o` は保存先ディレクトリ。既存ファイルを渡すと `create_dir_all` が
    // OS の生エラー（Windows なら os error 183）で落ちる。何を直せばよいかを
    // 示すため、先に確かめる。
    if dest_dir.is_file() {
        bail!(
            "`-o` には保存先ディレクトリを指定してください（{} はファイルです）。\
             ファイル名を変えたいときは `--name` を使ってください。",
            dest_dir.display()
        );
    }
    std::fs::create_dir_all(&dest_dir)
        .with_context(|| format!("保存先 {} を作れませんでした", dest_dir.display()))?;
    let local_path = dest_dir.join(&file_name);

    if restart && local_path.exists() {
        std::fs::remove_file(&local_path)
            .with_context(|| format!("既存ファイル {} を消せませんでした", local_path.display()))?;
    }

    // 単一ファイル上限の事前判定。上限が取れている場合だけ止める。
    if let Ok(q) = client.quota().await {
        if let (Some(limit), Some(entry)) = (q.max_file_size_bytes, &meta) {
            if entry.size > limit {
                bail!(
                    "このファイルは {} で、アカウントの単一ファイル上限 {} を超えています。転送を開始しません。",
                    format::bytes(entry.size),
                    format::bytes(limit)
                );
            }
        }
    }

    let dlink = client.dlink(&normalized).await.map_err(map_session_error)?;
    let session = client.session().await;
    let downloader = Downloader::new(&session).map_err(|e| anyhow!(e))?;
    let mut ledger = Ledger::open(&terabox_core::config::ledger_path()).map_err(|e| anyhow!(e))?;

    let req = DownloadRequest {
        remote_path: normalized.clone(),
        fs_id: meta.as_ref().map(|e| e.fs_id.clone()).unwrap_or_default(),
        local_path: local_path.clone(),
        expected_size: meta.as_ref().map(|e| e.size),
        connections: conn.unwrap_or(cfg.connections),
        part_size: cfg.part_size_bytes(),
    };

    let outcome = downloader
        .download(&dlink, &req, &mut ledger, |p| match p {
            // バー（`\r` 上書き）と同居するため、Note の前に改行を入れて
            // 前のバーを確定させる。改行が無いと「接続 0 本1 分割・…」の
            // ように 2 つの文言がつながって出る（実測）。
            Progress::Note(text) => eprintln!("\n{text}"),
            other => eprint!("\r{}", format::progress_line(&other)),
        })
        .await;
    eprintln!();

    let done = outcome.map_err(|e| anyhow!(e))?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "local_path": done.local_path.display().to_string(),
                "bytes": done.bytes,
                "resumed_from": done.resumed_from,
            })
        );
    } else {
        println!(
            "保存しました: {}（{}）",
            done.local_path.display(),
            format::bytes(done.bytes)
        );
        if done.resumed_from > 0 {
            println!(
                "前回の続きから {} を再利用しました。",
                format::bytes(done.resumed_from)
            );
        }
    }
    Ok(())
}

/// フォルダを再帰的に辿り、配下のファイルをすべて落とす。
async fn download_folder(
    client: &ApiClient,
    root: &str,
    dest_root: &std::path::Path,
    conn: Option<u8>,
    restart: bool,
    jobs: usize,
    json: bool,
) -> Result<()> {
    let cfg = config()?;
    // `-o` は保存先ディレクトリ。既存のファイルを渡すと `create_dir_all` が
    // OS の生エラー（Windows なら os error 183）で落ちる。何を直せばよいかを
    // 先に示す（単一ファイルの取得と同じ扱い）。
    if dest_root.is_file() {
        bail!(
            "`-o` には保存先ディレクトリを指定してください（{} はファイルです）。",
            dest_root.display()
        );
    }
    let mut plan = walk::Plan::default();

    // 幅優先で辿る。1 ディレクトリ 1000 件ずつページを送る。
    let mut queue: Vec<Vec<String>> = vec![Vec::new()];
    while let Some(current) = queue.pop() {
        let remote = if current.is_empty() {
            root.to_string()
        } else {
            format!("{}/{}", root.trim_end_matches('/'), current.join("/"))
        };
        let mut page = 1;
        loop {
            let resp = client
                .list(&remote, page, 1000, "name", false)
                .await
                .map_err(map_session_error)?;
            if resp.list.is_empty() {
                break;
            }
            walk::extend(&mut plan, &current, &resp.list);
            // 続きの有無は `has_more` では分からない（実測: 常に欠落）。空のページが
            // 返るまで番号を進める。短いページで打ち切ると、サーバが要求より小さい
            // ページを返したときに一覧が途中で切れるため、ここでは打ち切らない。
            page += 1;
        }
        // 子ディレクトリを積む（深さ優先で回るが、並べ替えで順序を直す）。
        for dir in &plan.dirs {
            if dir.relative_dirs.len() == current.len() + 1
                && dir.relative_dirs[..current.len()] == current[..]
            {
                queue.push(dir.relative_dirs.clone());
            }
        }
    }
    walk::sort(&mut plan);

    if plan.files.is_empty() && plan.dirs.is_empty() {
        // `--json` では人間向けの文を出さない（呼び出し側が JSON を読めなくなる）。
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "root": root,
                    "dest": dest_root.display().to_string(),
                    "files": 0,
                    "saved": 0,
                    "failed": [],
                })
            );
        } else {
            println!("{root} は空です。");
        }
        return Ok(());
    }

    for dir in &plan.dirs {
        let mut path = dest_root.to_path_buf();
        for part in &dir.relative_dirs {
            path.push(part);
        }
        std::fs::create_dir_all(&path)
            .with_context(|| format!("{} を作れませんでした", path.display()))?;
    }

    let total = plan.files.len();
    // `--json` の標準出力は JSON だけにする（前口上を混ぜると読めなくなる）。
    let announce = format!(
        "{} 件のファイルを {} へ取得します（同時 {} 件）。",
        total,
        dest_root.display(),
        jobs
    );
    if json {
        eprintln!("{announce}");
    } else {
        println!("{announce}");
    }

    let session = client.session().await;
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(jobs));
    let mut tasks = tokio::task::JoinSet::new();
    let mut failed: Vec<String> = Vec::new();
    let mut saved: Vec<(PathBuf, u64)> = Vec::new();

    for file in &plan.files {
        let permit = semaphore.clone().acquire_owned().await?;
        let client = client.clone();
        let session = session.clone();
        let cfg_conn = conn.unwrap_or(cfg.connections);
        let part_size = cfg.part_size_bytes();
        let dest = {
            let mut p = dest_root.to_path_buf();
            for part in &file.relative_dirs {
                p.push(part);
            }
            p
        };
        let file = file.clone();
        let restart = restart;
        tasks.spawn(async move {
            let _permit = permit;
            if let Err(e) = std::fs::create_dir_all(&dest) {
                return Err(format!("{} を作れませんでした: {e}", dest.display()));
            }
            let local = dest.join(&file.file_name);
            if restart && local.exists() {
                let _ = std::fs::remove_file(&local);
            }
            let dlink = client
                .dlink(&file.remote_path)
                .await
                .map_err(|e| format!("{}: {e}", file.remote_path))?;
            let downloader =
                Downloader::new(&session).map_err(|e| format!("転送を初期化できません: {e}"))?;
            let mut ledger = Ledger::open(&terabox_core::config::ledger_path())
                .map_err(|e| format!("台帳を開けません: {e}"))?;
            let req = DownloadRequest {
                remote_path: file.remote_path.clone(),
                fs_id: file.fs_id.clone(),
                local_path: local.clone(),
                expected_size: Some(file.size),
                connections: cfg_conn,
                part_size,
            };
            let done = downloader
                .download(&dlink, &req, &mut ledger, |_| {})
                .await
                .map_err(|e| format!("{}: {e}", file.remote_path))?;
            Ok((done.local_path, done.bytes))
        });
        while let Some(joined) = tasks.try_join_next() {
            match joined {
                Ok(Ok(pair)) => {
                    eprintln!("  取得: {}", pair.0.display());
                    saved.push(pair);
                }
                Ok(Err(msg)) => failed.push(msg),
                Err(e) => failed.push(format!("転送タスクが落ちました: {e}")),
            }
        }
    }
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(Ok(pair)) => saved.push(pair),
            Ok(Err(msg)) => failed.push(msg),
            Err(e) => failed.push(format!("転送タスクが落ちました: {e}")),
        }
    }

    if json {
        println!(
            "{}",
            serde_json::json!({
                "root": root,
                "dest": dest_root.display().to_string(),
                "files": total,
                "saved": saved.len(),
                "failed": failed,
            })
        );
    } else {
        let bytes: u64 = saved.iter().map(|(_, b)| *b).sum();
        println!(
            "{} 件中 {} 件を取得しました（{}）。",
            total,
            saved.len(),
            format::bytes(bytes)
        );
        if !failed.is_empty() {
            println!("失敗 {} 件:", failed.len());
            for msg in &failed {
                println!("  {msg}");
            }
        }
    }
    if !failed.is_empty() {
        bail!("{} 件の取得に失敗しました", failed.len());
    }
    Ok(())
}

/// `--name` が保存先ディレクトリの外を指していないか確かめる。
///
/// `--name` はファイル名だけを受ける引数だが、`../x` や `sub/x` を渡すと
/// `-o` の外や新しいサブフォルダへ書けてしまう（実測: `--name ../escaped.txt`
/// で保存先の 1 つ上に作られた）。区切り文字と親参照を弾く。
fn ensure_local_name(name: &str) -> Result<()> {
    use std::path::Component;
    let mut parts = Path::new(name).components();
    // 1 個だけの `Normal` 要素に限る（`..`・`/`・`\`・ドライブ名は弾く）。
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => bail!(
            "`--name` にはファイル名だけを指定してください（{name} に区切り文字や親参照が入っています）。"
        ),
    }
}

/// `put` に渡せるローカルパスかを確かめる。
///
/// Windows でフォルダを渡すと、開く段階で `os error 5`（アクセス拒否）になり
/// 何を直せばよいか伝わらない。転送を始める前にここで理由を出す。
fn ensure_upload_source(local: &Path) -> Result<()> {
    if !local.exists() {
        bail!("{} が見つかりません。", local.display());
    }
    if local.is_dir() {
        bail!(
            "{} はフォルダです。`put` が送れるのはファイルだけです。",
            local.display()
        );
    }
    Ok(())
}

async fn cmd_put(local: PathBuf, remote: &str, name: Option<String>, json: bool) -> Result<()> {
    ensure_upload_source(&local)?;
    let client = api().await?;
    let mut uploader = Uploader::new(client);
    let mut ledger = Ledger::open(&terabox_core::config::ledger_path()).map_err(|e| anyhow!(e))?;

    let req = UploadRequest {
        local_path: local.clone(),
        remote_dir: terabox_core::vfs::normalize_path(remote),
        remote_name: name,
        part_size: 4 * 1024 * 1024,
    };

    let outcome = uploader
        .upload(&req, &mut ledger, |p| match p {
            // バー（`\r` 上書き）と同居するため、Note の前に改行を入れて
            // 前のバーを確定させる。改行が無いと「接続 0 本1 分割・…」の
            // ように 2 つの文言がつながって出る（実測）。
            Progress::Note(text) => eprintln!("\n{text}"),
            other => eprint!("\r{}", format::progress_line(&other)),
        })
        .await;
    eprintln!();

    let done = outcome.map_err(|e| anyhow!(e))?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "remote_path": done.remote_path,
                "bytes": done.bytes,
                "parts_uploaded": done.parts_uploaded,
                "deduplicated": done.deduplicated,
            })
        );
    } else {
        println!("アップロードしました: {}", done.remote_path);
    }
    Ok(())
}

/// `share --save` に渡す `fs_id` の一覧を検証して返す。
///
/// `fs_id` が空の項目が混じると、サーバは空の ID を受け取って何も移さずに
/// 成功を返す。保存前に弾いて理由を出す（黙って「保存しました」と出さない）。
fn share_save_ids(entries: &[terabox_core::models::FsEntry]) -> Result<Vec<String>> {
    if entries.is_empty() {
        bail!("共有リンクに保存できる項目がありません（一覧が空です）。");
    }
    if let Some(bad) = entries.iter().find(|e| e.fs_id.trim().is_empty()) {
        bail!(
            "共有リンクの項目 {} に fs_id がありません。保存できません。",
            bad.server_filename
        );
    }
    Ok(entries.iter().map(|e| e.fs_id.clone()).collect())
}

async fn cmd_share(url: &str, save: bool, dest: &str, json: bool) -> Result<()> {
    let client = api().await?;
    let info = client.shorturl_info(url).await.map_err(map_session_error)?;

    let entries = if info.entries.is_empty() {
        client
            .share_list(url, "/", 1, 1000)
            .await
            .map_err(map_session_error)?
    } else {
        info.entries.clone()
    };

    if save {
        let ids = share_save_ids(&entries)?;
        let dest = terabox_core::vfs::normalize_path(dest);
        client
            .share_transfer(url, &ids, &dest)
            .await
            .map_err(map_session_error)?;
        if json {
            println!(
                "{}",
                serde_json::json!({"saved": true, "dest": dest, "count": ids.len()})
            );
        } else {
            println!("{dest} へ保存しました（{} 件）", ids.len());
        }
        return Ok(());
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
    } else {
        if entries.is_empty() {
            println!("共有リンクの中身を取得できませんでした（サーバが一覧を返していません）。");
        }
        for e in &entries {
            println!("{}", format::entry_line(e));
        }
        println!();
        println!("{} 件", entries.len());
    }
    Ok(())
}

async fn cmd_play(path: &str, player: Option<String>, print_url: bool, json: bool) -> Result<()> {
    let client = api().await?;
    let normalized = terabox_core::vfs::normalize_path(path);
    let dlink = client.dlink(&normalized).await.map_err(map_session_error)?;

    if print_url || json {
        if json {
            println!(
                "{}",
                serde_json::json!({"path": normalized, "dlink": dlink})
            );
        } else {
            println!("{dlink}");
        }
        return Ok(());
    }

    let cfg = config()?;
    let chosen = match player {
        Some(p) => p,
        None => pick_player(&cfg).ok_or_else(|| {
            anyhow!(
                "再生できるプレーヤが見つかりませんでした（mpv / VLC / ffplay のいずれか）。`--player` で指定してください。"
            )
        })?,
    };

    std::process::Command::new(&chosen)
        .arg(&dlink)
        .spawn()
        .with_context(|| format!("{chosen} を起動できませんでした"))?;
    println!("{chosen} で再生を開始しました。");
    Ok(())
}

/// 利用可能なプレーヤを設定の優先順で探す。
fn pick_player(cfg: &Config) -> Option<String> {
    for name in &cfg.players {
        if let Some(path) = which::which(name) {
            return Some(path.display().to_string());
        }
        if name.eq_ignore_ascii_case("vlc") {
            if let Ok(pf) = std::env::var("PROGRAMFILES") {
                let p = PathBuf::from(pf).join(r"VideoLAN\VLC\vlc.exe");
                if p.exists() {
                    return Some(p.display().to_string());
                }
            }
        }
        if name.eq_ignore_ascii_case("mpv") {
            if let Ok(pf) = std::env::var("PROGRAMFILES") {
                let p = PathBuf::from(pf).join(r"mpv\mpv.exe");
                if p.exists() {
                    return Some(p.display().to_string());
                }
            }
        }
    }
    None
}

async fn cmd_trash(action: TrashAction, json: bool) -> Result<()> {
    let client = api().await?;
    match action {
        TrashAction::List { page, num } => {
            let list = client
                .recycle_list(page, num)
                .await
                .map_err(map_session_error)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                if list.is_empty() {
                    println!("ゴミ箱は空です。");
                }
                for e in &list {
                    println!("{}", format::entry_line(e));
                }
                println!();
                println!("{} 件", list.len());
            }
            Ok(())
        }
        TrashAction::Restore { ids } => {
            if ids.is_empty() {
                bail!("復元する fs_id を指定してください。");
            }
            client
                .recycle_restore(&ids)
                .await
                .map_err(map_session_error)?;
            println!("{} 件を復元しました。", ids.len());
            Ok(())
        }
        TrashAction::Delete { ids } => {
            if ids.is_empty() {
                bail!("削除する fs_id を指定してください。");
            }
            client
                .recycle_delete(&ids)
                .await
                .map_err(map_session_error)?;
            println!("{} 件を完全削除しました（取り消せません）。", ids.len());
            Ok(())
        }
        TrashAction::Clear { yes } => {
            if !yes {
                println!("ゴミ箱を空にすると取り消せません。実行するには `--yes` を付けてください。");
                return Ok(());
            }
            client.recycle_clear().await.map_err(map_session_error)?;
            println!("ゴミ箱を空にしました。");
            Ok(())
        }
    }
}

async fn cmd_rm(paths: &[String], json: bool) -> Result<()> {
    if paths.is_empty() {
        bail!("削除するパスを指定してください。");
    }
    let client = api().await?;
    let normalized: Vec<String> = paths
        .iter()
        .map(|p| terabox_core::vfs::normalize_path(p))
        .collect();

    // `/api/filemanager?opera=delete` は存在しないパスでも `errno 0` を返す
    // （実測）。そのまま「1 件をゴミ箱へ移動しました」と出すと、消えていない
    // のに消えたと誤解される。先に実在を確かめ、無いものは理由付きで除外する。
    //
    // ただしルートは実在する扱いになる（`entry_kind("/")` が合成のフォルダを
    // 返す）ため、そのまま通すとルート削除の要求を投げてしまう。先に弾く。
    if normalized.iter().any(|p| p == "/") {
        bail!("ルート `/` は削除できません。消すフォルダやファイルを指定してください。");
    }
    let mut existing: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for path in &normalized {
        match client.entry_kind(path).await {
            Ok(Some(_)) => existing.push(path.clone()),
            _ => missing.push(path.clone()),
        }
    }
    if existing.is_empty() {
        bail!(
            "削除する項目が見つかりませんでした: {}",
            missing.join(", ")
        );
    }
    client
        .delete(&existing)
        .await
        .map_err(map_session_error)?;
    if json {
        println!(
            "{}",
            serde_json::json!({ "deleted": existing, "missing": missing })
        );
    } else {
        println!("{} 件をゴミ箱へ移動しました。", existing.len());
        if !missing.is_empty() {
            println!("見つからなかったパス: {}", missing.join(", "));
        }
    }
    Ok(())
}

async fn cmd_mkdir(path: &str, json: bool) -> Result<()> {
    let client = api().await?;
    let normalized = terabox_core::vfs::normalize_path(path);

    // 既存の名前を指定すると、サーバは `名前_YYYYMMDD_HHMMSS` という別名の
    // フォルダを作って `errno 0` を返す（実測: `/gate2` → `/gate2_20261130_232127`）。
    // 黙って別名を作ると「作成しました: /gate2」と表示しつつ `/gate2` は
    // 変わらないため、利用者は何が起きたか分からない。先に止める。
    if let Ok(Some(_)) = client.entry_kind(&normalized).await {
        bail!(
            "{normalized} は既に存在します。別の名前を指定してください。"
        );
    }

    client
        .create_dir(&normalized)
        .await
        .map_err(map_session_error)?;

    // 念のため、作成後のパスが要求した名前か確かめる（サーバが別名を作る場合がある）。
    let actual = match client.entry_kind(&normalized).await {
        Ok(Some(entry)) => entry.path,
        _ => normalized.clone(),
    };
    if actual != normalized {
        bail!(
            "サーバが {normalized} ではなく {actual} を作成しました。意図した名前になっていません。"
        );
    }
    if json {
        println!("{}", serde_json::json!({ "created": normalized }));
    } else {
        println!("作成しました: {normalized}");
    }
    Ok(())
}

/// `mv` の移動先を `(移動先ディレクトリ, 新しい名前)` に分解する。
///
/// 判定は 3 段階:
/// 1. `to` が末尾 `/` で終わる → そのフォルダの中へ入れる（名前は変えない）。
/// 2. `to` が既存のディレクトリ → その中へ入れる。
/// 3. それ以外 → `to` を新しい名前として扱い、親フォルダは変えない。
///
/// 2 の確認はサーバへ 1 回問い合わせる（`ls` で一覧が返ればディレクトリ）。
async fn resolve_mv_target(
    client: &terabox_core::api::ApiClient,
    from: &str,
    to: &str,
) -> Result<(String, String)> {
    use terabox_core::vfs;
    let from_norm = vfs::normalize_path(from);
    let to_norm = vfs::normalize_path(to);

    // 同じ場所を指す要求は、サーバが何もせず `errno 0` を返す（実測:
    // `mv /edge1 /edge1` が「移動しました」と出たが `/edge1/edge1` は作られず、
    // 内容も変わらなかった）。成功として表示しない。
    if from_norm == to_norm {
        bail!("移動元と移動先が同じです（{from_norm}）。");
    }

    // `opera=move` / `opera=copy` は存在しない移動元でも `errno 0` を返す
    // （実測: `cp /no-such-aaa /dest-bbb` が「複製しました」と表示された）。
    // 先に実在を確かめ、無ければ止める。
    if client.entry_kind(&from_norm).await.ok().flatten().is_none() {
        bail!("移動元または複製元の {from_norm} が見つかりません。");
    }

    let base_name = from_norm
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("移動元のパスにファイル名がありません: {from_norm}"))?
        .to_string();

    // 1) 末尾 `/` は「そのフォルダの中へ」。
    if to.ends_with('/') && to_norm != "/" {
        return Ok((to_norm, base_name));
    }    // 2) 既存のディレクトリなら中へ。親を一覧して `isdir` を確かめる
    //    （一覧が空で返るだけでは「存在する」と判定できない）。
    if to_norm != "/" {
        match client.entry_kind(&to_norm).await {
            Ok(Some(entry)) if entry.isdir => return Ok((to_norm, base_name)),
            // 同名のファイルがある場合は「新しい名前」ではなく衝突として扱う。
            Ok(Some(_)) => bail!("指定先 {to_norm} はファイルです。フォルダを指定してください。"),
            _ => {}
        }
    }
    // `/` はルートへ移動。
    if to_norm == "/" {
        return Ok(("/".to_string(), base_name));
    }
    // 3) 新しい名前。親は移動元の親。
    let dest_dir = vfs::parent_path(&to_norm);
    let new_name = to_norm
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("移動先のパスに名前がありません: {to_norm}"))?
        .to_string();
    Ok((dest_dir, new_name))
}

/// 移動・複製の着地点が元のフォルダの内側に落ちていないか確かめる。
///
/// `/a` を `/a` の中へ入れる要求は、サーバが黙って何もしないまま `errno 0` を
/// 返す（実測: `mv /edge1 /edge1` も `cp /edge1 /edge1` も「しました」と出たが、
/// 中に `edge1` は作られなかった）。着地できないので先に止める。
fn ensure_target_outside_source(from: &str, target: &str) -> Result<()> {
    if from != "/" {
        if target == from {
            bail!("移動元と移動先が同じです（{target}）。");
        }
        if target.strip_prefix(from).is_some_and(|rest| rest.starts_with('/')) {
            bail!("フォルダ {from} の中へは入れられません（{target}）。先に外へ出してください。");
        }
    }
    Ok(())
}

async fn cmd_mv(from: &str, to: &str, json: bool) -> Result<()> {
    let client = api().await?;
    let from_norm = terabox_core::vfs::normalize_path(from);
    let (dest_dir, new_name) = resolve_mv_target(&client, from, to).await?;
    let same_dir = terabox_core::vfs::parent_path(&from_norm) == dest_dir;
    let target = if dest_dir == "/" {
        format!("/{new_name}")
    } else {
        format!("{dest_dir}/{new_name}")
    };
    ensure_target_outside_source(&from_norm, &target)?;

    // 名前だけ変える経路は `opera=rename`（実測で形式が確定している）。
    // フォルダをまたぐ場合は `opera=move`。
    if same_dir {
        client
            .rename_entry(&from_norm, &new_name)
            .await
            .map_err(map_session_error)?;
    } else {
        client
            .move_entry(&from_norm, &dest_dir, &new_name)
            .await
            .map_err(map_session_error)?;
    }

    if json {
        println!(
            "{}",
            serde_json::json!({
                "from": from_norm,
                "to": target,
                "operation": if same_dir { "rename" } else { "move" },
            })
        );
    } else {
        println!("移動しました: {from_norm} → {target}");
    }
    Ok(())
}

async fn cmd_cp(from: &str, to: &str, json: bool) -> Result<()> {
    let client = api().await?;
    let from_norm = terabox_core::vfs::normalize_path(from);
    let (dest_dir, new_name) = resolve_mv_target(&client, from, to).await?;

    // 同じフォルダへ同じ名前で複製すると衝突する（サーバは newcopy を付けない）。
    // 黙って上書きするより、先に止めて別名を促す。
    if terabox_core::vfs::parent_path(&from_norm) == dest_dir
        && from_norm.rsplit('/').next() == Some(new_name.as_str())
    {
        bail!(
            "同じフォルダへ同じ名前では複製できません。別の名前か別フォルダを指定してください。"
        );
    }

    let target = if dest_dir == "/" {
        format!("/{new_name}")
    } else {
        format!("{dest_dir}/{new_name}")
    };
    ensure_target_outside_source(&from_norm, &target)?;

    client
        .copy_entry(&from_norm, &dest_dir, &new_name)
        .await
        .map_err(map_session_error)?;

    if json {
        println!(
            "{}",
            serde_json::json!({ "from": from_norm, "to": target })
        );
    } else {
        println!("複製しました: {from_norm} → {target}");
    }
    Ok(())
}

///
/// 設定が読めない場合でも既定値で動かす（マウントを止める理由にはしない）。
fn mount_tuning() -> terabox_mount::MountTuning {
    match Config::load() {
        Ok(cfg) => terabox_mount::MountTuning {
            write_buffer: (cfg.write_buffer_mib as usize).saturating_mul(1024 * 1024),
            threads: usize::from(cfg.mount_threads).clamp(1, 32),
            part_size: cfg.part_size_mib.saturating_mul(1024 * 1024).max(1024 * 1024),
        },
        Err(e) => {
            eprintln!("設定を読めないため既定値でマウントします: {e}");
            terabox_mount::MountTuning::default()
        }
    }
}

/// 暗号化が有効か（自動起動の登録内容を決めるのに使う）。
///
/// `crypt` feature が無いビルドでは常に false。設定が読めない場合も false
/// （読めないことを暗号化の指示と解釈しない）。
fn crypt_enabled_for_autostart() -> bool {
    #[cfg(feature = "crypt")]
    {
        return terabox_core::crypt::CryptConfig::load()
            .map(|c| c.enabled)
            .unwrap_or(false);
    }
    #[cfg(not(feature = "crypt"))]
    {
        false
    }
}

async fn cmd_mount(target: &str, mode: MountMode, port: u16, crypt: bool) -> Result<()> {
    let client = api().await?;
    let session = client.session().await;
    let tuning = mount_tuning();

    #[cfg(feature = "crypt")]
    {
        // `--crypt` か設定のいずれかが有効なら暗号化でマウントする。
        if crypt || crypt_config_enabled()? {
            return mount_encrypted(session, target, mode, port, tuning).await;
        }
    }
    #[cfg(not(feature = "crypt"))]
    if crypt {
        bail!(
            "このビルドは暗号化を含んでいません。`--features crypt` を付けてビルドしてください。"
        );
    }
    #[cfg(feature = "crypt")]
    if !crypt {
        // 設定で有効になっている場合も `mount_encrypted` へ回るので、ここは
        // 「crypt 引数も設定も無効」のときだけ通る。
    }

    match mode {
        MountMode::Auto => {
            // OS ごとに最も自然な方式を選ぶ。Windows は WinFsp、Unix は FUSE。
            if cfg!(windows) {
                if terabox_mount::winfsp_available() {
                    return terabox_mount::mount_winfsp_tuned(session, target, tuning).await;
                }
                eprintln!("WinFsp が見つからないため WebDAV モードで起動します。");
                eprintln!("（WinFsp を入れるとエクスプローラの仮想ファイルとして扱えます）");
                terabox_mount::mount_webdav(session, target, port).await
            } else {
                if terabox_mount::fuse_available() {
                    return terabox_mount::mount_fuse_tuned(session, target, tuning).await;
                }
                eprintln!("FUSE が使えないため WebDAV モードで起動します。");
                eprintln!("（--features fuse-backend でビルドし、/dev/fuse を用意してください）");
                terabox_mount::mount_webdav(session, target, port).await
            }
        }
        MountMode::Winfsp => terabox_mount::mount_winfsp_tuned(session, target, tuning).await,
        MountMode::Fuse => terabox_mount::mount_fuse_tuned(session, target, tuning).await,
        MountMode::Webdav => terabox_mount::mount_webdav(session, target, port).await,
    }
}

#[cfg(feature = "crypt")]
/// 設定で暗号化が有効か（`crypt` feature が無いビルドでは常に false）。
fn crypt_config_enabled() -> Result<bool> {
    #[cfg(feature = "crypt")]
    {
        Ok(terabox_core::crypt::CryptConfig::load()
            .map_err(|e| anyhow!(e))?
            .enabled)
    }
    #[cfg(not(feature = "crypt"))]
    {
        Ok(false)
    }
}

/// 自動マウントの設定。
async fn cmd_autostart(action: AutostartAction, json: bool) -> Result<()> {
    match action {
        AutostartAction::Status => {
            let state = autostart::status();
            if json {
                let (enabled, command) = match &state {
                    autostart::State::Enabled { command } => (true, Some(command.clone())),
                    autostart::State::Disabled => (false, None),
                    autostart::State::Unknown(reason) => {
                        println!(
                            "{}",
                            serde_json::json!({"enabled": null, "reason": reason})
                        );
                        return Ok(());
                    }
                };
                println!(
                    "{}",
                    serde_json::json!({"enabled": enabled, "command": command})
                );
            } else {
                match state {
                    autostart::State::Enabled { command } => {
                        println!("自動マウント: 有効");
                        println!("登録内容: {command}");
                    }
                    autostart::State::Disabled => {
                        println!("自動マウント: 無効（既定）");
                        println!("有効にするには `tbx autostart enable` を実行してください。");
                    }
                    autostart::State::Unknown(reason) => {
                        println!("自動マウント: 確認できません（{reason}）");
                    }
                }
            }
            Ok(())
        }
        AutostartAction::Enable { target, crypt } => {
            let target = target.unwrap_or_else(autostart::default_target);
            // 暗号化が有効な環境では、指定が無くても暗号化で登録する。
            // 平文で生えると利用者の意図と違う。
            let use_crypt = crypt || crypt_enabled_for_autostart();
            let what = if use_crypt {
                format!("`tbx mount {target} --crypt`")
            } else {
                format!("`tbx mount {target}`")
            };
            eprintln!("次の内容で登録します: {what}");
            eprintln!("（PC 起動時に自動でマウントします。ログイン済みである必要があります）");
            let command = autostart::enable(&target, use_crypt).map_err(|e| anyhow!(e))?;
            if json {
                println!(
                    "{}",
                    serde_json::json!({"enabled": true, "target": target, "command": command})
                );
            } else {
                println!("自動マウントを有効にしました。");
                println!("登録内容: {command}");
            }
            Ok(())
        }
        AutostartAction::Disable => {
            let removed = autostart::disable().map_err(|e| anyhow!(e))?;
            if json {
                println!("{}", serde_json::json!({"enabled": false, "removed": removed}));
            } else if removed {
                println!("自動マウントを無効にしました。");
            } else {
                println!("自動マウントは登録されていませんでした。");
            }
            Ok(())
        }
    }
}

/// 暗号化してマウントする。
#[cfg(feature = "crypt")]
async fn mount_encrypted(
    session: Session,
    target: &str,
    mode: MountMode,
    port: u16,
    tuning: terabox_mount::MountTuning,
) -> Result<()> {
    use terabox_core::crypt::{Cipher, CryptConfig};

    let config = CryptConfig::load().map_err(|e| anyhow!(e))?;
    if !config.enabled {
        bail!(
            "暗号化が有効になっていません。`tbx crypt setup` を実行するか、`tbx mount {target} --crypt` を使ってください。"
        );
    }
    let password = load_crypt_password(&config.secret_key)?;
    let cipher = Cipher::new(&password, &config.salt, &config).map_err(|e| anyhow!(e))?;

    eprintln!(
        "暗号化モードでマウントします（{}）。保存先には暗号文だけが置かれます。",
        mode_label(mode)
    );

    match mode {
        MountMode::Auto => {
            if cfg!(windows) {
                if terabox_mount::winfsp_available() {
                    return terabox_mount::mount_winfsp_encrypted(session, target, cipher, tuning).await;
                }
                eprintln!("WinFsp が見つからないため WebDAV モードで起動します。");
                terabox_mount::mount_webdav_encrypted(session, target, port, cipher, tuning).await
            } else {
                if terabox_mount::fuse_available() {
                    return terabox_mount::mount_fuse_encrypted(session, target, cipher, tuning).await;
                }
                eprintln!("FUSE が使えないため WebDAV モードで起動します。");
                terabox_mount::mount_webdav_encrypted(session, target, port, cipher, tuning).await
            }
        }
        MountMode::Winfsp => {
            terabox_mount::mount_winfsp_encrypted(session, target, cipher, tuning).await
        }
        MountMode::Fuse => terabox_mount::mount_fuse_encrypted(session, target, cipher, tuning).await,
        MountMode::Webdav => {
            terabox_mount::mount_webdav_encrypted(session, target, port, cipher, tuning).await
        }
    }
}

#[cfg(feature = "crypt")]
fn mode_label(mode: MountMode) -> &'static str {
    match mode {
        MountMode::Auto => "自動",
        MountMode::Winfsp => "WinFsp",
        MountMode::Fuse => "FUSE",
        MountMode::Webdav => "WebDAV",
    }
}

// ---- 暗号化（rclone crypt 互換）。既定は無効 ----

/// 暗号化のパスワードを資格情報ストアから読む。
// ---- 暗号化のパスワード保管 ----
//
// 資格情報ストア（keyring）は musl ビルドで使えない（D-Bus が無い）。musl でも
// 暗号化を使える必要があるため、keyring が無いビルドでは `secrets/crypt-<key>.json`
// へ 0600 で保存する。保存先の種類は `secret.rs` の判定と同じ条件にする。

/// このビルドが資格情報ストアを持ち、暗号化のパスワードを OS の金庫へ置けるか。
#[cfg(all(
    feature = "crypt",
    any(target_os = "windows", target_os = "macos", target_env = "gnu")
))]
const CRYPT_USE_KEYRING: bool = true;
#[cfg(all(
    feature = "crypt",
    not(any(target_os = "windows", target_os = "macos", target_env = "gnu"))
))]
const CRYPT_USE_KEYRING: bool = false;

#[cfg(all(
    feature = "crypt",
    any(target_os = "windows", target_os = "macos", target_env = "gnu")
))]
fn crypt_password_entry(secret_key: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("tbx.terabox", &format!("crypt:{secret_key}"))
        .map_err(|e| anyhow!("資格情報ストアを開けません: {e}"))
}

/// ファイル退避のパス（`secrets/crypt-<key>.json`）。
#[cfg(feature = "crypt")]
fn crypt_password_file(secret_key: &str) -> std::path::PathBuf {
    secret::secret_dir(&terabox_core::config::tbx_home())
        .join(format!("crypt-{secret_key}.json"))
}

#[cfg(feature = "crypt")]
fn load_crypt_password(secret_key: &str) -> Result<String> {
    // 自動フォールバックで書かれたファイルが存在する場合は優先して読む。
    let path = crypt_password_file(secret_key);
    if !path.exists() && CRYPT_USE_KEYRING && secret::keyring_availability_issue().is_none() {
        #[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
        {
            let entry = crypt_password_entry(secret_key)?;
            return match entry.get_password() {
                Ok(v) => Ok(v),
                Err(keyring::Error::NoEntry) => bail!(
                    "暗号化のパスワードが保存されていません。`tbx crypt setup` を実行してください。"
                ),
                Err(e) => bail!("暗号化のパスワードを読めません: {e}"),
            };
        }
    }

    if !path.exists() {
        bail!("暗号化のパスワードが保存されていません。`tbx crypt setup` を実行してください。");
    }
    if let Err(e) = secret::check_permissions(&path) {
        bail!("{e}");
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| anyhow!("{} を読めません: {e}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| anyhow!("保存形式を読めません: {e}"))?;
    value
        .get("password")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
        .ok_or_else(|| anyhow!("保存されたパスワードの形式が違います"))
}

#[cfg(feature = "crypt")]
fn store_crypt_password(secret_key: &str, password: &str) -> Result<()> {
    #[allow(unused_mut)]
    let mut fallback_reason: Option<String> = secret::keyring_availability_issue();
    if CRYPT_USE_KEYRING && fallback_reason.is_none() {
        #[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
        {
            match crypt_password_entry(secret_key).and_then(|entry| {
                entry
                    .set_password(password)
                    .map_err(|e| anyhow!("暗号化のパスワードを保存できません: {e}"))
            }) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    fallback_reason = Some(e.to_string());
                }
            }
        }
    }

    let path = crypt_password_file(secret_key);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| anyhow!("{} を作れません: {e}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let payload = serde_json::json!({ "password": password });
    std::fs::write(&path, serde_json::to_vec(&payload)?)
        .map_err(|e| anyhow!("{} へ書けません: {e}", path.display()))?;
    // 0600 にする（Unix）。Windows では ACL を変えない（利用者のプロファイル配下）。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    if let Some(reason) = fallback_reason {
        eprintln!("注意: {reason}。暗号化パスワードを 0600 ファイルへ保存しました: {}", path.display());
    }
    Ok(())
}

/// 暗号化のパスワードを削除する（`crypt disable --purge` 用）。
#[cfg(feature = "crypt")]
fn delete_crypt_password(secret_key: &str) -> Result<bool> {
    let mut removed = false;
    if CRYPT_USE_KEYRING {
        #[cfg(any(target_os = "windows", target_os = "macos", target_env = "gnu"))]
        {
            if let Ok(entry) = crypt_password_entry(secret_key) {
                match entry.delete_credential() {
                    Ok(()) => removed = true,
                    Err(keyring::Error::NoEntry) => {}
                    Err(_) => {}
                }
            }
        }
    }
    let path = crypt_password_file(secret_key);
    if path.exists() {
        std::fs::remove_file(&path)
            .map_err(|e| anyhow!("{} を消せません: {e}", path.display()))?;
        removed = true;
    }
    Ok(removed)
}

async fn cmd_crypt(action: CryptAction, json: bool) -> Result<()> {
    #[cfg(not(feature = "crypt"))]
    {
        let _ = (action, json);
        bail!("このビルドは暗号化を含んでいません。`--features crypt` を付けてビルドしてください。");
    }

    #[cfg(feature = "crypt")]
    {
        use terabox_core::crypt::CryptConfig;

        match action {
            CryptAction::Status => {
                let cfg = CryptConfig::load().map_err(|e| anyhow!(e))?;
                let saved = load_crypt_password(&cfg.secret_key).is_ok();
                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "enabled": cfg.enabled,
                            "filename_encryption": cfg.filename_encryption,
                            "directory_name_encryption": cfg.directory_name_encryption,
                            "salt": if cfg.salt.is_empty() { "既定（rclone と同じ）" } else { "設定済み" },
                            "password_saved": saved,
                            "compat": "rclone crypt (standard)",
                        })
                    );
                } else {
                    println!("暗号化: {}", if cfg.enabled { "有効" } else { "無効（既定）" });
                    println!("方式: rclone crypt 互換（{}）", cfg.filename_encryption);
                    println!(
                        "ディレクトリ名: {}",
                        if cfg.directory_name_encryption {
                            "暗号化する"
                        } else {
                            "そのまま"
                        }
                    );
                    println!(
                        "salt: {}",
                        if cfg.salt.is_empty() {
                            "既定（rclone と同じ固定値）"
                        } else {
                            "設定済み"
                        }
                    );
                    println!(
                        "パスワード: {}",
                        if saved {
                            "保存済み（資格情報ストア）"
                        } else {
                            "未保存（`tbx crypt setup` を実行してください）"
                        }
                    );
                    if !cfg.enabled {
                        println!();
                        println!(
                            "有効にするには `tbx crypt setup`、無効にするには `tbx crypt disable`。"
                        );
                    }
                }
                Ok(())
            }
            CryptAction::Setup {
                interactive,
                password,
                salt,
                yes,
            } => {
                let mut cfg = CryptConfig::load().map_err(|e| anyhow!(e))?;

                let new_password = match password {
                    Some(p) => p,
                    None => {
                        if !interactive {
                            bail!(
                                "パスワードを指定してください（`--interactive` で対話入力、または `--password`）。"
                            );
                        }
                        rpassword::prompt_password("暗号化のパスワード: ")
                            .context("パスワードを受け取れませんでした")?
                    }
                };
                if new_password.trim().is_empty() {
                    bail!("パスワードが空です。");
                }

                // 既存の暗号文と食い違うパスワードを設定すると、復号できなくなる。
                // 既に有効な場合は、警告して確認を求める。
                if cfg.enabled && !yes {
                    eprintln!("警告: 既に暗号化が有効です。パスワードを変えると、");
                    eprintln!("既存の暗号化ファイルは復号できなくなります（元に戻せません）。");
                    eprintln!("続けるには `--yes` を付けてください。");
                    bail!("中止しました。");
                }

                if let Some(s) = salt {
                    cfg.salt = s;
                }
                cfg.enabled = true;
                cfg.save().map_err(|e| anyhow!(e))?;
                store_crypt_password(&cfg.secret_key, &new_password)?;

                if json {
                    println!(
                        "{}",
                        serde_json::json!({
                            "enabled": true,
                            "salt_set": !cfg.salt.is_empty(),
                            "password_saved": true,
                        })
                    );
                } else {
                    println!("暗号化を有効にしました（rclone crypt 互換）。");
                    if CRYPT_USE_KEYRING {
                        println!("パスワードは資格情報ストアにのみ保存しています。");
                    } else {
                        println!(
                            "パスワードは {} に保存しています（このビルドは資格情報ストアを含まないため、0600 のファイルです）。",
                            crypt_password_file(&cfg.secret_key).display()
                        );
                    }
                    println!();
                    println!("注意:");
                    println!("  - パスワードを失うと、保存したデータは復号できません。");
                    println!("  - マウント中だけ平文で見えます。公式アプリや Web では暗号文だけが見えます。");
                    println!("  - 既存の平文ファイルはそのまま残ります。`tbx crypt-migrate` で移せます。");
                }
                Ok(())
            }
            CryptAction::Disable { yes, purge } => {
                let mut cfg = CryptConfig::load().map_err(|e| anyhow!(e))?;
                if !cfg.enabled {
                    println!("既に無効です。");
                    return Ok(());
                }
                if !yes {
                    eprintln!("暗号化を無効にすると、以後のマウントは平文で行われます。");
                    eprintln!("既に保存された暗号文はそのまま残り、復号にはパスワードが要ります。");
                    bail!("中止しました。`--yes` を付けると実行します。");
                }
                cfg.enabled = false;
                cfg.save().map_err(|e| anyhow!(e))?;
                let purged = if purge {
                    delete_crypt_password(&cfg.secret_key)?
                } else {
                    false
                };
                if json {
                    println!(
                        "{}",
                        serde_json::json!({"enabled": false, "password_deleted": purged})
                    );
                } else {
                    println!("暗号化を無効にしました。保存済みの暗号文は残っています。");
                    if purged {
                        println!("保存済みのパスワードも削除しました。");
                    }
                }
                Ok(())
            }
        }
    }
}


/// 既存の平文ファイルを暗号化形式へ移す。
///
/// 既定は下見（`--apply` を付けるまで何もしない）。暗号化して送り、
/// サーバ側のサイズが期待値と一致したことを確認してから、元を消す。
/// 一致しなければ元を残す（移行の途中でデータを失わない）。
async fn cmd_crypt_migrate(
    path: &str,
    apply: bool,
    delete_source: bool,
    json: bool,
) -> Result<()> {
    #[cfg(not(feature = "crypt"))]
    {
        let _ = (path, apply, delete_source, json);
        bail!("このビルドは暗号化を含んでいません。`--features crypt` を付けてビルドしてください。");
    }

    #[cfg(feature = "crypt")]
    {
        use terabox_core::crypt::{Cipher, CryptConfig};

        let config = CryptConfig::load().map_err(|e| anyhow!(e))?;
        if !config.enabled {
            bail!("暗号化が有効になっていません。`tbx crypt setup` を実行してください。");
        }
        let password = load_crypt_password(&config.secret_key)?;
        let cipher = Cipher::new(&password, &config.salt, &config).map_err(|e| anyhow!(e))?;

        let client = api().await?;
        let root = terabox_core::vfs::normalize_path(path);

        // 対象を集める（再帰）。
        let mut queue = vec![root.clone()];
        let mut files: Vec<(String, String, u64)> = Vec::new();
        let mut dirs: Vec<String> = Vec::new();
        while let Some(dir) = queue.pop() {
            let mut page = 1;
            loop {
                let resp = client
                    .list(&dir, page, 1000, "name", false)
                    .await
                    .map_err(map_session_error)?;
                if resp.list.is_empty() {
                    break;
                }
                for entry in &resp.list {
                    let rel = entry
                        .path
                        .strip_prefix(&root)
                        .unwrap_or(&entry.path)
                        .trim_start_matches('/')
                        .to_string();
                    if entry.isdir {
                        dirs.push(rel);
                        queue.push(entry.path.clone());
                    } else {
                        files.push((entry.path.clone(), rel, entry.size));
                    }
                }
                if !walk::page_may_have_more(resp.list.len(), 1000, resp.has_more) {
                    break;
                }
                page += 1;
            }
        }

        if files.is_empty() {
            println!("{root} に移行するファイルはありません。");
            return Ok(());
        }

        println!(
            "{} のファイル {} 件、フォルダ {} 件を暗号化形式へ移します{}。",
            root,
            files.len(),
            dirs.len(),
            if apply { "" } else { "（下見のみ）" }
        );

        // 暗号化の名前は、下見でも表示する（何がどうなるかを見せる）。
        if !apply {
            for (remote, rel, size) in files.iter().take(10) {
                let encrypted = cipher.encrypt_path(rel, false);
                println!(
                    "  {remote}（{}）→ /{encrypted}（{} バイト）",
                    format::bytes(*size),
                    cipher.encrypted_size(*size)
                );
            }
            if files.len() > 10 {
                println!("  ... ほか {} 件", files.len() - 10);
            }
            println!();
            println!("実行するには `--apply` を付けてください。");
            return Ok(());
        }

        let mut moved = 0usize;
        let mut failed: Vec<String> = Vec::new();
        let mut removed = 0usize;

        for (remote, rel, size) in &files {
            // 1) 平文を読む。
            let plain = match client.dlink(remote).await {
                Ok(dlink) => {
                    let session = client.session().await;
                    let downloader = Downloader::new(&session).map_err(|e| anyhow!(e))?;
                    let mut ledger =
                        Ledger::open(&terabox_core::config::ledger_path()).map_err(|e| anyhow!(e))?;
                    let req = DownloadRequest {
                        remote_path: remote.clone(),
                        fs_id: String::new(),
                        local_path: std::env::temp_dir().join("tbx-crypt-migrate.bin"),
                        expected_size: Some(*size),
                        connections: 1,
                        part_size: 4 * 1024 * 1024,
                    };
                    match downloader.download(&dlink, &req, &mut ledger, |_| {}).await {
                        Ok(done) => match std::fs::read(&done.local_path) {
                            Ok(b) => {
                                let _ = std::fs::remove_file(&done.local_path);
                                b
                            }
                            Err(e) => {
                                failed.push(format!("{remote}: 読み出しに失敗: {e}"));
                                continue;
                            }
                        },
                        Err(e) => {
                            failed.push(format!("{remote}: 取得に失敗: {e}"));
                            continue;
                        }
                    }
                }
                Err(e) => {
                    failed.push(format!("{remote}: dlink を取得できません: {e}"));
                    continue;
                }
            };

            // 2) 暗号化して、暗号名で送る。
            let sealed = cipher.encrypt_data(&plain);
            let encrypted_rel = cipher.encrypt_path(rel, false);
            let parent_rel = match rel.rfind('/') {
                Some(i) => &rel[..i],
                None => "",
            };

            // 親フォルダを（必要なら）暗号名で作る。
            if !parent_rel.is_empty() {
                let enc_parent = cipher.encrypt_path(parent_rel, true);
                let enc_parent_abs = format!("/{enc_parent}");
                if let Err(e) = client.create_dir(&enc_parent_abs).await {
                    // 既にある場合は失敗してよい（作成済み）。
                    let _ = e;
                }
            }

            let enc_dir = if parent_rel.is_empty() {
                root.clone()
            } else {
                let enc_parent = cipher.encrypt_path(parent_rel, true);
                if root == "/" {
                    format!("/{enc_parent}")
                } else {
                    format!("{root}/{enc_parent}")
                }
            };

            let mut uploader = Uploader::new(client.clone());
            let mut ledger =
                Ledger::open(&terabox_core::config::ledger_path()).map_err(|e| anyhow!(e))?;
            let tmp = std::env::temp_dir().join(format!("tbx-crypt-{}.bin", encrypted_rel.len()));
            std::fs::write(&tmp, &sealed).map_err(|e| anyhow!("一時ファイルを書けません: {e}"))?;
            let req = UploadRequest {
                local_path: tmp.clone(),
                remote_dir: enc_dir.clone(),
                remote_name: Some(encrypted_rel.rsplit('/').next().unwrap_or("file").to_string()),
                part_size: 4 * 1024 * 1024,
            };
            let uploaded = uploader.upload(&req, &mut ledger, |_| {}).await;
            let _ = std::fs::remove_file(&tmp);
            if let Err(e) = uploaded {
                failed.push(format!("{remote}: 暗号文を送れません: {e}"));
                continue;
            }

            // 3) 送った暗号文のサイズを確認する（黙って成功を装わない）。
            let expected = cipher.encrypted_size(plain.len() as u64);
            let enc_full = format!(
                "{}/{}",
                enc_dir.trim_end_matches('/'),
                req.remote_name.as_deref().unwrap_or("file")
            );
            match client
                .list(&enc_dir, 1, 1000, "name", false)
                .await
                .ok()
                .and_then(|r| {
                    r.list
                        .into_iter()
                        .find(|e| e.path == enc_full)
                        .map(|e| e.size)
                }) {
                Some(actual) if actual == expected => {}
                Some(actual) => {
                    failed.push(format!(
                        "{remote}: 送信後のサイズが想定と違います（{actual} != {expected}）。元は残します"
                    ));
                    continue;
                }
                None => {
                    failed.push(format!("{remote}: 送信後に暗号文が見つかりません。元は残します"));
                    continue;
                }
            }
            moved += 1;

            // 4) 元を消す（明示時のみ）。
            if delete_source {
                match client.delete(&[remote.clone()]).await {
                    Ok(_) => removed += 1,
                    Err(e) => failed.push(format!("{remote}: 元を消せません: {e}")),
                }
            }
        }

        if json {
            println!(
                "{}",
                serde_json::json!({
                    "root": root,
                    "files": files.len(),
                    "moved": moved,
                    "removed_source": removed,
                    "failed": failed,
                })
            );
        } else {
            println!(
                "{} 件中 {} 件を暗号化して送りました。{}",
                files.len(),
                moved,
                if delete_source {
                    format!("元を {} 件削除しました。", removed)
                } else {
                    "元はそのまま残しています（`--delete-source` で削除できます）。".to_string()
                }
            );
            if !failed.is_empty() {
                println!("失敗 {} 件:", failed.len());
                for f in &failed {
                    println!("  {f}");
                }
            }
        }
        if !failed.is_empty() {
            bail!("{} 件が失敗しました", failed.len());
        }
        Ok(())
    }
}

async fn cmd_tui() -> Result<()> {
    let client = api().await?;
    terabox_tui::run(client).await.map_err(|e| anyhow!(e))
}

fn cmd_transfers(json: bool, forget: &[i64], clear: bool, yes: bool) -> Result<()> {
    let mut ledger = Ledger::open(&terabox_core::config::ledger_path()).map_err(|e| anyhow!(e))?;

    // `--clear` は記録を捨てるだけ。サーバ側の未完了転送には触らない。
    if clear {
        if !yes {
            bail!("未完了の記録をすべて消します。実行するには `--yes` を付けてください。");
        }
        let ids: Vec<i64> = ledger.unfinished().map_err(|e| anyhow!(e))?.into_iter().map(|r| r.id).collect();
        for id in &ids {
            ledger.forget(*id).map_err(|e| anyhow!(e))?;
        }
        if json {
            println!("{}", serde_json::json!({ "cleared": ids.len() }));
        } else {
            println!("{} 件の記録を消しました。", ids.len());
        }
        return Ok(());
    }

    if !forget.is_empty() {
        // 存在しない ID を黙って成功にしない（実測: 999 でも「1 件」と出た）。
        let mut removed = 0usize;
        let mut missing: Vec<i64> = Vec::new();
        for id in forget {
            let rows = ledger.forget(*id).map_err(|e| anyhow!(e))?;
            if rows == 0 {
                missing.push(*id);
            } else {
                removed += rows;
            }
        }
        if json {
            println!(
                "{}",
                serde_json::json!({ "forgot": removed, "missing": missing })
            );
        } else {
            println!("{removed} 件の記録を消しました。");
            if !missing.is_empty() {
                println!("見つからなかった ID: {missing:?}");
            }
        }
        return Ok(());
    }
    let unfinished = ledger.unfinished().map_err(|e| anyhow!(e))?;
    if json {
        let rows: Vec<serde_json::Value> = unfinished
            .iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.id,
                    "kind": r.kind.as_str(),
                    "remote_path": r.remote_path,
                    "local_path": r.local_path,
                    "size": r.size,
                    "bytes_done": r.bytes_done,
                    "state": r.state.as_str(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if unfinished.is_empty() {
        println!("未完了の転送はありません。");
        return Ok(());
    }
    for r in &unfinished {
        println!(
            "{}  {}  {}/{}  {}",
            r.kind.as_str(),
            r.state.as_str(),
            format::bytes(r.bytes_done),
            format::bytes(r.size),
            r.remote_path
        );
    }
    Ok(())
}

async fn cmd_doctor(json: bool) -> Result<()> {
    let mut checks: Vec<(String, bool, String)> = Vec::new();

    match Config::load() {
        Ok(cfg) => checks.push((
            "設定".into(),
            true,
            format!(
                "接続 {} 本 / 分割 {} MiB / 保存先 {}",
                cfg.connections,
                cfg.part_size_mib,
                cfg.download_dir.display()
            ),
        )),
        Err(e) => checks.push(("設定".into(), false, format!("{e}"))),
    }

    // 表示環境（GUI の有無）。ログインは QR を端末に出すだけなので、
    // GUI が無くても既定のログイン経路が使える。
    {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let disp = non_empty_env("DISPLAY");
            let wayland = non_empty_env("WAYLAND_DISPLAY");
            let detail = match (disp, wayland) {
                (Some(d), Some(w)) => format!("DISPLAY={d} / WAYLAND_DISPLAY={w}"),
                (Some(d), None) => format!("DISPLAY={d}"),
                (None, Some(w)) => format!("WAYLAND_DISPLAY={w}"),
                (None, None) => {
                    "ヘッドレス（DISPLAY / WAYLAND_DISPLAY 未設定）。QR は端末に表示されるため GUI は不要。`tbx login` がそのまま使えます".to_string()
                }
            };
            checks.push(("表示環境".into(), true, detail));
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            checks.push(("表示環境".into(), true, "デスクトップ GUI あり".into()));
        }
    }

    // 秘密ストア（D-Bus / Secret Service / Keyring / file）
    {
        let store_env = non_empty_env("TBX_STORE");
        let issue = secret::keyring_availability_issue();
        let detail = match (&store_env, &issue) {
            (Some(pref), Some(reason)) => {
                format!("TBX_STORE={pref} / キーリング不可（{reason}）→ file（0600）を使用")
            }
            (Some(pref), None) => {
                format!("TBX_STORE={pref} / OS 資格情報ストア利用可能見込み")
            }
            (None, Some(reason)) => {
                format!("自動フォールバック（file 0600）/ キーリング不可: {reason}")
            }
            (None, None) => "OS 資格情報ストア利用可能見込み（既定: auto）".to_string(),
        };
        let explicit_keyring_broken =
            matches!(store_env.as_deref(), Some("keyring")) && issue.is_some();
        checks.push(("秘密ストア".into(), !explicit_keyring_broken, detail));
    }

    let home = terabox_core::config::tbx_home();
    let account = account_name();
    let kind = secret::detect_kind(&home, &account);
    match secret::load(&home, &account, kind) {
        Ok(Some(s)) => checks.push((
            "セッション".into(),
            true,
            format!(
                // `can_write()` は保存済みセッションの申告値で、実際に受け付けるかは
                // 書き込みのたびに判定される（`need verify` で拒否される状態がある）。
                "アカウント {account}（保存先 {}）/ {} / 書き込み申告 {}",
                kind.label(),
                s.account_label(),
                s.can_write()
            ),
        )),
        Ok(None) => checks.push((
            "セッション".into(),
            false,
            format!(
                "アカウント {account} は未ログイン（`tbx login --name {account}` を実行してください）"
            ),
        )),
        Err(e) => checks.push(("セッション".into(), false, e)),
    }

    match accounts::load(&home) {
        Ok(index) => checks.push((
            "アカウント".into(),
            true,
            format!(
                "{} 件（既定 {}）",
                index.accounts.len(),
                if index.current.is_empty() {
                    "-".to_string()
                } else {
                    index.current.clone()
                }
            ),
        )),
        Err(e) => checks.push(("アカウント".into(), false, e)),
    }

    // TLS / CA 検証とプロキシ環境変数
    let cfg = config().unwrap_or_default();
    {
        let ca = terabox_core::http::inspect_ca_env();
        let mut parts = Vec::new();
        if let Some(f) = &ca.ssl_cert_file {
            parts.push(format!("SSL_CERT_FILE={f}（{} 件）", ca.custom_cert_count));
        }
        if let Some(d) = &ca.ssl_cert_dir {
            parts.push(format!("SSL_CERT_DIR={d}"));
        }
        if parts.is_empty() {
            parts.push("OS ネイティブ CA + 埋め込み CA".to_string());
        }

        if let Some(err) = &ca.error {
            checks.push(("TLS / CA".into(), false, format!("{} / {err}", parts.join(" / "))));
        } else {
            let probe_url = format!("{}/main", cfg.base_url.trim_end_matches('/'));
            let tls_res = terabox_core::http::client_builder()
                .map_err(|e| e.to_string())
                .and_then(|b| {
                    b.timeout(std::time::Duration::from_secs(10))
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .map_err(|e| e.to_string())
                });
            match tls_res {
                Ok(client) => match client.head(&probe_url).send().await {
                    Ok(resp) => checks.push((
                        "TLS / CA".into(),
                        true,
                        format!(
                            "{} / {} へ TLS 疎通 OK（HTTP {}）",
                            parts.join(" / "),
                            cfg.base_url,
                            resp.status().as_u16()
                        ),
                    )),
                    Err(e) => checks.push((
                        "TLS / CA".into(),
                        false,
                        format!("{} / {} への接続失敗: {e}", parts.join(" / "), cfg.base_url),
                    )),
                },
                Err(e) => checks.push((
                    "TLS / CA".into(),
                    false,
                    format!("{} / クライアント生成失敗: {e}", parts.join(" / ")),
                )),
            }
        }
    }

    {
        let proxies = terabox_core::http::inspect_proxy_env();
        let detail = if proxies.is_empty() {
            "未設定".to_string()
        } else {
            proxies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        checks.push(("プロキシ".into(), true, detail));
    }

    if let Ok(client) = api().await {
        match client.list("/", 1, 1, "name", false).await {
            Ok(_) => checks.push(("API /api/list".into(), true, "応答あり".into())),
            Err(TbxError::Api(err)) if err.is_not_logged_in() => checks.push((
                "API /api/list".into(),
                false,
                format!("未ログイン応答（errno {}）", err.errno),
            )),
            Err(e) => checks.push(("API /api/list".into(), false, format!("{e}"))),
        }
        match client.quota().await {
            Ok(q) => {
                let missing = if q.unavailable.is_empty() {
                    "全項目を取得".to_string()
                } else {
                    // 件数だけでは何が取れていないか分からない。理由まで出す
                    // （`tbx quota` の「取得できなかった項目」と同じ文面）。
                    format!(
                        "未取得 {} 項目: {}",
                        q.unavailable.len(),
                        q.unavailable.join(" / ")
                    )
                };
                checks.push(("API /api/quota".into(), true, missing));
            }
            Err(TbxError::Api(err)) if err.is_not_logged_in() => checks.push((
                "API /api/quota".into(),
                false,
                format!("未ログイン応答（errno {}）", err.errno),
            )),
            Err(e) => checks.push(("API /api/quota".into(), false, format!("{e}"))),
        }
    }

    match pick_player(&cfg) {
        Some(p) => checks.push(("プレーヤ".into(), true, p)),
        None => checks.push((
            "プレーヤ".into(),
            false,
            "mpv / VLC / ffplay が見つかりません".into(),
        )),
    }

    // QR ログイン API の疎通。`/login` から browserid と pcftoken が取れるかだけを見る。
    // QR の発行はしない（診断で副作用を増やさない）。
    {
        let base = cfg.base_url.trim_end_matches('/');
        match login::probe_qr_login_api(base).await {
            Ok(()) => checks.push((
                "QR ログイン API".into(),
                true,
                "login ページから browserid / pcftoken を取得できた".into(),
            )),
            Err(e) => checks.push(("QR ログイン API".into(), false, e)),
        }
    }

    // メール + パスワード経路の Captcha が取れるか。課題の取得だけを見て、
    // `checkslide` は送らない（診断で試行回数を消費しない）。
    match terabox_core::captcha::probe_getslide().await {
        Ok(()) => checks.push((
            "Captcha API".into(),
            true,
            "getslide から課題（challenge_id / 画像）を取得できた".into(),
        )),
        Err(e) => checks.push(("Captcha API".into(), false, format!("{e}"))),
    }

    let winfsp = terabox_mount::winfsp_available();
    checks.push((
        "WinFsp".into(),
        winfsp,
        if winfsp {
            "利用可能".into()
        } else {
            "未導入（WebDAV モードで代替できます）".into()
        },
    ));

    // 初心者が最初に見るべき状態。有効/無効と、有効時の注意を 1 行で出す。
    #[cfg(feature = "crypt")]
    match terabox_core::crypt::CryptConfig::load() {
        Ok(cfg) => {
            let saved = cfg.enabled && load_crypt_password(&cfg.secret_key).is_ok();
            checks.push((
                "暗号化".into(),
                !cfg.enabled || saved,
                if !cfg.enabled {
                    "無効（既定）。`tbx crypt setup` で有効にできます".to_string()
                } else if saved {
                    "有効（rclone crypt 互換）。パスワードは資格情報ストアに保存済み".to_string()
                } else {
                    "有効ですがパスワードが未保存。`tbx crypt setup` を実行してください".to_string()
                },
            ));
        }
        Err(e) => checks.push(("暗号化".into(), false, format!("設定を読めません: {e}"))),
    }
    #[cfg(not(feature = "crypt"))]
    checks.push((
        "暗号化".into(),
        true,
        "このビルドは暗号化を含みません（`--features crypt` で有効）".to_string(),
    ));

    match autostart::status() {
        autostart::State::Enabled { command } => {
            checks.push(("自動マウント".into(), true, format!("有効: {command}")))
        }
        autostart::State::Disabled => checks.push((
            "自動マウント".into(),
            true,
            "無効（既定）。`tbx autostart enable` で有効にできます".to_string(),
        )),
        autostart::State::Unknown(reason) => {
            checks.push(("自動マウント".into(), false, reason))
        }
    }

    if json {
        let out: Vec<serde_json::Value> = checks
            .iter()
            .map(|(name, ok, detail)| serde_json::json!({"check": name, "ok": ok, "detail": detail}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    for (name, ok, detail) in &checks {
        println!("{} {name}: {detail}", if *ok { "[ok]" } else { "[--]" });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_json_is_parseable_and_reports_failure() {
        let err = anyhow!("何かの失敗");
        let text = error_json(&err);
        let value: serde_json::Value = serde_json::from_str(&text).expect("JSON として読める");
        assert_eq!(value["error"], serde_json::json!("何かの失敗"));
        // 成功時の JSON に `ok` は無いので、失敗側にも足さない。
        assert!(value.get("ok").is_none(), "{text}");
    }

    #[test]
    fn error_json_flattens_context_chain() {
        // 原因の連鎖は `{err:#}` で 1 本の文にする（読む側が追えるように）。
        let err = anyhow!("外側").context("内側");
        let text = error_json(&err);
        let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let msg = value["error"].as_str().unwrap_or("");
        assert!(msg.contains("外側"), "{msg}");
        assert!(msg.contains("内側"), "{msg}");
    }
}

    #[test]
    fn wants_json_detects_global_flag() {
        // 引数解析に失敗したときは生の引数から `--json` を探す。
        assert!(wants_json(&["tbx".into(), "--json".into(), "ls".into()]));
        assert!(wants_json(&["tbx".into(), "ls".into(), "--json".into()]));
        assert!(wants_json(&["tbx".into(), "--json=true".into()]));
        assert!(!wants_json(&["tbx".into(), "ls".into()]));
        // 部分一致は拾わない（`--json-file` のような別オプションを誤認しない）。
        assert!(!wants_json(&["tbx".into(), "--json-file=x".into()]));
    }

    #[test]
    fn mv_target_splits_name_and_directory() {
        use terabox_core::vfs;
        // 名前だけを変える場合: 親は移動元の親。
        let to = vfs::normalize_path("/a/b/new");
        assert_eq!(vfs::parent_path(&to), "/a/b");
        assert_eq!(to.rsplit('/').next(), Some("new"));
        // 末尾 `/` は「そのフォルダの中へ」。名前は移動元のまま。
        let dir = vfs::normalize_path("/a/b/");
        assert_eq!(dir, "/a/b");
        assert_eq!("/a/b/x".rsplit('/').next(), Some("x"));
    }

    #[test]
    fn upload_source_rejects_directory_and_missing_path() {        let base = std::env::temp_dir().join("tbx-put-src-check");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("dir")).expect("作業ディレクトリを作れる");
        std::fs::write(base.join("dir/file.txt"), b"x").expect("ファイルを書ける");

        // フォルダは OS の生エラーではなく理由を返す。
        let err = ensure_upload_source(&base.join("dir")).expect_err("フォルダは弾く");
        assert!(err.to_string().contains("フォルダ"), "{err}");
        // 無いパスも理由を返す。
        let err = ensure_upload_source(&base.join("nope")).expect_err("無いパスは弾く");
        assert!(err.to_string().contains("見つかりません"), "{err}");
        // 通常のファイルは通す。
        ensure_upload_source(&base.join("dir/file.txt")).expect("ファイルは通す");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn target_inside_source_is_refused() {
        // 自分自身と同じ場所。
        assert!(ensure_target_outside_source("/a", "/a").is_err());
        // 自分の内側。
        assert!(ensure_target_outside_source("/a", "/a/b").is_err());
        assert!(ensure_target_outside_source("/a/b", "/a/b/c/d").is_err());
        // 兄弟・別名は通す（前方一致だけで弾かない）。
        assert!(ensure_target_outside_source("/a", "/ab").is_ok());
        assert!(ensure_target_outside_source("/a", "/b/a").is_ok());
        assert!(ensure_target_outside_source("/a", "/").is_ok());
        // ルートは分解できないので判定しない。
        assert!(ensure_target_outside_source("/", "/x").is_ok());
    }

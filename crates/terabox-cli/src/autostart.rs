use std::path::PathBuf;

const ENTRY_NAME: &str = "silentbox";

/// `tbx` はコンソールアプリで、Run キーから直接起動すると conhost のウィンドウを閉じた時に終了するため、GUI サブシステムのランチャーを挟む。
#[cfg(windows)]
const LAUNCHER_NAME: &str = "tbxlaunch.exe";

fn autostart_exe(exe: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let launcher = exe.with_file_name(LAUNCHER_NAME);
        if launcher.is_file() {
            return launcher;
        }
    }
    exe
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Enabled {
        command: String,
    },
    Disabled,
    Unknown(String),
}

impl State {
    #[allow(dead_code)]
    pub fn is_enabled(&self) -> bool {
        matches!(self, State::Enabled { .. })
    }
}

pub fn default_target() -> String {
    if cfg!(windows) {
        "T:".to_string()
    } else {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        home.join("tbx").display().to_string()
    }
}

fn command_line(exe: &std::path::Path, target: &str, crypt: bool) -> String {
    if crypt {
        format!("\"{}\" mount {} --crypt", exe.display(), target)
    } else {
        format!("\"{}\" mount {}", exe.display(), target)
    }
}

#[cfg(windows)]
fn run_key() -> std::io::Result<winreg::RegKey> {
    use winreg::enums::HKEY_CURRENT_USER;
    winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            winreg::enums::KEY_READ | winreg::enums::KEY_WRITE,
        )
        .map_err(|e| std::io::Error::from_raw_os_error(e.raw_os_error().unwrap_or(0)))
}

pub fn status() -> State {
    #[cfg(windows)]
    {
        let key = match run_key() {
            Ok(k) => k,
            Err(e) if e.raw_os_error() == Some(2) => return State::Disabled,
            Err(e) => return State::Unknown(e.to_string()),
        };

        match key.get_value::<String, _>(ENTRY_NAME) {
            Ok(command) => State::Enabled { command },
            // winreg は「値が無い」を OS エラー 2 で返し ErrorKind::NotFound へ変換されないため、生の errno で判定する。
            Err(e) if e.raw_os_error() == Some(2) => State::Disabled,
            Err(e) => State::Unknown(e.to_string()),
        }
    }
    #[cfg(not(windows))]
    {
        let Some(path) = unit_path() else {
            return State::Unknown("ホームディレクトリを特定できません".to_string());
        };
        if !path.exists() {
            return State::Disabled;
        }
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let command = text
                    .lines()
                    .find_map(|l| l.strip_prefix("ExecStart="))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                State::Enabled {
                    command: command.split("--").next().unwrap_or("").trim().to_string(),
                }
            }
            Err(e) => State::Unknown(format!("{} を読めません: {e}", path.display())),
        }
    }
}

/// systemd --user は起動時に読んだ XDG_CONFIG_HOME を固定するため、独自の値ではこのユニットを認識しないことがある。
#[cfg(not(windows))]
fn unit_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("systemd/user/silentbox.service"))
}

#[cfg(not(windows))]
fn uses_custom_config_home() -> bool {
    std::env::var_os("XDG_CONFIG_HOME").is_some()
}

#[cfg(not(windows))]
fn unit_text(exe: &std::path::Path, target: &str, crypt: bool) -> String {
    format!(
        "[Unit]\n\
         Description=silentbox (tbx) mount\n\
         After=network-online.target\n\
         StartLimitIntervalSec=300\n\
         StartLimitBurst=5\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart=\"{}\" mount {} --mode fuse{}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exe.display(),
        target,
        if crypt { " --crypt" } else { "" }
    )
}

pub fn enable(target: &str, crypt: bool) -> Result<String, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("実行ファイルの位置を特定できません: {e}"))?;
    let exe = autostart_exe(exe);
    let command = command_line(&exe, target, crypt);

    #[cfg(windows)]
    {
        let key = run_key().map_err(|e| e.to_string())?;
        key.set_value(ENTRY_NAME, &command)
            .map_err(|e| format!("Run キーへ登録できません: {e}"))?;
        Ok(command)
    }
    #[cfg(not(windows))]
    {
        let path = unit_path().ok_or_else(|| "ホームディレクトリを特定できません".to_string())?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("{} を作れません: {e}", parent.display()))?;
        }
        let text = unit_text(&exe, target, crypt);
        std::fs::write(&path, &text).map_err(|e| format!("{} へ書けません: {e}", path.display()))?;

        // 新しく書いたユニットは daemon-reload するまで systemctl enable から見えない。
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .output();

        if uses_custom_config_home() {
            eprintln!(
                "注意: 独自の XDG_CONFIG_HOME を設定しています。systemd --user は起動時の値を使うため、この場所のユニットを認識しない可能性があります。"
            );
        }

        let status = std::process::Command::new("systemctl")
            .args(["--user", "enable", "--now", "silentbox.service"])
            .output();
        match status {
            Ok(out) if out.status.success() => Ok(format!("{command}（systemd で有効化済み）")),
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr);
                Err(format!(
                    "ユニットは書きましたが有効化に失敗しました: {}\n手動で `systemctl --user enable --now silentbox.service` を実行してください。",
                    err.trim()
                ))
            }
            Err(e) => Err(format!(
                "ユニットは書きましたが systemctl を実行できません: {e}\n手動で `systemctl --user enable --now silentbox.service` を実行してください。"
            )),
        }
    }
}

pub fn disable() -> Result<bool, String> {
    #[cfg(windows)]
    {
        let key = run_key().map_err(|e| e.to_string())?;
        match key.delete_value(ENTRY_NAME) {
            Ok(()) => Ok(true),
            Err(e) if e.raw_os_error() == Some(2) => Ok(false),
            Err(e) => Err(format!("Run キーから外せません: {e}")),
        }
    }
    #[cfg(not(windows))]
    {
        let Some(path) = unit_path() else {
            return Err("ホームディレクトリを特定できません".to_string());
        };
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "disable", "--now", "silentbox.service"])
            .output();
        if !path.exists() {
            return Ok(false);
        }
        std::fs::remove_file(&path).map_err(|e| format!("{} を消せません: {e}", path.display()))?;
        Ok(true)
    }
}


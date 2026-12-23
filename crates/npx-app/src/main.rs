//! NotepadX 桌面应用入口：解析 CLI、探测便携目录并打开 GPUI 主窗口。

mod cli;

use std::borrow::Cow;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use gpui_kit::component::TitleBar;
use gpui_kit::{px, AppContext as _, Size, TaskExt as _, WindowOptions};
use npx_ui::workspace::BootConfig;
use npx_ui::Workspace;

// 仅内嵌应用实际用到的额外图标；gpui-component 内部图标由默认 Assets 子集提供，
// 避免把整套 1800+ 个 Lucide SVG 全部打进主程序。
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [X, Download, FilePlus, Save, Command, FileDiff, Code, Columns2, FolderX]
);

/// 在 GPUI 默认组件图标资源之上附加应用自己使用的额外图标与标题栏 Logo。
struct AppAssets;

impl gpui_kit::AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "icons/app-logo.png" {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../assets/icons/app-logo.png"
            ))));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        let mut items = gpui_kit::assets::Assets.list(path)?;
        items.extend(ExtraIcons.list(path)?);
        if "icons/app-logo.png".starts_with(path) {
            items.push("icons/app-logo.png".into());
        }
        Ok(items)
    }
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match cli::parse_args(raw_args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("参数错误: {err}\n\n{}", cli::HELP_TEXT);
            return ExitCode::from(2);
        }
    };
    if parsed.help {
        print!("{}", cli::HELP_TEXT);
        return ExitCode::SUCCESS;
    }
    if parsed.version {
        println!("notepadx {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    let env_home = cli::env_home_dir();
    let portable = cli::is_portable(parsed.portable, &exe_dir);
    let data_dir = cli::resolve_data_dir(parsed.portable, &exe_dir, env_home.as_deref());
    let _ = std::fs::create_dir_all(&data_dir);
    let _ = std::fs::create_dir_all(data_dir.join("plugins"));

    // 平台“打开方式/右键打开”回调可能早于窗口创建触发，先写入共享队列并唤醒消费任务。
    let open_urls = Arc::new(Mutex::new(Vec::<String>::new()));
    let open_urls_for_cb = open_urls.clone();
    let open_urls_notify = Arc::new(tokio::sync::Notify::new());
    let open_urls_notify_for_cb = open_urls_notify.clone();
    let boot = BootConfig {
        data_dir,
        initial_files: parsed.files,
        initial_diff: parsed.diff,
        portable,
        initial_goto: parsed.goto,
        initial_find: parsed.find,
        initial_encoding: parsed.encoding,
        initial_eol: parsed.eol,
        open_urls,
        open_urls_notify,
    };

    // 桌面文本编辑器关闭最后一个窗口即退出；macOS 默认会保留无窗口进程，
    // 此时原生菜单没有响应窗口会全部变灰，显式改为 LastWindowClosed 避免该状态。
    let application = gpui_kit::application()
        .with_assets(AppAssets)
        .with_quit_mode(gpui_kit::QuitMode::LastWindowClosed);
    application.on_open_urls(move |urls| {
        if let Ok(mut guard) = open_urls_for_cb.lock() {
            guard.extend(urls);
        }
        open_urls_notify_for_cb.notify_one();
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        let window_options = WindowOptions {
            window_min_size: Some(Size::new(px(860.), px(560.))),
            ..TitleBar::window_options()
        };
        let boot = boot.clone();
        gpui_kit::open_window(window_options, cx, move |window, cx| {
            let workspace = cx.new(|cx| Workspace::new(window, cx, boot));
            workspace.update(cx, |workspace, cx| workspace.start_background_tasks(cx));
            workspace
        })
        .detach_and_log_err(cx);
    });
    ExitCode::SUCCESS
}

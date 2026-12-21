use crate::api::FlowUsApi;
use crate::app::App;
use crate::ui;
use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste,
    EnableMouseCapture, Event,
};
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::execute;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io;
use std::sync::Arc;
use std::time::Duration;

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            LeaveAlternateScreen,
            DisableBracketedPaste,
            DisableMouseCapture,
            Show
        );
    }
}

pub fn run(
    api: Arc<FlowUsApi>,
    start_page: Option<String>,
    result_file: Option<String>,
    pick_on_enter: bool,
    esc_exits: bool,
) -> Result<(), String> {
    enable_raw_mode().map_err(|e| format!("无法启用终端 raw 模式: {}", e))?;
    let mut stdout = io::stdout();
    execute!(
        stdout,
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableMouseCapture,
        Hide
    )
    .map_err(|e| format!("无法切换到备用屏幕: {}", e))?;
    let _guard = TerminalGuard;

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend).map_err(|e| format!("初始化终端失败: {}", e))?;
    let _ = terminal.clear();

    let mut app = App::new(api);
    app.set_pick_on_enter(pick_on_enter);
    app.set_esc_exits(esc_exits);
    if let Some(target) = start_page.as_deref() {
        app.open_initial_page(target);
    }

    loop {
        app.tick();
        terminal
            .draw(|frame| ui::draw(frame, &mut app))
            .map_err(|e| format!("绘制界面失败: {}", e))?;
        if app.should_quit {
            break;
        }

        let timeout = if app.input.is_some() || app.is_loading() {
            Duration::from_millis(40)
        } else {
            Duration::from_millis(120)
        };

        if event::poll(timeout).map_err(|e| format!("读取终端事件失败: {}", e))? {
            match event::read().map_err(|e| format!("读取终端事件失败: {}", e))? {
                Event::Key(key) => app.handle_key(key),
                Event::Mouse(mouse) => app.handle_mouse(mouse),
                Event::Paste(text) => app.handle_paste(&text),
                _ => {}
            }
        }

        if let Some((page_id, markdown)) = app.take_editor_request() {
            match launch_editor(&mut terminal, &page_id, &markdown) {
                Ok(edited) => app.finish_editor(edited),
                Err(e) => app.fail_editor(e),
            }
        }
    }

    app.save_cache();
    if let Some(path) = result_file.as_deref() {
        app.write_selection_result(path);
    }
    Ok(())
}


fn launch_editor(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    page_id: &str,
    markdown: &str,
) -> Result<String, String> {
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        LeaveAlternateScreen,
        DisableBracketedPaste,
        DisableMouseCapture,
        Show
    );

    let result = crate::edit::run_editor(page_id, markdown, false);

    let _ = enable_raw_mode();
    let _ = execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableBracketedPaste,
        EnableMouseCapture,
        Hide
    );
    let _ = terminal.clear();
    result
}

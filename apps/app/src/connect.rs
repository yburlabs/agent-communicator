//! The menu «Подключить к Claude…»: put the app into Claude Desktop, Claude
//! Code or any other agent. Each choice asks first. The app never edits a
//! config file of another app: Claude Desktop installs its own bundle after
//! the user agrees there, and Claude Code adds the server through its own command.

use std::path::PathBuf;
use std::sync::Arc;

use button_look_adapters::appkit::{ActionItem, ActionMenu};
use connector::{Connector, Done, command_line, server_name};
use connector_adapters::{ClaudeCli, MacBundles, PbCopy};
use connector_contract::{ConnectError, ServerSpec};

use crate::voice::Locations;

/// What the clipboard instruction says before the JSON block and the command.
const INTRO: &str = "Agent Communicator — MCP-сервер: он отдаёт расшифровки голоса и заметки. Добавьте его в агент как сервер stdio, который запускается так:";

/// The text that tells the user how a connection ended.
fn answer(result: &Result<Done, ConnectError>, name: &str) -> String {
    match result {
        Ok(Done::Added) => {
            format!("Готово: сервер «{name}» добавлен в Claude Code. Он появится в новых сессиях.")
        }
        Ok(Done::Replaced) => {
            format!("Готово: сервер «{name}» в Claude Code теперь запускает это приложение.")
        }
        Ok(Done::AlreadyThere) => {
            format!("Уже подключено: сервер «{name}» в Claude Code запускает это приложение.")
        }
        Ok(Done::DesktopDialogOpened) => {
            "Окно установки открыто в Claude Desktop. Подтвердите установку там.".to_owned()
        }
        Ok(Done::Copied) => "Инструкция скопирована в буфер обмена.".to_owned(),
        Err(ConnectError::ClaudeCodeMissing) => {
            "Claude Code не найден. Установите его и повторите.".to_owned()
        }
        Err(ConnectError::Failed(reason)) => format!("Не получилось: {reason}"),
    }
}

fn item(title: &str, confirm: String, agree: &str, run: Box<dyn Fn() -> String>) -> ActionItem {
    ActionItem {
        title: title.to_owned(),
        confirm_text: confirm,
        agree: agree.to_owned(),
        cancel: "Отмена".to_owned(),
        close: "Закрыть".to_owned(),
        run,
    }
}

/// The menu, for the app that runs now.
pub(crate) fn menu(app_id: &str) -> Option<ActionMenu> {
    let binary = std::env::current_exe().ok()?;
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let path: Vec<PathBuf> =
        std::env::var_os("PATH").map_or_default(|p| std::env::split_paths(&p).collect());
    let folder = Locations::bundle(app_id).ok()?.data_dir.join("connector");
    let dev = app_id.rsplit('.').next() == Some("dev");
    let spec = ServerSpec {
        name: server_name(app_id).to_owned(),
        title: if dev {
            "Agent Communicator (Dev)"
        } else {
            "Agent Communicator"
        }
        .to_owned(),
        binary: binary.display().to_string(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let connector = Arc::new(Connector::new(
        spec,
        Arc::new(ClaudeCli::locate(&path, &home)),
        Arc::new(MacBundles::new(folder)),
        Arc::new(PbCopy),
    ));
    Some(build(&connector))
}

fn build(connector: &Arc<Connector>) -> ActionMenu {
    let name = connector.spec().name.clone();
    let title = connector.spec().title.clone();
    let desktop = Arc::clone(connector);
    let desktop_name = name.clone();
    let code = Arc::clone(connector);
    let code_name = name.clone();
    let copy = Arc::clone(connector);
    let copy_name = name.clone();
    let line = command_line(connector.spec());
    ActionMenu {
        title: "Подключить к Claude…".to_owned(),
        items: vec![
            item(
                "Claude Desktop",
                format!("Откроется установка расширения «{title}» в Claude Desktop. Claude Desktop спросит подтверждение ещё раз. После установки его агенты смогут читать ваши расшифровки и заметки."),
                "Открыть",
                Box::new(move || answer(&desktop.connect_claude_desktop(), &desktop_name)),
            ),
            item(
                "Claude Code",
                format!("Эта команда добавит сервер «{name}» в Claude Code для вашего пользователя. Агенты Claude Code смогут читать ваши расшифровки и заметки.\n\n{line}"),
                "Подключить",
                Box::new(move || answer(&code.connect_claude_code(), &code_name)),
            ),
            item(
                "Скопировать инструкцию",
                "Скопировать в буфер обмена инструкцию, как подключить Agent Communicator к другому агенту?".to_owned(),
                "Скопировать",
                Box::new(move || answer(&copy.copy_instruction(INTRO), &copy_name)),
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use connector_contract::{ClaudeCode, Clipboard, DesktopBundles};

    use super::*;

    struct Nothing;

    impl ClaudeCode for Nothing {
        fn installed(&self) -> bool {
            false
        }

        fn registered(&self, _name: &str) -> Result<Option<String>, ConnectError> {
            Ok(None)
        }

        fn remove(&self, _name: &str) -> Result<(), ConnectError> {
            Ok(())
        }

        fn add(&self, _spec: &ServerSpec) -> Result<(), ConnectError> {
            Ok(())
        }
    }

    impl DesktopBundles for Nothing {
        fn open(&self, _spec: &ServerSpec) -> Result<String, ConnectError> {
            Ok("x".to_owned())
        }
    }

    #[derive(Default)]
    struct Board(Mutex<String>);

    impl Clipboard for Board {
        fn copy(&self, text: &str) -> Result<(), ConnectError> {
            text.clone_into(
                &mut self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            Ok(())
        }
    }

    fn connector(board: &Arc<Board>) -> Arc<Connector> {
        let spec = ServerSpec {
            name: "agent-communicator-dev".to_owned(),
            title: "Agent Communicator (Dev)".to_owned(),
            binary: "/App/agent-communicator".to_owned(),
            version: "0.1.0".to_owned(),
        };
        let shared: Arc<Board> = Arc::clone(board);
        Arc::new(Connector::new(
            spec,
            Arc::new(Nothing),
            Arc::new(Nothing),
            shared,
        ))
    }

    #[test]
    fn the_menu_has_the_three_choices_and_each_asks_first() {
        let board = Arc::new(Board::default());
        let menu = build(&connector(&board));
        let titles: Vec<&str> = menu.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Claude Desktop", "Claude Code", "Скопировать инструкцию"],
            "choices"
        );
        assert!(
            menu.items
                .iter()
                .all(|i| !i.confirm_text.is_empty() && i.agree != i.cancel),
            "each confirms"
        );
        assert!(menu.items[1].confirm_text.contains("claude mcp add --scope user --transport stdio agent-communicator-dev -- /App/agent-communicator mcp"), "the alert shows the command");
    }

    #[test]
    fn the_choices_run_and_tell_the_user_what_happened() {
        let board = Arc::new(Board::default());
        let menu = build(&connector(&board));
        assert!(
            (menu.items[0].run)().contains("Подтвердите установку"),
            "desktop"
        );
        assert!(
            (menu.items[1].run)().contains("Claude Code не найден"),
            "no claude"
        );
        assert!((menu.items[2].run)().contains("скопирована"), "copied");
        let text = board
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert!(text.starts_with("Agent Communicator — MCP-сервер"), "intro");
        assert!(
            text.contains("\"command\": \"/App/agent-communicator\""),
            "json"
        );
    }

    #[test]
    fn every_outcome_has_a_text() {
        for (result, part) in [
            (Ok(Done::Added), "добавлен"),
            (Ok(Done::Replaced), "теперь запускает"),
            (Ok(Done::AlreadyThere), "Уже подключено"),
            (
                Err(ConnectError::Failed("x".to_owned())),
                "Не получилось: x",
            ),
        ] {
            assert!(answer(&result, "n").contains(part), "{part}");
        }
    }
}

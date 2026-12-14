//! The `>> ` prompt of the debugger and teaching mode, with line editing and
//! history.

use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

pub struct Prompt {
    editor: DefaultEditor,
}

impl Prompt {
    pub fn new() -> Result<Prompt, String> {
        let editor = DefaultEditor::new().map_err(|e| e.to_string())?;
        Ok(Prompt { editor })
    }

    /// The next line, or `None` at the end of input or on Ctrl-C or Ctrl-D.
    /// A line that differs from the one before goes into the history, so
    /// the up arrow brings it back.
    pub fn read(&mut self) -> Result<Option<String>, String> {
        match self.editor.readline(">> ") {
            Ok(line) => {
                let _ = self.editor.add_history_entry(line.as_str());
                Ok(Some(line))
            }
            Err(ReadlineError::Eof | ReadlineError::Interrupted) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}

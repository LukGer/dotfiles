//! Asking an agent about a PR.
use rune::{TextEdit, Tx};

use super::{App, element, focused};
use crate::chat::Turn;
use crate::protocol::Command;

pub struct Chat {
    pub input: TextEdit,
    pub model: usize,
    pub turns: Vec<Turn>,
    /// Why the server did not take the question.
    pub error: Option<String>,
    pub(super) scroll: bool,
}

impl Chat {
    pub(super) fn new(model: usize) -> Chat {
        Chat { input: focused(String::new()), model, turns: Vec::new(), error: None, scroll: true }
    }

    /// Whether an answer is on its way.
    pub fn is_answering(&self) -> bool {
        self.turns.last().is_some_and(|turn| !turn.done)
    }
}

impl App {
    pub fn chat(&self) -> Option<&Chat> {
        self.chats.get(&self.pr.as_ref()?.key)
    }

    pub fn chat_mut(&mut self) -> Option<&mut Chat> {
        self.chats.get_mut(&self.pr.as_ref()?.key)
    }

    pub fn send(&mut self) {
        let Some(key) = self.open_key() else { return };
        let Some(chat) = self.chats.get_mut(&key) else { return };
        let Some(model) = self.models.get(chat.model).cloned() else { return };
        let question = chat.input.text.trim().to_owned();
        if question.is_empty() || chat.is_answering() { return }
        chat.turns.push(Turn { question: question.clone(), ..Turn::default() });
        chat.input = focused(String::new());
        chat.error = None;
        chat.scroll = true;
        self.ask(Command::Ask { key: key.clone(), model, question: question.clone() }, move |app, asked: Result<(), String>| {
            let Some(error) = asked.err() else { return };
            let Some(chat) = app.chats.get_mut(&key) else { return };
            // The server's own turns have an id.
            chat.turns.retain(|turn| !turn.id.is_empty());
            if chat.input.text.is_empty() {
                chat.input = focused(question);
                chat.error = Some(error);
            } else {
                chat.error = Some(format!("{error} · {question}"));
            }
        });
    }

    pub fn stop_answer(&mut self) {
        let Some(key) = self.open_key().filter(|_| self.chat().is_some_and(Chat::is_answering)) else { return };
        self.ask(Command::StopAnswer(key), |app, stopped: Result<(), String>| app.report("The answer was not stopped", stopped));
    }

    /// Clears the conversation. The agent forgets it too.
    pub fn new_chat(&mut self, tx: &mut Tx) {
        let Some(key) = self.open_key() else { return };
        let Some(chat) = self.chat_mut().filter(|chat| !chat.is_answering()) else { return };
        chat.turns.clear();
        chat.error = None;
        self.command(Command::ForgetChat(key));
        tx.focus(element::QUESTION, false);
    }
}

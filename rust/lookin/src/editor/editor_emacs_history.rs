//! What was answered in the minibuffer of the Emacs mode, for M-p / M-n: a
//! list for each prompt, shared by all the tabs.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;

const MAX: usize = 100;

#[derive(Default)]
struct List {
    answers: Vec<String>, // the last one last
    back: usize,          // how far M-p went (0: the text typed)
    typed: String,
}

thread_local! {
    static LISTS: RefCell<HashMap<String, List>> = RefCell::default();
}

/// The list of a prompt: without what changes in it ("(default a → b)"); the
/// searches share one
fn name(prompt: &str) -> &str {
    if prompt.contains("I-search") {
        return if prompt.contains("egexp") { "Regexp I-search" } else { "I-search" };
    }
    if prompt.starts_with("Query replace") {
        return "Query replace";
    }
    prompt
}

fn with<R>(prompt: &str, f: impl FnOnce(&mut List) -> R) -> R {
    LISTS.with(|l| f(l.borrow_mut().entry(name(prompt).to_string()).or_default()))
}

/// An answer to keep (not the y or n of a question)
pub fn history_add(prompt: &str, answer: &str) {
    if prompt.contains("(y/n") {
        return;
    }
    with(prompt, |l| {
        l.back = 0;
        if !answer.is_empty() {
            l.answers.retain(|a| a != answer);
            l.answers.push(answer.to_string());
            if l.answers.len() > MAX {
                l.answers.remove(0);
            }
        }
    });
}

/// The prompt opens: M-p starts from the last answer
pub fn history_start(prompt: &str) {
    with(prompt, |l| l.back = 0);
}

/// The answer before (older) or after the one shown; None: no other
pub fn history_step(prompt: &str, shown: &str, older: bool) -> Option<String> {
    with(prompt, |l| {
        if l.back == 0 {
            l.typed = shown.to_string();
        }
        let back = if older { l.back + 1 } else { l.back.checked_sub(1)? };
        let answer = match back {
            0 => l.typed.clone(),
            n => l.answers.get(l.answers.len().checked_sub(n)?)?.clone(),
        };
        l.back = back;
        Some(answer)
    })
}

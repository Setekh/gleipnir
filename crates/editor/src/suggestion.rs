//! Grey suggestions after the cursor, as Copilot shows them: asked for after typing, shown with
//! how likely they are, taken with Tab, dropped with Escape or by moving away. Typing what one
//! says keeps it, shorter by what was typed.
//!
//! One is offered at the end of a line, or where only closers follow the cursor, like the `)`
//! that typing `(` put there. Those it takes the place of: they're hidden while it shows, and go
//! when it's taken, so it's written as if they weren't there, and what it says is all that's
//! left of the line.

use crate::EditorView;
use gleipnir_core::BufferModel;
use gpui::{App, Context, Entity, SharedString, Task};
use std::rc::Rc;

/// Text that could come next at a place in the buffer.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineSuggestion {
    /// Where it goes: the cursor, when it was asked for.
    pub offset: usize,
    pub text: String,
    /// How likely it is to be what comes next, from 0 to 1, if the source can say.
    pub score: Option<f32>,
    /// What suggested it, like `this file` or a model's name.
    pub source: SharedString,
}

/// Something that suggests what comes next at the cursor.
pub trait InlineSuggester {
    /// What comes next at `offset`, written as if the `replaces` bytes after it, closers up to
    /// the line's end, weren't there: the suggestion takes their place.
    fn suggest(
        &self,
        buffer: &Entity<BufferModel>,
        offset: usize,
        replaces: usize,
        cx: &mut App,
    ) -> Task<Option<InlineSuggestion>>;
}

#[derive(Default)]
pub(crate) struct SuggestionState {
    pub suggester: Option<Rc<dyn InlineSuggester>>,
    pub current: Option<InlineSuggestion>,
    /// How many bytes after the cursor the current suggestion takes the place of.
    replaces: usize,
    task: Option<Task<()>>,
}

/// What may follow the cursor on its line where a suggestion's offered, besides spaces: what
/// closes a bracket or a string, and what ends a statement or an item after those.
const CLOSERS: [char; 8] = [')', ']', '}', '"', '\'', '`', ';', ','];

/// How much of `after`, the rest of the cursor's line, a suggestion there takes the place of:
/// none of it where it's blank, all of it where it's closers, and there's no suggesting before
/// anything else.
fn closers_len(after: &str) -> Option<usize> {
    if after.trim().is_empty() {
        return Some(0);
    }
    after
        .chars()
        .all(|c| c.is_whitespace() || CLOSERS.contains(&c))
        .then_some(after.len())
}

impl EditorView {
    pub fn set_suggester(&mut self, suggester: Rc<dyn InlineSuggester>) {
        self.suggestion.suggester = Some(suggester);
    }

    /// The suggestion showing, if there is one.
    pub fn suggestion(&self) -> Option<&InlineSuggestion> {
        self.suggestion.current.as_ref()
    }

    /// The text after the cursor that the suggestion showing takes the place of, which isn't
    /// drawn while it shows.
    pub(crate) fn suggestion_replaces(&self) -> Option<std::ops::Range<usize>> {
        let suggestion = self.suggestion.current.as_ref()?;
        (self.suggestion.replaces > 0)
            .then(|| suggestion.offset..suggestion.offset + self.suggestion.replaces)
    }

    /// The line a multi-line suggestion starts on, and how many lines it adds below it, which
    /// the layout makes room for.
    pub(crate) fn suggestion_rows(&self, cx: &App) -> Option<(usize, usize)> {
        let suggestion = self.suggestion.current.as_ref()?;
        let rows = suggestion.text.matches('\n').count();
        (rows > 0).then(|| {
            let line = self
                .buffer
                .read(cx)
                .buffer()
                .offset_to_point(suggestion.offset)
                .line;
            (line, rows)
        })
    }

    /// Whether a suggestion should be asked for here, and how many bytes after the cursor it
    /// would take the place of: one cursor, with no completion list open, which Tab would
    /// otherwise mean, at the end of its line, blank or not, or with only closers after it on a
    /// line that has something before it.
    fn wants_suggestion(&self, cx: &App) -> Option<usize> {
        if self.plain || self.selections.len() > 1 || self.semantics.completion.is_some() {
            return None;
        }
        let primary = self.selections.primary();
        if !primary.is_empty() {
            return None;
        }
        let buffer = self.buffer.read(cx).buffer();
        let point = buffer.offset_to_point(primary.head);
        let line = buffer.line(point.line);
        let (before, after) = line.split_at(point.col.min(line.len()));
        closers_len(after).filter(|len| *len == 0 || !before.trim().is_empty())
    }

    /// How many bytes after the cursor on its line a suggestion takes the place of, if one may
    /// be there at all.
    fn closers_after_cursor(&self, cx: &App) -> Option<usize> {
        let buffer = self.buffer.read(cx).buffer();
        let point = buffer.offset_to_point(self.selections.primary().head);
        let line = buffer.line(point.line);
        closers_len(&line[point.col.min(line.len())..])
    }

    /// Asks for a suggestion at the cursor, replacing any on the way.
    pub(crate) fn request_suggestion(&mut self, cx: &mut Context<Self>) {
        self.suggestion.current = None;
        self.suggestion.task = None;
        let Some(suggester) = self.suggestion.suggester.clone() else {
            return;
        };
        let Some(replaces) = self.wants_suggestion(cx) else {
            cx.notify();
            return;
        };
        let offset = self.selections.primary().head;
        let version = self.buffer.read(cx).buffer().version();
        let task = suggester.suggest(&self.buffer, offset, replaces, cx);
        self.suggestion.task = Some(cx.spawn(async move |this, cx| {
            let suggestion = task.await;
            this.update(cx, |this, cx| {
                // Only if nothing's changed since it was asked for.
                let unchanged = this.buffer.read(cx).buffer().version() == version
                    && this.selections.primary().head == offset;
                if unchanged && this.wants_suggestion(cx) == Some(replaces) {
                    let replaced = this
                        .buffer
                        .read(cx)
                        .buffer()
                        .slice(offset..offset + replaces);
                    this.suggestion.replaces = replaces;
                    this.suggestion.current = suggestion
                        .filter(|s| !s.text.is_empty())
                        // Not when it's only what's there already.
                        .filter(|s| s.text.trim_end() != replaced.trim_end());
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// After typing a character: if the suggestion said it, keep the rest; else ask again.
    pub(crate) fn typed_for_suggestion(&mut self, typed: char, cx: &mut Context<Self>) {
        let head = self.selections.primary().head;
        // What follows the cursor is as it was, too: an opener typed brings its closer, and a
        // closer typed over one that's there steps past it, and either is asked about afresh.
        let follows = self.closers_after_cursor(cx);
        if let Some(current) = &mut self.suggestion.current
            && current.text.starts_with(typed)
            && current.offset + typed.len_utf8() == head
            && follows == Some(self.suggestion.replaces)
        {
            current.offset = head;
            current.text.drain(..typed.len_utf8());
            if current.text.is_empty() {
                self.suggestion.current = None;
            }
            cx.notify();
            return;
        }
        self.request_suggestion(cx);
    }

    pub(crate) fn clear_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        self.suggestion.task = None;
        let had = self.suggestion.current.take().is_some();
        if had {
            cx.notify();
        }
        had
    }

    /// Takes the suggestion, as one step that undo takes back.
    pub(crate) fn accept_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        self.accept_suggestion_part(SuggestionPart::All, cx)
    }

    /// Takes the next word or line of the suggestion, or all of it, as one undo step. What's
    /// left still shows, after the cursor. The closers it takes the place of go with its last
    /// part, so the brackets stay closed until then.
    pub(crate) fn accept_suggestion_part(
        &mut self,
        part: SuggestionPart,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut suggestion) = self.suggestion.current.take() else {
            return false;
        };
        let head = self.selections.primary().head;
        let replaces = self.suggestion.replaces;
        // Only where it was offered, with what it takes the place of still there.
        if head != suggestion.offset || self.closers_after_cursor(cx) != Some(replaces) {
            return false;
        }
        let len = part.len_in(&suggestion.text);
        let taken: String = suggestion.text.drain(..len).collect();
        let last = suggestion.text.is_empty();
        self.edit(cx, |edit| {
            if last && replaces > 0 {
                *edit.selections = gleipnir_text::SelectionSet::single(
                    gleipnir_text::Selection::new(head, head + replaces),
                );
            }
            edit.insert(&taken, gleipnir_text::UndoGrouping::Distinct)
        });
        self.buffer
            .update(cx, |buffer, _| buffer.break_undo_group());
        if !suggestion.text.is_empty() {
            suggestion.offset = self.selections.primary().head;
            self.suggestion.current = Some(suggestion);
        }
        cx.notify();
        true
    }
}

/// How much of a suggestion to take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SuggestionPart {
    All,
    /// Any spaces, then a word, or a run of punctuation.
    Word,
    /// The rest of this line, or, at its end, the next line.
    Line,
}

impl SuggestionPart {
    /// How many bytes of `text` this part is.
    pub(crate) fn len_in(self, text: &str) -> usize {
        match self {
            SuggestionPart::All => text.len(),
            SuggestionPart::Line => match text.find('\n') {
                Some(0) => text[1..].find('\n').map_or(text.len(), |i| i + 1),
                Some(end) => end,
                None => text.len(),
            },
            SuggestionPart::Word => {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                let spaces = text.len() - text.trim_start().len();
                let rest = &text[spaces..];
                let Some(first) = rest.chars().next() else {
                    return text.len();
                };
                let end = rest
                    .find(|c: char| c.is_whitespace() || word(c) != word(first))
                    .unwrap_or(rest.len());
                spaces + end
            }
        }
    }
}
